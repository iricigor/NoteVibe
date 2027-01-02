//! The NoteVibe window: a compact note switcher, a single-column editor with in-place
//! Markdown styling, the AI popover on selections, and the status bar.

use std::f32::consts::TAU;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Galley, Id, Key, LayerId,
    Margin, Modifiers, Order, Pos2, Rect, ResizeDirection, Sense, Stroke, StrokeKind, Ui, Vec2,
    ViewportCommand, pos2, vec2,
    text::{CCursor, CCursorRange, LayoutJob, TextWrapping},
};

use crate::ai::{self, Action};
use crate::doc::{self, AiUndo, AutosaveSettings, Mode, SaveState, Session, Tab, TabMeta, Workflow};
use crate::ink_sprite::{IdeaBadge, InkSprite};
use crate::proactive::{self, Idea, Target};
use crate::markdown;
use crate::startup::{self, Milestones};
use crate::textio;
use crate::theme::{self, Appearance, DesignStyle, WHITE};
use crate::updates;

const TITLE_H: f32 = 46.0;
const STATUS_H: f32 = 32.0;
const COMPANION_HIT: f32 = 80.0;
const COMPANION_CLEARANCE: f32 = 104.0;
const WINDOW_BUTTON_W: f32 = 46.0;
const RESIZE_EDGE: f32 = 5.0;
const PERSIST_DELAY: Duration = Duration::from_millis(1200);
const MIN_TEXT_SIZE: f32 = 8.0;
const MAX_TEXT_SIZE: f32 = 48.0;

pub struct LaunchOptions {
    pub files: Vec<PathBuf>,
    pub native_frame: bool,
    pub startup_log: bool,
    pub exit_after_first_frame: bool,
    pub main_ms: Option<f64>,
}

type Preloaded = (u64, Result<doc::Loaded, String>);

#[derive(Clone, Debug, PartialEq)]
struct Selection {
    tab_id: u64,
    range: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputKind {
    Translate,
    Ask,
}

struct PromptInput {
    kind: InputKind,
    text: String,
    selection: Selection,
    focus: bool,
}

struct AiOp {
    id: u64,
    tab_id: u64,
    action: Action,
    range: Range<usize>,
    original: String,
    text: String,
    done: bool,
}

struct WritingIdea {
    target: Target,
    idea: Idea,
    badge: IdeaBadge,
}

enum AiState {
    Off,
    Starting,
    Ready(String),
    Unavailable(String),
}

struct StatusMsg {
    text: String,
    error: bool,
    until: Instant,
}

impl StatusMsg {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: false,
            until: Instant::now() + Duration::from_secs(5),
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: true,
            until: Instant::now() + Duration::from_secs(12),
        }
    }
}

#[derive(Clone, Copy)]
enum TabAction {
    Activate(usize),
    ActivateHidden(usize),
    Close(usize),
    New,
    Minimize,
    ToggleMaximize,
    CloseWindow,
    Open,
    Save,
    SaveAs,
    Settings,
    CheckUpdates,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuItem {
    Rewrite,
    Formal,
    Shorter,
    Translate,
    Ask,
}

const MENU: [MenuItem; 5] = [
    MenuItem::Rewrite,
    MenuItem::Formal,
    MenuItem::Shorter,
    MenuItem::Translate,
    MenuItem::Ask,
];

impl MenuItem {
    fn label(self) -> &'static str {
        match self {
            Self::Rewrite => "Rewrite",
            Self::Formal => "Formal",
            Self::Shorter => "Shorter",
            Self::Translate => "Translate",
            Self::Ask => "Ask\u{2026}",
        }
    }
}

/// Where the editor's text ended up on screen this frame.
struct EditorView {
    galley: Arc<Galley>,
    origin: Pos2,
    viewport: Rect,
}

impl EditorView {
    /// Screen rectangle covering a character range (full column width when it spans rows).
    fn range_rect(&self, range: &Range<usize>) -> Rect {
        let start = self.galley.pos_from_cursor(CCursor::new(range.start));
        let end = self.galley.pos_from_cursor(CCursor::new(range.end));
        let same_row = (start.top() - end.top()).abs() < 0.5;
        let (left, right) = if same_row {
            (start.left(), end.left())
        } else {
            (0.0, self.galley.size().x)
        };
        Rect::from_min_max(
            pos2(self.origin.x + left, self.origin.y + start.top()),
            pos2(self.origin.x + right.max(left + 1.0), self.origin.y + end.bottom()),
        )
    }
}

fn editor_id(tab_id: u64) -> Id {
    Id::unique(("nv-editor", tab_id))
}

fn cursor_range(range: &Range<usize>) -> CCursorRange {
    CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end))
}

#[derive(Clone, Copy)]
enum EditCommand {
    Undo,
    Cut,
    Copy,
    Paste,
    Delete,
    Find,
    FindNext,
    FindPrevious,
    SelectAll,
}

#[derive(Default)]
struct FindState {
    open: bool,
    focus: bool,
    query: String,
    case_sensitive: bool,
    cache: Option<(u64, u64, String, bool)>,
    matches: Vec<Range<usize>>,
    current: Option<usize>,
    reveal: bool,
}

/// Search in character coordinates, just like TextEdit's selection.
fn find_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let query = if case_sensitive { query.to_owned() } else { query.to_lowercase() };
    let mut searchable = String::with_capacity(text.len());
    let mut boundaries = vec![(0, 0)];
    for (index, ch) in text.chars().enumerate() {
        if case_sensitive {
            searchable.push(ch);
        } else {
            searchable.extend(ch.to_lowercase());
        }
        boundaries.push((searchable.len(), index + 1));
    }
    searchable.match_indices(query.as_str())
        .filter_map(|(byte, _)| {
            // Lowercasing can expand a character: never select part of that expansion.
            let start = boundaries.binary_search_by_key(&byte, |(byte, _)| *byte).ok()?;
            let end = boundaries.binary_search_by_key(&(byte + query.len()), |(byte, _)| *byte).ok()?;
            Some(boundaries[start].1..boundaries[end].1)
        })
        .collect()
}

pub struct NoteVibe {
    tabs: Vec<Tab>,
    active: usize,
    /// Previous-session notes that have not been opened yet.
    hidden: Vec<TabMeta>,
    next_id: u64,
    last_used: Option<u64>,
    translate_to: String,
    native_frame: bool,
    window_size: Option<[f32; 2]>,
    maximized: bool,
    window_title: String,
    appearance: Appearance,
    workflow: Workflow,
    design_style: DesignStyle,
    autosave: AutosaveSettings,
    ai_internet_search: bool,
    ai_grouping_suggestions: bool,
    grouping: crate::grouping::Grouping,
    ai_proactive: bool,
    show_line_numbers: bool,
    text_size: f32,
    autosave_due: Instant,
    settings_open: bool,
    updates_open: bool,
    update_worker: Option<mpsc::Receiver<updates::Event>>,
    available_update: Option<updates::Update>,
    update_message: String,
    update_failed: bool,
    update_installing: bool,
    appearance_anchor: Rect,
    file_open: bool,
    file_anchor: Rect,
    notes_open: bool,
    notes_anchor: Rect,
    more_open: bool,
    more_anchor: Rect,
    new_anchor: Rect,
    hub_open: bool,
    hub_focus: bool,
    hub_prompt: String,
    hub_anchor: Rect,
    edit_command: Option<EditCommand>,
    find: FindState,

    milestones: Milestones,
    startup_log: bool,
    exit_after_first_frame: bool,
    first_frame_done: bool,
    preload: Option<mpsc::Receiver<Preloaded>>,
    preloaded: Option<Preloaded>,
    persist_due: Option<Instant>,

    ai: Option<ai::Ai>,
    ai_state: AiState,
    op: Option<AiOp>,
    next_request: u64,
    selection: Option<Selection>,
    input: Option<PromptInput>,
    ink_sprite: InkSprite,
    proactive_schedule: proactive::Schedule,
    proactive_running: Option<(u64, Target)>,
    writing_idea: Option<WritingIdea>,
    idea_open: bool,

    focus_editor: bool,
    edge: Option<(ResizeDirection, CursorIcon)>,
    status: Option<StatusMsg>,
}

impl NoteVibe {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: LaunchOptions, session: Session) -> Self {
        let window_ready = startup::ms_since_process_start();
        theme::install_startup(&cc.egui_ctx, session.appearance, session.design_style);

        let max_id = session.tabs.iter().map(|t| t.id).max().unwrap_or(0);
        let mut previous = session.tabs;
        let last_index = session
            .last_active
            .and_then(|id| previous.iter().position(|t| t.id == id))
            .or_else(|| (!previous.is_empty()).then_some(0));
        let last_tab = last_index.map(|index| previous.remove(index));

        let mut app = Self {
            tabs: Vec::new(),
            active: 0,
            hidden: previous,
            next_id: session.next_id.max(max_id + 1).max(1),
            last_used: session.last_active,
            translate_to: session
                .translate_to
                .filter(|lang| !lang.trim().is_empty())
                .unwrap_or_else(|| "English".to_owned()),
            native_frame: launch.native_frame,
            window_size: session.window_size,
            maximized: session.maximized,
            window_title: String::new(),
            appearance: session.appearance,
            workflow: session.workflow,
            design_style: session.design_style,
            autosave: AutosaveSettings {
                seconds: session.autosave.seconds.max(1),
                ..session.autosave
            },
            autosave_due: Instant::now() + Duration::from_secs(u64::from(session.autosave.seconds.max(1))),
            ai_internet_search: session.ai_internet_search,
            ai_grouping_suggestions: session.ai_grouping_suggestions,
            grouping: crate::grouping::Grouping::default(),
            ai_proactive: session.ai_proactive,
            show_line_numbers: session.show_line_numbers,
            text_size: session.text_size.filter(|size| size.is_finite())
                .unwrap_or(markdown::BODY_SIZE).clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE),
            settings_open: false,
            updates_open: false,
            update_worker: None,
            available_update: None,
            update_message: "Check GitHub for a newer version.".into(),
            update_failed: false,
            update_installing: false,
            appearance_anchor: Rect::NOTHING,
            file_open: false,
            file_anchor: Rect::NOTHING,
            notes_open: false,
            notes_anchor: Rect::NOTHING,
            more_open: false,
            more_anchor: Rect::NOTHING,
            new_anchor: Rect::NOTHING,
            hub_open: false,
            hub_focus: false,
            hub_prompt: String::new(),
            hub_anchor: Rect::NOTHING,
            edit_command: None,
            find: FindState::default(),
            milestones: Milestones {
                main: launch.main_ms,
                window_ready,
                first_frame: None,
            },
            startup_log: launch.startup_log,
            exit_after_first_frame: launch.exit_after_first_frame,
            first_frame_done: false,
            preload: None,
            preloaded: None,
            persist_due: None,
            ai: None,
            ai_state: AiState::Off,
            op: None,
            next_request: 0,
            selection: None,
            input: None,
            ink_sprite: InkSprite::default(),
            proactive_schedule: proactive::Schedule::default(),
            proactive_running: None,
            writing_idea: None,
            idea_open: false,
            focus_editor: true,
            edge: None,
            status: None,
        };

        for path in &launch.files {
            app.open_path(path);
        }
        if app.tabs.is_empty() {
            let id = app.alloc_id();
            app.tabs.push(Tab::new_untitled(id));
            app.active = 0;
        }
        // Keep the last-used note available for deferred preloading.
        if let Some(meta) = last_tab
            && !app
                .tabs
                .iter()
                .any(|t| t.meta.id == meta.id || (meta.path.is_some() && t.meta.path == meta.path))
        {
            app.tabs.push(Tab::from_previous(meta));
        }
        app
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    // -----------------------------------------------------------------------------------------
    // Startup, background work

    fn startup_tick(&mut self, ctx: &egui::Context) {
        if self.first_frame_done {
            return;
        }
        if ctx.cumulative_frame_nr() == 0 {
            // Run a second frame right after the first one is presented, to timestamp it.
            ctx.request_repaint();
            return;
        }
        self.first_frame_done = true;
        self.milestones.first_frame = startup::ms_since_process_start();
        if self.startup_log {
            let _ = startup::append_line(
                &doc::local_dir().join("startup.log"),
                &self.milestones.line(),
            );
        }
        if self.exit_after_first_frame {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if matches!(self.design_style, DesignStyle::Paper | DesignStyle::Mono) {
            ctx.set_fonts(theme::font_definitions(self.design_style));
        }
        // Deferred until after the first frame: system font fallback (CJK, emoji, …) and
        // reading the last tab's text so opening it is instant.
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
        self.start_preload();
    }

    fn start_preload(&mut self) {
        let Some(meta) = self.tabs.iter().find(|t| !t.loaded).map(|t| t.meta.clone()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("notevibe-preload".to_owned())
            .spawn(move || {
                let _ = tx.send((meta.id, doc::load_content(&meta)));
            });
        if spawned.is_ok() {
            self.preload = Some(rx);
        }
    }

    fn poll_preload(&mut self) {
        let Some(rx) = &self.preload else {
            return;
        };
        match rx.try_recv() {
            Ok((id, content)) => {
                self.preload = None;
                if self.tabs.iter().any(|t| t.meta.id == id && !t.loaded) {
                    self.preloaded = Some((id, content));
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => self.preload = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn poll_ai(&mut self, ctx: &egui::Context) {
        let Some(ai) = &self.ai else {
            return;
        };
        let mut events = Vec::new();
        while let Some(event) = ai.try_recv() {
            events.push(event);
        }
        for event in events {
            match event {
                ai::Event::Starting => self.ai_state = AiState::Starting,
                ai::Event::Ready(description) => self.ai_state = AiState::Ready(description),
                ai::Event::WarmupFailed { message } => {
                    self.ai_state = AiState::Unavailable(message.clone());
                    self.status = Some(StatusMsg::error(message));
                }
                ai::Event::Delta { id, text } => {
                    if let Some(op) = &mut self.op
                        && op.id == id
                        && !op.done
                    {
                        op.text.push_str(&text);
                    }
                }
                ai::Event::Done { id, text } => {
                    if let Some(op) = &mut self.op
                        && op.id == id
                    {
                        op.text = text;
                        op.done = true;
                    }
                }
                ai::Event::Idea { id, idea } => self.receive_idea(id, idea),
                ai::Event::Failed { id, message } => {
                    let proactive_failure = self.proactive_running.is_some_and(|(running, _)| running == id || id == 0);
                    if proactive_failure {
                        self.proactive_running = None;
                    }
                    if id != 0 && !proactive_failure && !self.op.as_ref().is_some_and(|op| op.id == id) {
                        continue;
                    }
                    if let Some(op) = self.op.take_if(|op| op.id == id || id == 0) {
                        self.restore_selection(ctx, &Selection {
                            tab_id: op.tab_id,
                            range: op.range,
                        });
                    }
                    if !matches!(self.ai_state, AiState::Ready(_)) {
                        self.ai_state = AiState::Unavailable(message.clone());
                    }
                    self.status = Some(StatusMsg::error(message));
                }
            }
        }
    }

    fn active_target(&self) -> Target {
        let tab = &self.tabs[self.active];
        Target { tab_id: tab.meta.id, revision: tab.rev }
    }

    fn cancel_proactive(&mut self) {
        if let Some((id, _)) = self.proactive_running.take()
            && let Some(worker) = &self.ai
        {
            let _ = worker.send(ai::Command::Cancel { id });
        }
        self.writing_idea = None;
        self.idea_open = false;
    }

    fn receive_idea(&mut self, id: u64, idea: Option<Idea>) {
        let Some((_, target)) = self.proactive_running.take_if(|(running, _)| *running == id) else {
            return;
        };
        if self.ai_proactive && self.active_target() == target && self.op.is_none() {
            self.writing_idea = idea.map(|idea| WritingIdea {
                target, idea, badge: IdeaBadge::random(),
            });
        }
    }

    fn proactive_tick(&mut self, ctx: &egui::Context, now: Instant) {
        let target = self.active_target();
        if !self.ai_proactive {
            self.cancel_proactive();
            self.proactive_schedule.clear();
            return;
        }
        if self.proactive_running.is_some_and(|(_, running)| running != target)
            || self.writing_idea.as_ref().is_some_and(|idea| idea.target != target)
        {
            self.cancel_proactive();
        }
        if !self.first_frame_done || self.exit_after_first_frame || self.settings_open
            || self.op.is_some() || self.proactive_running.is_some()
            || self.writing_idea.is_some() || self.hub_open || self.input.is_some()
            || !ctx.input(|i| i.viewport().focused.unwrap_or(true))
        {
            return;
        }
        // Opting in warms the runtime after the first frame, without sending note text.
        if self.ai.is_none() && matches!(self.ai_state, AiState::Off) {
            if !self.ensure_ai(ctx) {
                return;
            }
            if let Some(worker) = &self.ai
                && !worker.send(ai::Command::Warmup)
            {
                self.ai = None;
                self.status = Some(StatusMsg::error("AI worker stopped \u{2014} try again"));
                return;
            }
        }
        if !matches!(self.ai_state, AiState::Ready(_)) {
            return;
        }
        let text = &self.tabs[self.active].text;
        let Some(due) = self.proactive_schedule.due(target, text, now) else { return; };
        if due > now {
            ctx.request_repaint_after(due - now);
            return;
        }
        if !self.ensure_ai(ctx) {
            self.proactive_schedule.started(now);
            return;
        }
        self.next_request += 1;
        let id = self.next_request;
        let original = self.tabs[self.active].text.clone();
        if self.ai.as_ref().is_some_and(|worker| worker.send(ai::Command::Analyze { id, original })) {
            self.proactive_running = Some((id, target));
        } else {
            self.ai = None;
            self.status = Some(StatusMsg::error("AI worker stopped \u{2014} try again"));
        }
        self.proactive_schedule.started(now);
    }

    fn ensure_ai(&mut self, ctx: &egui::Context) -> bool {
        if self.ai.is_none() {
            match ai::Ai::spawn(ctx.clone()) {
                Ok(worker) => self.ai = Some(worker),
                Err(e) => {
                    let message = format!("AI unavailable: {e}");
                    startup::log(&message);
                    self.ai_state = AiState::Unavailable(message.clone());
                    self.status = Some(StatusMsg::error(message));
                    return false;
                }
            }
        }
        true
    }

    // -----------------------------------------------------------------------------------------
    // Tabs

    fn ensure_loaded(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if tab.loaded {
            return;
        }
        let id = tab.meta.id;
        let content = match self.preloaded.take_if(|(preloaded, _)| *preloaded == id) {
            Some((_, content)) => content,
            None => doc::load_content(&tab.meta),
        };
        match content {
            Ok(loaded) => tab.apply_loaded(loaded),
            Err(message) => {
                // Never overwrite what could not be read: treat the tab as clean and empty.
                tab.meta.has_backup = false;
                let crlf = tab.meta.crlf;
                tab.apply_loaded(doc::Loaded {
                    crlf,
                    ..doc::Loaded::default()
                });
                tab.saved_rev = Some(tab.rev);
                self.status = Some(StatusMsg::error(message));
            }
        }
    }

    fn activate(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.ensure_loaded(index);
        let mut index = index;
        let leaving = self.active;
        let leaving_busy = self
            .op
            .as_ref()
            .is_some_and(|op| self.tabs.get(leaving).is_some_and(|t| t.meta.id == op.tab_id));
        // Opening a previous tab closes the still-empty "Untitled" tab.
        if leaving != index
            && leaving < self.tabs.len()
            && self.tabs[index].from_previous
            && self.tabs[leaving].is_pristine()
            && !leaving_busy
        {
            self.tabs.remove(leaving);
            if leaving < index {
                index -= 1;
            }
        }
        self.active = index;
        self.after_tab_change();
    }

    fn after_tab_change(&mut self) {
        self.hub_open = false;
        self.notes_open = false;
        self.more_open = false;
        self.file_open = false;
        self.find.current = None;
        self.find.reveal = false;
        self.find.cache = None;
        self.find.focus = false;
        self.edit_command = None;
        self.focus_editor = true;
        self.selection = None;
        self.input = None;
        self.schedule_persist();
    }

    fn new_tab(&mut self) {
        let id = self.alloc_id();
        self.tabs.push(Tab::new_untitled(id));
        self.active = self.tabs.len() - 1;
        self.after_tab_change();
    }

    fn cycle(&mut self, step: isize) {
        let count = self.tabs.len();
        if count < 2 {
            return;
        }
        let next = (self.active.cast_signed() + step).rem_euclid(count.cast_signed());
        self.activate(next.cast_unsigned());
    }

    fn restore_hidden(&mut self, open_first: bool) {
        let restored = std::mem::take(&mut self.hidden);
        let first_new = self.tabs.len();
        self.tabs.extend(restored.into_iter().map(Tab::from_previous));
        if open_first {
            let target = self
                .tabs
                .iter()
                .position(|t| t.from_previous && !t.loaded)
                .unwrap_or(first_new);
            self.activate(target);
        }
        self.schedule_persist();
    }

    fn open_path(&mut self, path: &Path) {
        if let Some(index) = self.tabs.iter().position(|t| t.meta.path.as_deref() == Some(path)) {
            self.activate(index);
            return;
        }
        if let Some(index) = self.hidden.iter().position(|m| m.path.as_deref() == Some(path)) {
            let meta = self.hidden.remove(index);
            self.tabs.push(Tab::from_previous(meta));
            let index = self.tabs.len() - 1;
            self.activate(index);
            return;
        }
        match doc::read_file(path) {
            Ok(loaded) => {
                let id = self.alloc_id();
                let tab = Tab::from_file(id, path.to_path_buf(), loaded);
                if self.tabs.get(self.active).is_some_and(Tab::is_pristine) {
                    self.tabs[self.active] = tab;
                } else {
                    self.tabs.push(tab);
                    self.active = self.tabs.len() - 1;
                }
                self.after_tab_change();
            }
            Err(message) => self.status = Some(StatusMsg::error(message)),
        }
    }

    fn open_dialog(&mut self, frame: &eframe::Frame) {
        let files = rfd::FileDialog::new()
            .set_title("Open")
            .add_filter(
                "Text and Markdown",
                &["txt", "md", "markdown", "log", "csv", "json", "xml", "yaml", "yml", "ini", "toml"],
            )
            .add_filter("All files", &["*"])
            .set_parent(frame)
            .pick_files();
        for path in files.unwrap_or_default() {
            self.open_path(&path);
        }
    }

    /// Save the tab (asking for a path when needed). Returns `true` when written.
    fn save(&mut self, index: usize, save_as: bool, frame: &eframe::Frame) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        self.ensure_loaded(index);
        let tab = &self.tabs[index];
        let path = match (&tab.meta.path, save_as) {
            (Some(path), false) => Some(path.clone()),
            _ => {
                let extension = if tab.meta.mode == Mode::Markdown { "md" } else { "txt" };
                let stem: String = tab
                    .title()
                    .chars()
                    .filter(|&c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\u{2026}'))
                    .collect();
                let stem = if stem.trim().is_empty() { "Untitled".to_owned() } else { stem.trim().to_owned() };
                let mut dialog = rfd::FileDialog::new()
                    .set_title("Save as")
                    .set_file_name(format!("{stem}.{extension}"))
                    .add_filter("Text", &["txt"])
                    .add_filter("Markdown", &["md"])
                    .add_filter("All files", &["*"])
                    .set_parent(frame);
                if let Some(dir) = tab.meta.path.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(dir);
                }
                dialog.save_file()
            }
        };
        let Some(path) = path else {
            return false;
        };
        self.save_to_path(index, path)
    }

    fn save_to_path(&mut self, index: usize, path: PathBuf) -> bool {
        let tab = &mut self.tabs[index];
        let bytes = textio::encode(&tab.text, tab.meta.encoding, tab.meta.crlf);
        match doc::write_file(&path, &bytes) {
            Ok(()) => {
                if tab.meta.path.as_deref() != Some(path.as_path())
                    && doc::is_markdown_path(&path)
                    && tab.meta.mode == Mode::Plain
                {
                    tab.meta.mode = Mode::Markdown;
                    tab.meta.md_auto = false;
                }
                tab.meta.path = Some(path);
                tab.saved_rev = Some(tab.rev);
                if tab.meta.has_backup {
                    doc::delete_backup(tab.meta.id);
                    tab.meta.has_backup = false;
                    tab.backup_rev = None;
                }
                self.status = Some(StatusMsg::info(format!("Saved {}", tab.title())));
                self.schedule_persist();
                true
            }
            Err(e) => {
                let message = format!("Could not save {}: {e}", path.display());
                startup::log(&message);
                self.status = Some(StatusMsg::error(message));
                false
            }
        }
    }

    fn close_tab(&mut self, index: usize, frame: &eframe::Frame) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs[index].is_dirty() {
            let name = self.tabs[index].title();
            let answer = rfd::MessageDialog::new()
                .set_title("NoteVibe")
                .set_description(format!("Save changes to \u{201c}{name}\u{201d} before closing?"))
                .set_buttons(rfd::MessageButtons::YesNoCancel)
                .set_level(rfd::MessageLevel::Warning)
                .set_parent(frame)
                .show();
            match answer {
                rfd::MessageDialogResult::Yes => {
                    if !self.save(index, false, frame) {
                        return;
                    }
                }
                rfd::MessageDialogResult::No => {}
                _ => return,
            }
        }
        let removed = self.tabs.remove(index);
        if removed.meta.has_backup {
            doc::delete_backup(removed.meta.id);
        }
        if self.op.as_ref().is_some_and(|op| op.tab_id == removed.meta.id)
            && let Some(op) = self.op.take()
            && let Some(ai) = &self.ai
        {
            let _ = ai.send(ai::Command::Cancel { id: op.id });
        }
        if self.tabs.is_empty() {
            let id = self.alloc_id();
            self.tabs.push(Tab::new_untitled(id));
        }
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.ensure_loaded(self.active);
        self.after_tab_change();
    }

    fn toggle_mode(&mut self) {
        let tab = &mut self.tabs[self.active];
        match tab.meta.mode {
            Mode::Plain => {
                tab.meta.mode = Mode::Markdown;
                tab.meta.md_auto = false;
            }
            Mode::Markdown => {
                tab.meta.mode = Mode::Plain;
                if tab.meta.md_auto {
                    tab.meta.md_dismissed = true;
                }
                tab.meta.md_auto = false;
                tab.detector = markdown::Detector::default();
            }
        }
        self.focus_editor = true;
        self.schedule_persist();
    }

    fn apply(&mut self, action: TabAction, ctx: &egui::Context, frame: &eframe::Frame) {
        match action {
            TabAction::Activate(index) => self.activate(index),
            TabAction::ActivateHidden(index) => {
                let meta = self.hidden.remove(index);
                self.tabs.push(Tab::from_previous(meta));
                self.activate(self.tabs.len() - 1);
            }
            TabAction::Close(index) => self.close_tab(index, frame),
            TabAction::New => {
                self.settings_open = false;
                self.new_tab();
            }
            TabAction::Minimize => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
            TabAction::ToggleMaximize => {
                let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            }
            TabAction::CloseWindow => ctx.send_viewport_cmd(ViewportCommand::Close),
            TabAction::Open => self.open_dialog(frame),
            TabAction::Save => { self.save(self.active, false, frame); }
            TabAction::SaveAs => { self.save(self.active, true, frame); }
            TabAction::Settings => {
                self.settings_open = true;
                self.file_open = false;
                self.notes_open = false;
                self.more_open = false;
                self.hub_open = false;
                self.input = None;
                self.find.open = false;
                self.focus_editor = false;
                if let Some(focused) = ctx.memory(|memory| memory.focused()) {
                    ctx.memory_mut(|memory| memory.surrender_focus(focused));
                }
            }
            TabAction::CheckUpdates => {
                self.updates_open = true;
                self.file_open = false;
                self.hub_open = false;
                self.begin_update(ctx, None);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Input

    fn change_text_size(&mut self, delta: f32) {
        let size = (self.text_size + delta).clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE);
        if size != self.text_size {
            self.text_size = size;
            self.status = Some(StatusMsg::info(format!("Text size: {size:.0}")));
            self.schedule_persist();
        }
    }

    fn handle_text_size_input(&mut self, raw: &mut egui::RawInput) {
        raw.events.retain(|event| {
            let delta = match event {
                egui::Event::Key { key, pressed, modifiers, .. }
                    if modifiers.ctrl && !modifiers.alt
                        && matches!(key, Key::Plus | Key::Equals | Key::Minus) =>
                {
                    if !pressed {
                        return false;
                    }
                    if *key == Key::Minus { -1.0 } else { 1.0 }
                }
                egui::Event::MouseWheel { delta, modifiers, .. }
                    if modifiers.ctrl && !modifiers.alt && delta.y != 0.0 => delta.y.signum(),
                _ => return true,
            };
            self.change_text_size(delta);
            false
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let command = Modifiers::COMMAND;
        let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let pressed = |modifiers: Modifiers, key: Key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if (self.hub_open || self.file_open || self.notes_open || self.more_open || self.settings_open || self.updates_open || self.find.open)
            && pressed(Modifiers::NONE, Key::Escape)
        {
            if self.updates_open && self.settings_open {
                self.updates_open = false;
                return;
            }
            self.hub_open = false;
            self.file_open = false;
            self.notes_open = false;
            self.more_open = false;
            self.settings_open = false;
            self.updates_open = false;
            self.find.open = false;
            self.find.focus = false;
            self.focus_editor = true;
        }
        if self.settings_open {
            return;
        }
        if !self.settings_open && !self.updates_open && !self.editor_locked() {
            if pressed(command, Key::F) {
                self.edit_command = Some(EditCommand::Find);
            } else if pressed(Modifiers::SHIFT, Key::F3) {
                self.edit_command = Some(EditCommand::FindPrevious);
            } else if pressed(Modifiers::NONE, Key::F3) {
                self.edit_command = Some(EditCommand::FindNext);
            }
        }
        if pressed(command, Key::K) {
            self.toggle_hub();
        }
        // Most specific first: consume_key ignores extra Shift.
        if pressed(command_shift, Key::S) {
            self.save(self.active, true, frame);
        } else if pressed(command, Key::S) {
            self.save(self.active, false, frame);
        }
        if pressed(command_shift, Key::T) {
            self.restore_hidden(true);
        } else if pressed(command, Key::T) || pressed(command, Key::N) {
            self.new_tab();
        }
        if pressed(command, Key::O) {
            self.open_dialog(frame);
        }
        if pressed(command, Key::W) || pressed(command, Key::F4) {
            self.close_tab(self.active, frame);
        }
        if pressed(command_shift, Key::Tab) || pressed(command, Key::PageUp) {
            self.cycle(-1);
        } else if pressed(command, Key::Tab) || pressed(command, Key::PageDown) {
            self.cycle(1);
        }
        if pressed(command_shift, Key::M) {
            self.toggle_mode();
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        for path in paths {
            self.open_path(&path);
        }
    }

    fn track_window(&mut self, ctx: &egui::Context) {
        let (maximized, minimized, inner) = ctx.input(|i| {
            let viewport = i.viewport();
            (viewport.maximized, viewport.minimized, viewport.inner_rect)
        });
        if let Some(maximized) = maximized {
            self.maximized = maximized;
        }
        if !self.maximized
            && minimized != Some(true)
            && let Some(rect) = inner
        {
            self.window_size = Some([rect.width(), rect.height()]);
        }
    }

    /// Resize zones along the window edges (the custom frame has no native border).
    fn resize_edge(ctx: &egui::Context) -> Option<(ResizeDirection, CursorIcon)> {
        use ResizeDirection as D;
        let (maximized, fullscreen, pos) = ctx.input(|i| {
            let viewport = i.viewport();
            (
                viewport.maximized.unwrap_or(false),
                viewport.fullscreen.unwrap_or(false),
                i.pointer.hover_pos(),
            )
        });
        if maximized || fullscreen {
            return None;
        }
        let pos = pos?;
        let rect = ctx.content_rect();
        let left = pos.x - rect.left() < RESIZE_EDGE;
        let right = rect.right() - pos.x < RESIZE_EDGE;
        let top = pos.y - rect.top() < RESIZE_EDGE;
        let bottom = rect.bottom() - pos.y < RESIZE_EDGE;
        match (left, right, top, bottom) {
            (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNwSe)),
            (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNeSw)),
            (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeNeSw)),
            (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeNwSe)),
            (true, _, _, _) => Some((D::West, CursorIcon::ResizeHorizontal)),
            (_, true, _, _) => Some((D::East, CursorIcon::ResizeHorizontal)),
            (_, _, true, _) => Some((D::North, CursorIcon::ResizeVertical)),
            (_, _, _, true) => Some((D::South, CursorIcon::ResizeVertical)),
            _ => None,
        }
    }

    fn apply_edge(&self, ctx: &egui::Context) {
        if let Some((direction, icon)) = self.edge {
            ctx.set_cursor_icon(icon);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
            }
        }
    }

    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let tab = &self.tabs[self.active];
        let dirty = if tab.is_dirty() { "\u{2022} " } else { "" };
        let title = format!("{dirty}{} \u{2014} NoteVibe", tab.title());
        if title != self.window_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Compact title bar

    fn title_bar(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let colors = theme::palette(ui.ctx());
        let mut actions: Vec<TabAction> = Vec::new();
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let on_edge = self.edge.is_some();
        egui::Panel::top("nv-titlebar")
            .exact_size(TITLE_H)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(colors.title))
            .show(ui, |ui| {
                let bar = ui.max_rect();
                let drag = ui.interact(bar, Id::unique("nv-titlebar-drag"), Sense::click_and_drag());
                ui.painter()
                    .hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, colors.hairline));
                let buttons_w = if self.native_frame { 0.0 } else { WINDOW_BUTTON_W * 3.0 };
                let more_rect = Rect::from_min_size(
                    pos2(bar.right() - buttons_w - 32.0, bar.top() + 7.0),
                    vec2(28.0, 32.0),
                );
                let theme_rect = more_rect.translate(vec2(-32.0, 0.0));
                let response = ui.interact(theme_rect, Id::unique("nv-appearance"), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(theme_rect, CornerRadius::same(8), colors.hover);
                }
                draw_theme_icon(ui.painter(), theme_rect.center(), ui.visuals().dark_mode, colors.ink);
                self.appearance_anchor = theme_rect;
                if response.clicked() {
                    self.appearance = if ui.visuals().dark_mode {
                        Appearance::Light
                    } else {
                        Appearance::Dark
                    };
                    self.appearance.apply(ui.ctx());
                    self.schedule_persist();
                    self.hub_open = false;
                    self.file_open = false;
                    self.notes_open = false;
                    self.more_open = false;
                }
                response.on_hover_text(if ui.visuals().dark_mode {
                    "Switch to light mode"
                } else {
                    "Switch to dark mode"
                });
                let file_rect = Rect::from_min_size(
                    pos2(bar.left() + 6.0, bar.top() + 7.0),
                    vec2(32.0, 32.0),
                );
                let response = ui.interact(file_rect, Id::unique("nv-file-menu"), Sense::click());
                if response.hovered() || self.file_open {
                    ui.painter().rect_filled(file_rect, CornerRadius::same(8), colors.hover);
                }
                for offset in [-5.0, 0.0, 5.0] {
                    ui.painter().hline(
                        file_rect.center().x - 7.0..=file_rect.center().x + 7.0,
                        file_rect.center().y + offset,
                        Stroke::new(1.5, colors.ink),
                    );
                }
                self.file_anchor = file_rect;
                if response.clicked() {
                    self.file_open = !self.file_open;
                    self.hub_open = false;
                    self.settings_open = false;
                    self.notes_open = false;
                    self.more_open = false;
                    self.input = None;
                    self.focus_editor = !self.file_open;
                }
                response.widget_info(|| egui::WidgetInfo::labeled(
                    egui::Role::Button, true, "Main menu",
                ));
                response.on_hover_text("Main menu");
                ui.painter().text(
                    pos2(bar.left() + 54.0, bar.center().y),
                    Align2::CENTER_CENTER,
                    "N",
                    FontId::new(19.0, theme::bold()),
                    colors.accent,
                );
                ui.painter().text(
                    pos2(bar.left() + 72.0, bar.center().y),
                    Align2::LEFT_CENTER,
                    "NoteVibe",
                    FontId::new(14.0, theme::semibold()),
                    colors.ink,
                );
                let new_width = if bar.width() < 560.0 { 30.0 } else { 72.0 };
                let new_rect = Rect::from_min_size(
                    pos2(theme_rect.left() - new_width - 2.0, bar.top() + 7.0),
                    vec2(new_width, 32.0),
                );
                self.new_anchor = new_rect;
                let new_label = if new_width > 30.0 { "+ New" } else { "+" };
                if ui.put(new_rect, egui::Button::new(egui::RichText::new(new_label).color(colors.accent))
                    .fill(colors.title)
                    .stroke(Stroke::new(1.0, colors.accent.gamma_multiply(0.55))))
                    .on_hover_text("New note (Ctrl+N)")
                    .clicked()
                {
                    self.notes_open = false;
                    self.more_open = false;
                    self.file_open = false;
                    actions.push(TabAction::New);
                }
                let divider_x = bar.left() + 144.0;
                ui.painter().vline(divider_x, bar.top() + 12.0..=bar.bottom() - 12.0,
                    Stroke::new(1.0, colors.hairline));
                let notes_rect = Rect::from_min_max(
                    pos2(divider_x + 10.0, bar.top() + 7.0),
                    pos2((new_rect.left() - 10.0).min(divider_x + 270.0), bar.bottom() - 7.0),
                );
                self.notes_anchor = notes_rect;
                let title = self.tabs[self.active].title();
                let dirty = self.tabs[self.active].is_dirty();
                let save_state = self.tabs[self.active].save_state();
                let response = ui.put(notes_rect, egui::Button::new("")
                    .fill(if self.notes_open { colors.hover } else { colors.title })
                    .stroke(Stroke::new(1.0, colors.hairline))
                    .selected(self.notes_open));
                response.widget_info(|| egui::WidgetInfo::labeled(
                    egui::Role::Button, true, format!("Switch note: {title}\n{}", save_state.tooltip()),
                ));
                let galley = elided(ui.painter(), &title, FontId::proportional(13.0),
                    colors.ink, (notes_rect.width() - if dirty { 46.0 } else { 34.0 }).max(1.0));
                ui.painter().galley(
                    pos2(notes_rect.left() + 10.0, notes_rect.center().y - galley.size().y / 2.0),
                    galley, colors.ink,
                );
                if dirty {
                    ui.painter().circle_filled(
                        pos2(notes_rect.right() - 28.0, notes_rect.center().y),
                        2.5, if save_state == SaveState::SavedUnnamed {
                            colors.accent.gamma_multiply(0.4)
                        } else {
                            colors.accent
                        },
                    );
                }
                let chevron_y = if self.notes_open { -2.0 } else { 2.0 };
                ui.painter().add(egui::Shape::line(
                    vec![
                        pos2(notes_rect.right() - 16.0, notes_rect.center().y - chevron_y),
                        pos2(notes_rect.right() - 12.0, notes_rect.center().y + chevron_y),
                        pos2(notes_rect.right() - 8.0, notes_rect.center().y - chevron_y),
                    ],
                    Stroke::new(1.2, colors.muted),
                ));
                if response.clicked() {
                    self.notes_open = !self.notes_open;
                    self.file_open = false;
                    self.more_open = false;
                    self.hub_open = false;
                    self.settings_open = false;
                    self.input = None;
                    self.focus_editor = !self.notes_open;
                }
                response.on_hover_text(format!("Switch note\n{title}\n{}", save_state.tooltip()));
                self.more_anchor = more_rect;
                let response = ui.put(more_rect, egui::Button::new("\u{2026}")
                    .selected(self.more_open).frame_when_inactive(self.more_open));
                response.widget_info(|| egui::WidgetInfo::labeled(
                    egui::Role::Button, true, "Note actions",
                ));
                if response.clicked() {
                    self.more_open = !self.more_open;
                    self.notes_open = false;
                    self.file_open = false;
                    self.hub_open = false;
                    self.settings_open = false;
                    self.input = None;
                    self.focus_editor = !self.more_open;
                }
                response.on_hover_text("Note actions");
                if !self.native_frame {
                    ui.painter().vline(bar.right() - buttons_w - 4.0,
                        bar.top() + 12.0..=bar.bottom() - 12.0, Stroke::new(1.0, colors.hairline));
                    Self::draw_window_buttons(ui, bar, maximized, &mut actions);
                    if !on_edge {
                        if drag.double_clicked() {
                            actions.push(TabAction::ToggleMaximize);
                        } else if drag.drag_started() {
                            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    }
                }
            });
        if let Some(action) = actions.into_iter().next() {
            self.apply(action, ui.ctx(), frame);
        }
    }

    fn show_notes(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.notes_open {
            return;
        }
        let mut chosen = None;
        let mut visible = Vec::new();
        let mut scrolled = false;
        let area = egui::Area::new(Id::unique("nv-note-switcher"))
            .order(Order::Foreground)
            .constrain_to(ctx.content_rect().shrink(8.0))
            .fixed_pos(self.notes_anchor.left_bottom() + vec2(0.0, 6.0))
            .fade_in(false)
            .show(ctx, |ui| {
                popover_frame(ctx).inner_margin(8).show(ui, |ui| {
                    ui.set_width(300.0_f32.min(ctx.content_rect().width() - 32.0));
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let scroll = egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 90.0).max(80.0))
                        .show(ui, |ui| {
                            ui.small(egui::RichText::new("OPEN NOTES").color(theme::palette(ctx).soft));
                            for (index, tab) in self.tabs.iter().enumerate().filter(|(_, tab)| tab.loaded) {
                                let title = tab.title();
                                let response = ui.add_sized(vec2(ui.available_width(), 32.0),
                                    egui::Button::selectable(index == self.active,
                                        format!("{}  {title}{}", if index == self.active { "\u{2713}" } else { "\u{2022}" },
                                            if tab.is_dirty() { " *" } else { "" }))
                                        .shortcut_text("").wrap())
                                    .on_hover_text(tab.meta.path.as_ref().map_or_else(|| title.clone(), |p| p.display().to_string()));
                                if response.rect.intersects(ui.clip_rect()) {
                                    visible.push(crate::grouping::Note { id: tab.meta.id, title });
                                }
                                if response.clicked() {
                                    chosen = Some(TabAction::Activate(index));
                                }
                            }
                            if !self.hidden.is_empty() || self.tabs.iter().any(|tab| !tab.loaded) {
                                ui.separator();
                                ui.small(egui::RichText::new("PREVIOUS SESSION").color(theme::palette(ctx).soft));
                                for (index, tab) in self.tabs.iter().enumerate().filter(|(_, tab)| !tab.loaded) {
                                    let response = ui.add_sized(vec2(ui.available_width(), 32.0),
                                        egui::Button::selectable(index == self.active,
                                            format!("\u{21ba}  {}", tab.title())).shortcut_text("").wrap())
                                        .on_hover_text(tab.meta.path.as_ref().map_or_else(|| tab.title(), |p| p.display().to_string()));
                                    if response.rect.intersects(ui.clip_rect()) {
                                        visible.push(crate::grouping::Note { id: tab.meta.id, title: tab.title() });
                                    }
                                    if response.clicked() {
                                        chosen = Some(TabAction::Activate(index));
                                    }
                                }
                                for (index, meta) in self.hidden.iter().enumerate() {
                                    let title = Tab::from_previous(meta.clone()).title();
                                    let response = ui.add_sized(vec2(ui.available_width(), 32.0),
                                        egui::Button::new(format!("\u{21ba}  {}", Tab::from_previous(meta.clone()).title()))
                                            .frame_when_inactive(false).shortcut_text("").wrap())
                                        .on_hover_text(meta.path.as_ref().map_or_else(|| meta.title.clone(), |p| p.display().to_string()));
                                    if response.rect.intersects(ui.clip_rect()) {
                                        visible.push(crate::grouping::Note { id: meta.id, title });
                                    }
                                    if response.clicked() {
                                        chosen = Some(TabAction::ActivateHidden(index));
                                    }
                                }
                            }
                        });
                    scrolled = (scroll.state.clamped_offset().y - self.grouping.scroll_offset).abs() > 0.5
                        && ctx.input(|i| i.pointer.any_down() || i.raw.events.iter().any(|event| {
                            matches!(event, egui::Event::MouseWheel { delta, .. } if delta.y != 0.0)
                        }))
                        && ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| scroll.inner_rect.expand(16.0).contains(p)));
                    self.grouping.scroll_offset = scroll.state.clamped_offset().y;
                });
            });
        if chosen.is_some() || scrolled {
            self.grouping.record(self.ai_grouping_suggestions, visible, Instant::now());
        }
        if let Some(action) = chosen {
            self.notes_open = false;
            self.focus_editor = true;
            self.apply(action, ctx, frame);
        } else if clicked_outside(ctx, area.response.rect, self.notes_anchor) {
            self.notes_open = false;
            self.focus_editor = true;
        }
    }

    fn show_note_actions(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.more_open {
            return;
        }
        let mut chosen = None;
        let area = egui::Area::new(Id::unique("nv-note-actions"))
            .order(Order::Foreground)
            .constrain_to(ctx.content_rect().shrink(8.0))
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(self.more_anchor.right_bottom() + vec2(0.0, 6.0))
            .fade_in(false)
            .show(ctx, |ui| {
                popover_frame(ctx).inner_margin(8).show(ui, |ui| {
                    ui.set_width(220.0);
                    for (label, shortcut, action) in [
                        ("Save as...", "Ctrl+Shift+S", TabAction::SaveAs),
                        ("Close note", "Ctrl+W", TabAction::Close(self.active)),
                    ] {
                        if ui.add(egui::Button::new(label).shortcut_text(shortcut)
                            .min_size(vec2(ui.available_width(), 30.0))).clicked()
                        {
                            chosen = Some(action);
                        }
                    }
                });
            });
        if let Some(action) = chosen {
            self.more_open = false;
            self.focus_editor = true;
            self.apply(action, ctx, frame);
        } else if clicked_outside(ctx, area.response.rect, self.more_anchor) {
            self.more_open = false;
            self.focus_editor = true;
        }
    }

    fn draw_window_buttons(ui: &mut Ui, bar: Rect, maximized: bool, actions: &mut Vec<TabAction>) {
        let colors = theme::palette(ui.ctx());
        let painter = ui.painter().clone();
        let buttons = [WindowButton::Minimize, WindowButton::Maximize, WindowButton::Close];
        for (slot, kind) in buttons.into_iter().enumerate() {
            let left = bar.right() - WINDOW_BUTTON_W * (3 - slot) as f32;
            let rect = Rect::from_min_size(pos2(left, bar.top()), vec2(WINDOW_BUTTON_W, bar.height() - 1.0));
            let response = ui.interact(rect, Id::unique(("nv-window-button", slot)), Sense::click());
            let hovered = response.hovered();
            let background = match (kind, hovered) {
                (WindowButton::Close, true) => colors.accent,
                (_, true) => colors.hover,
                _ => colors.title,
            };
            let fg = if kind == WindowButton::Close && hovered { WHITE } else { colors.ink };
            if hovered {
                painter.rect_filled(rect, CornerRadius::ZERO, background);
            }
            let c = pos2(rect.center().x.round() + 0.5, rect.center().y.round() + 0.5);
            let s = 5.0;
            let stroke = Stroke::new(1.0, fg);
            match kind {
                WindowButton::Minimize => {
                    painter.hline((c.x - s)..=(c.x + s), c.y, stroke);
                }
                WindowButton::Maximize if maximized => {
                    let back = Rect::from_min_max(pos2(c.x - s + 2.0, c.y - s), pos2(c.x + s, c.y + s - 2.0));
                    let front = Rect::from_min_max(pos2(c.x - s, c.y - s + 2.0), pos2(c.x + s - 2.0, c.y + s));
                    painter.rect_stroke(back, CornerRadius::ZERO, stroke, StrokeKind::Middle);
                    painter.rect_filled(front, CornerRadius::ZERO, background);
                    painter.rect_stroke(front, CornerRadius::ZERO, stroke, StrokeKind::Middle);
                }
                WindowButton::Maximize => {
                    let square = Rect::from_center_size(c, vec2(2.0 * s, 2.0 * s));
                    painter.rect_stroke(square, CornerRadius::ZERO, stroke, StrokeKind::Middle);
                }
                WindowButton::Close => {
                    painter.line_segment([c + vec2(-s, -s), c + vec2(s, s)], stroke);
                    painter.line_segment([c + vec2(-s, s), c + vec2(s, -s)], stroke);
                }
            }
            if response.clicked() {
                actions.push(match kind {
                    WindowButton::Minimize => TabAction::Minimize,
                    WindowButton::Maximize => TabAction::ToggleMaximize,
                    WindowButton::Close => TabAction::CloseWindow,
                });
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Status bar

    fn ai_busy(&self) -> bool {
        self.op.as_ref().is_some_and(|op| !op.done) || matches!(self.ai_state, AiState::Starting)
    }

    fn ai_tooltip(&self) -> String {
        match &self.ai_state {
            AiState::Off => "Copilot \u{2014} select text to Rewrite, make it Formal or Shorter, Translate or Ask.\nCopilot starts on the first AI action.".to_owned(),
            AiState::Starting => "Starting Copilot\u{2026}".to_owned(),
            AiState::Ready(description) => format!("{description}\nSelect text to use AI actions."),
            AiState::Unavailable(message) => message.clone(),
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let colors = theme::palette(ui.ctx());
        let mut toggle = false;
        egui::Panel::bottom("nv-status")
            .exact_size(STATUS_H)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(colors.title))
            .show(ui, |ui| {
                let bar = ui.max_rect();
                ui.painter().hline(bar.x_range(), bar.top() + 0.5, Stroke::new(1.0, colors.hairline));
                let painter = ui.painter().with_clip_rect(Rect::from_min_max(
                    bar.min,
                    pos2(bar.right() - COMPANION_CLEARANCE, bar.bottom()),
                ));
                let small = FontId::proportional(12.0);
                let y = bar.center().y;
                let numbers_rect = Rect::from_min_size(
                    pos2(bar.left() + 16.0, y - 12.0),
                    vec2(28.0, 24.0),
                );
                let response = ui.put(numbers_rect, egui::Button::new(
                    egui::RichText::new("42").monospace().color(
                        if self.show_line_numbers { colors.ink } else { colors.faint.gamma_multiply(0.55) },
                    ))
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .selected(self.show_line_numbers)
                    .frame_when_inactive(self.show_line_numbers));
                response.widget_info(|| egui::WidgetInfo::selected(
                    egui::Role::CheckBox, true, self.show_line_numbers, "Line numbers",
                ));
                if response.clicked() {
                    self.show_line_numbers = !self.show_line_numbers;
                    self.schedule_persist();
                    self.focus_editor = true;
                }
                response.on_hover_text(if self.show_line_numbers {
                    "Hide line numbers"
                } else {
                    "Show line numbers"
                });
                let tab = &self.tabs[self.active];
                let encoding = tab.meta.encoding.label();
                let mut x = numbers_rect.right() + 12.0;

                let mode_rect = match tab.meta.mode {
                    Mode::Plain => {
                        let label = painter.text(pos2(x, y), Align2::LEFT_CENTER, "Plain text", small.clone(), colors.muted);
                        let dot = painter.text(pos2(label.right() + 7.0, y), Align2::LEFT_CENTER, "\u{00b7}", small.clone(), colors.muted);
                        let enc = painter.text(pos2(dot.right() + 7.0, y), Align2::LEFT_CENTER, encoding, small.clone(), colors.muted);
                        x = enc.right();
                        label
                    }
                    Mode::Markdown => {
                        let foreground = theme::accent_text(ui.ctx());
                        let galley = painter.layout_no_wrap("Markdown".to_owned(), FontId::new(11.5, theme::semibold()), foreground);
                        let pill = Rect::from_min_size(pos2(x, y - 9.0), vec2(galley.size().x + 16.0, 18.0));
                        painter.rect_filled(pill, CornerRadius::same(9), colors.accent);
                        painter.galley(pill.center() - galley.size() / 2.0, galley, foreground);
                        let hint = if tab.meta.md_auto {
                            "detected \u{00b7} click to revert to plain text"
                        } else {
                            "click to switch to plain text"
                        };
                        let text = painter.text(pos2(pill.right() + 10.0, y), Align2::LEFT_CENTER, hint, small.clone(), colors.muted);
                        x = text.right();
                        pill.union(text)
                    }
                };
                let mode = ui.interact(mode_rect.expand(3.0), Id::unique("nv-mode"), Sense::click());
                if mode.hovered() {
                    painter.hline(mode_rect.x_range(), mode_rect.bottom() + 1.0, Stroke::new(1.0, colors.faint));
                }
                if mode.clicked() {
                    toggle = true;
                }
                mode.on_hover_text(match tab.meta.mode {
                    Mode::Plain => "Switch to Markdown (Ctrl+Shift+M)",
                    Mode::Markdown => "Show as plain text (Ctrl+Shift+M)",
                });

                if self.ai_busy() {
                    let dot = painter.text(pos2(x + 7.0, y), Align2::LEFT_CENTER, "\u{00b7}", small.clone(), colors.muted);
                    let center = pos2(dot.right() + 14.0, y);
                    spinner(&painter, center, ui.input(|i| i.time));
                    painter.text(pos2(center.x + 11.0, y), Align2::LEFT_CENTER, "AI working\u{2026}", small.clone(), colors.ink);
                    x = center.x + 90.0;
                    ui.ctx().request_repaint();
                }

                let mark = companion_rect(bar);
                self.hub_anchor = mark;
                let mut right = mark.left() - 12.0;
                if tab.meta.mode == Mode::Markdown {
                    let enc = painter.text(pos2(right, y), Align2::RIGHT_CENTER, encoding, small.clone(), colors.muted);
                    right = enc.left() - 12.0;
                }
                if let Some(message) = &self.status
                    && Instant::now() < message.until
                {
                    let color = if message.error { colors.accent } else { colors.muted };
                    let galley = elided(&painter, &message.text, small, color, (right - x - 24.0).max(40.0));
                    painter.galley(pos2(right - galley.size().x, y - galley.size().y / 2.0), galley, color);
                }
            });
        if toggle {
            self.toggle_mode();
        }
        if let Some(message) = &self.status {
            let now = Instant::now();
            if now >= message.until {
                self.status = None;
            } else {
                ui.ctx().request_repaint_after(message.until - now);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // On-demand command surfaces

    fn update_error(&mut self, message: String) {
        startup::log(&message);
        self.status = Some(StatusMsg::error(message.clone()));
        self.update_message = message;
        self.update_failed = true;
    }

    fn begin_update(&mut self, ctx: &egui::Context, update: Option<updates::Update>) {
        if self.update_worker.is_some() {
            return;
        }
        self.update_failed = false;
        self.update_installing = false;
        self.update_message = if update.is_some() {
            "Downloading and verifying the update...".into()
        } else {
            "Checking GitHub releases...".into()
        };
        match updates::start(ctx, update) {
            Ok(receiver) => self.update_worker = Some(receiver),
            Err(message) => self.update_error(message),
        }
    }

    fn poll_updates(&mut self) {
        let Some(receiver) = &self.update_worker else { return };
        let event = match receiver.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.update_worker = None;
                self.update_error("The update worker stopped. Check again to retry.".into());
                return;
            }
        };
        self.update_worker = None;
        match event {
            updates::Event::Checked(Ok(update)) => {
                self.update_message = match &update {
                    Some(update) => format!("NoteVibe {} is available.", update.version),
                    None => "You are up to date.".into(),
                };
                self.available_update = update;
            }
            updates::Event::Downloaded(Ok(path)) => {
                match updates::launch_installer(&path) {
                    Ok(()) => {
                        self.update_installing = true;
                        self.update_message = "Installer opened. Follow its prompts to update this copy of NoteVibe. Close NoteVibe when asked, then relaunch it.".into();
                    }
                    Err(message) => self.update_error(message),
                }
            }
            updates::Event::Checked(Err(message)) | updates::Event::Downloaded(Err(message)) => {
                self.update_error(message);
            }
        }
    }

    fn show_updates(&mut self, ctx: &egui::Context) {
        if !self.updates_open { return; }
        let mut open = true;
        let window = egui::Window::new("NoteVibe updates")
            .id(Id::unique("nv-updates"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .vscroll(true)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(format!("Installed version: {}", env!("NOTEVIBE_BUILD_VERSION")));
                ui.hyperlink_to("GitHub releases", updates::RELEASES_URL);
                ui.separator();
                if self.update_failed {
                    ui.colored_label(theme::palette(ctx).accent, &self.update_message);
                } else {
                    ui.label(&self.update_message);
                }
                if self.update_worker.is_some() {
                    ui.spinner();
                }
                if let Some(update) = self.available_update.clone() {
                    ui.small("Downloads the Windows x64 installer, verifies its checksum, and opens it. The installer includes the Copilot runtime. Your notes and settings are kept.");
                    if ui.add_enabled(self.update_worker.is_none() && !self.update_installing,
                        egui::Button::new(format!("Update to {}", update.version))).clicked() {
                        self.begin_update(ctx, Some(update));
                    }
                }
                if ui.add_enabled(self.update_worker.is_none() && !self.update_installing,
                    egui::Button::new("Check for updates")).clicked() {
                    self.begin_update(ctx, None);
                }
            });
        let outside = self.edge.is_none()
            && window.is_some_and(|window| clicked_outside(ctx, window.response.rect, Rect::NOTHING));
        self.updates_open = open && !outside;
        if !self.updates_open {
            self.focus_editor = true;
        }
    }

    fn show_settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        let previous = (self.workflow, self.design_style, self.autosave, self.ai_internet_search, self.ai_proactive, self.ai_grouping_suggestions);
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = colors.title;
        widgets.inactive.bg_fill = colors.title;
        widgets.inactive.bg_stroke = Stroke::new(1.0, colors.hairline);
        widgets.hovered.weak_bg_fill = colors.hover;
        widgets.hovered.bg_fill = colors.hover;
        widgets.active.weak_bg_fill = colors.selection;
        widgets.active.bg_fill = colors.selection;
        egui::Panel::top("nv-settings-heading")
            .show_separator_line(false)
            .frame(Frame::NONE.fill(colors.background).inner_margin(Margin {
                left: 20,
                right: 20,
                top: 16,
                bottom: 18,
            }))
            .show(ui, |ui| {
                let offset = ((ui.available_width() - 840.0) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(offset);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().min(840.0));
                        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                        if ui.add(egui::Button::new("Back to note").min_size(vec2(112.0, 32.0))).clicked() {
                            self.settings_open = false;
                            self.focus_editor = true;
                            ctx.request_repaint();
                        }
                        ui.label(
                            egui::RichText::new("Settings")
                                .font(FontId::new(28.0, theme::semibold()))
                                .color(colors.ink),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Make NoteVibe feel like your workspace. Changes are remembered automatically.",
                            )
                            .color(colors.muted),
                        );
                    });
                });
            });
        egui::CentralPanel::no_frame().frame(Frame::NONE.fill(colors.background)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("nv-settings-page").auto_shrink([false, false]).show(ui, |ui| {
                // Keep the content centered without narrowing the page's scroll target.
                let width = (ui.available_width() - 40.0).clamp(1.0, 840.0);
                let margin = ((ui.available_width() - width) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(margin);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = vec2(12.0, 10.0);
                        ui.spacing_mut().interact_size.y = 28.0;
                        self.settings_contents(ui);
                        ui.add_space(32.0);
                    });
                });
            });
        });
        if previous != (self.workflow, self.design_style, self.autosave, self.ai_internet_search, self.ai_proactive, self.ai_grouping_suggestions) {
            if previous.1 != self.design_style {
                theme::install(&ctx, self.appearance, self.design_style);
            }
            if previous.2 != self.autosave {
                self.autosave_due = Instant::now() + Duration::from_secs(u64::from(self.autosave.seconds));
            }
            if previous.5 != self.ai_grouping_suggestions {
                self.grouping.reset();
            }
            if previous.4 != self.ai_proactive {
                self.cancel_proactive();
                self.proactive_schedule.clear();
                if self.ai_proactive && matches!(self.ai_state, AiState::Unavailable(_)) {
                    self.ai = None;
                    self.ai_state = AiState::Off;
                }
            }
            self.schedule_persist();
        }
    }

    fn settings_contents(&mut self, ui: &mut Ui) {
        let colors = theme::palette(ui.ctx());
        settings_section(ui, "Workflow", "Choose how you write and review.");
        ui.columns(2, |columns| {
            for (column, workflow) in columns.iter_mut().zip([Workflow::WritingSheet, Workflow::RevisionBench]) {
                if column
                    .add_sized(
                        [column.available_width(), 36.0],
                        egui::Button::new(workflow.label()).selected(self.workflow == workflow),
                    )
                    .clicked()
                {
                    self.workflow = workflow;
                }
                column.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.label(
                        egui::RichText::new(match workflow {
                            Workflow::WritingSheet => "A centered writing column with notes in a chooser.",
                            Workflow::RevisionBench => "A wider editor with side-by-side AI review, opened on demand.",
                        })
                        .color(colors.muted),
                    );
                });
            }
        });
        settings_section(ui, "Style", "The same workspace, with a different feel.");
        let column_count = if ui.available_width() >= 600.0 { 4 } else { 2 };
        for styles in DesignStyle::ALL.chunks(column_count) {
            ui.columns(column_count, |columns| {
                for (column, &design) in columns.iter_mut().zip(styles) {
                    if settings_style_choice(column, design, self.design_style == design) {
                        self.design_style = design;
                    }
                }
            });
        }
        ui.label(
            egui::RichText::new(match self.design_style {
                DesignStyle::Swiss => "Precise lines, system sans-serif text and a red accent.",
                DesignStyle::Paper => "Warm paper surfaces, serif document text and an amber accent.",
                DesignStyle::Nordic => "Soft surfaces, system sans-serif text and a sage accent.",
                DesignStyle::Mono => "Cool surfaces, fixed-width document text and a blue accent.",
            })
            .color(colors.muted),
        );
        settings_section(ui, "Saving", "Keep your work safe without breaking your flow.");
        ui.checkbox(&mut self.autosave.enabled, "Autosave");
        ui.add_enabled_ui(self.autosave.enabled, |ui| {
            ui.horizontal(|ui| {
                ui.label("Interval (seconds)");
                ui.add(egui::DragValue::new(&mut self.autosave.seconds).range(1..=u32::MAX));
            });
        });
        ui.small("Saves changed files automatically. Untitled notes keep recovery backups.");
        settings_section(ui, "AI", "Control what Copilot can access.");
        ui.checkbox(&mut self.ai_internet_search, "Allow AI internet search");
        ui.small("Lets Copilot search the web and read web pages for new requests. Search queries may include text from your note. Off by default.");
        ui.checkbox(&mut self.ai_grouping_suggestions, "Suggest groups while browsing recent notes");
        ui.small("Off by default. After deliberate clicks or scrolling in the note chooser, Copilot may analyze visible titles in the background. No note contents or paths are sent. Click the idea badge to see advice; notes are never reorganized.");
        ui.small("Grouping analysis starts only after opted-in browsing, independently of writing ideas.");
        ui.checkbox(&mut self.ai_proactive, "Offer proactive writing ideas");
        ui.small("Off by default. After you edit and pause for 5 seconds, Copilot may analyze the active note (24-16,000 characters). Note text is sent to Copilot automatically; background ideas never use internet search.");
        ui.small("Examples: clarify an awkward sentence, flag a request missing a deadline, or offer translation when languages appear accidentally mixed. Intentional bilingual text, names and code should be left alone.");
        ui.small("Copilot asks whether an idea is really helpful first. Only a qualified idea gets a lightbulb, exclamation or sparkle badge on the ink companion. Click to read it; your note never changes automatically.");
        ui.small("At most one background analysis per minute, only after edits. Turning this off cancels pending analysis and clears ideas. Copilot otherwise starts only when you submit an AI action; opting in also warms it after the first frame.");
        settings_section(ui, "Default app", "Open your text and Markdown files in NoteVibe.");
        ui.small("Use NoteVibe for .txt and .md files. Confirm each extension in Windows Settings.");
        if ui.button("Choose defaults in Windows").clicked() {
            match crate::file_associations::open_default_apps() {
                Ok(()) => self.status = Some(StatusMsg::info("Choose NoteVibe for .txt and .md in Windows Settings.")),
                Err(error) => {
                    startup::log(&error);
                    self.status = Some(StatusMsg::error(error));
                }
            }
        }
        if let Some(message) = &self.status
            && Instant::now() < message.until
        {
            ui.label(egui::RichText::new(&message.text).color(if message.error {
                colors.accent
            } else {
                colors.muted
            }));
        }
        settings_section(ui, "About", "Version information and updates.");
        ui.hyperlink_to(format!("About NoteVibe {}", env!("NOTEVIBE_BUILD_VERSION")), env!("CARGO_PKG_REPOSITORY"));
        if ui.button("Check for updates").clicked() {
            self.updates_open = true;
            self.begin_update(ui.ctx(), None);
        }
        ui.hyperlink_to("GitHub releases", updates::RELEASES_URL);
    }

    fn show_companion(&mut self, ctx: &egui::Context) {
        if !self.ink_sprite.visible(ctx) || self.edge.is_some() {
            return;
        }
        let mut clicked = false;
        egui::Area::new(Id::unique("nv-companion"))
            .order(Order::Foreground)
            .fixed_pos(self.hub_anchor.min)
            .movable(false)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_min_size(self.hub_anchor.size());
                if let Some(response) = self.ink_sprite.show(ui, self.hub_anchor) {
                    clicked = response.clicked();
                    if let Some(idea) = &self.writing_idea {
                        self.ink_sprite.paint_idea(ui, self.hub_anchor, idea.badge);
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Writing idea"));
                        response.on_hover_text("A writing idea is ready. Click to read it.");
                    } else {
                        response.on_hover_text(format!("AI commands (Ctrl+K)\n{}", self.ai_tooltip()));
                    }
                }
            });
        if clicked {
            if self.writing_idea.is_some() {
                self.idea_open = !self.idea_open;
                self.hub_open = false;
            } else {
                self.toggle_hub();
            }
        }
    }

    fn show_writing_idea(&mut self, ctx: &egui::Context) {
        if !self.idea_open { return; }
        let Some(writing) = &self.writing_idea else { return; };
        let mut open = true;
        let (mut dismiss, mut translate) = (false, false);
        egui::Window::new("Writing idea")
            .id(Id::unique("nv-writing-idea"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new(&writing.idea.title).strong());
                ui.label(&writing.idea.detail);
                ui.small(&writing.idea.reason);
                ui.horizontal(|ui| {
                    if writing.idea.kind == proactive::Kind::Translate {
                        translate = ui.button("Review translation").clicked();
                    }
                    if ui.button("Copy idea").clicked() {
                        ctx.copy_text(format!("{}\n{}", writing.idea.title, writing.idea.detail));
                    }
                    dismiss = ui.button("Dismiss").clicked();
                });
                ui.small("A suggestion, not a verified fact. Your note has not been changed.");
            });
        if translate {
            let Some(language) = writing.idea.target_language.clone() else { return; };
            let selection = hub_target(&self.tabs[self.active], None);
            self.start_ai(ctx, selection, Action::Translate(language));
        } else if dismiss || !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.writing_idea = None;
            self.idea_open = false;
        }
    }

    fn grouping_tick(&mut self, ctx: &egui::Context) {
        if !self.ai_grouping_suggestions {
            self.grouping.reset();
            return;
        }
        if !self.grouping.has_context() {
            return;
        }
        let current: Vec<_> = self.tabs.iter().map(|tab| crate::grouping::Note {
            id: tab.meta.id, title: tab.title(),
        }).chain(self.hidden.iter().map(|meta| crate::grouping::Note {
            id: meta.id, title: Tab::from_previous(meta.clone()).title(),
        })).collect();
        if let Err(message) = self.grouping.tick(ctx, self.ai_grouping_suggestions,
            self.op.is_some() || self.settings_open || self.updates_open || self.notes_open, &current)
        {
            startup::log(&message);
            self.status = Some(StatusMsg::error(message));
        }
    }

    fn show_grouping(&mut self, ctx: &egui::Context) {
        if self.grouping.suggestion.is_none() || self.notes_open || self.updates_open || self.edge.is_some() {
            return;
        }
        egui::Area::new(Id::unique("nv-grouping-badge"))
            .order(Order::Foreground)
            .fixed_pos(pos2((self.hub_anchor.left() - 100.0).max(8.0), self.hub_anchor.top()))
            .movable(false).fade_in(false)
            .show(ctx, |ui| {
                if ui.button("\u{1f4a1} Idea").on_hover_text("Show a grouping idea").clicked() {
                    self.grouping.open = !self.grouping.open;
                }
            });
        if !self.grouping.open {
            return;
        }
        let mut open = true;
        let mut dismiss = false;
        egui::Window::new("Grouping idea").id(Id::unique("nv-grouping-idea"))
            .open(&mut open).collapsible(false).resizable(false).default_width(320.0)
            .show(ctx, |ui| {
                if let Some((idea, notes)) = &self.grouping.suggestion {
                    ui.heading(&idea.group);
                    ui.label(&idea.reason);
                    ui.separator();
                    for note in notes.iter().filter(|note| idea.note_ids.contains(&note.id)) {
                        ui.label(format!("\u{2022} {}", note.title));
                    }
                    ui.small("Advice only. No notes have been moved or changed.");
                    ui.horizontal(|ui| {
                        if ui.button("Copy idea").clicked() {
                            let titles = notes.iter().filter(|note| idea.note_ids.contains(&note.id))
                                .map(|note| note.title.as_str()).collect::<Vec<_>>().join("\n");
                            ctx.copy_text(format!("{}\n{}\n\n{titles}", idea.group, idea.reason));
                        }
                        dismiss = ui.button("Dismiss").clicked();
                    });
                }
            });
        if !open || dismiss || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.grouping.dismiss();
        }
    }

    fn toggle_hub(&mut self) {
        self.hub_open = !self.hub_open;
        self.hub_focus = self.hub_open;
        self.file_open = false;
        self.notes_open = false;
        self.more_open = false;
        self.input = None;
        self.focus_editor = !self.hub_open;
    }

    fn show_file_menu(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.file_open {
            return;
        }
        let mut chosen = None;
        let mut close = false;
        let mut submenu_rect = Rect::NOTHING;
        let area = egui::Area::new(Id::unique("nv-file-commands"))
            .order(Order::Foreground)
            .kind(egui::UiKind::Menu)
            .pivot(Align2::LEFT_TOP)
            .fixed_pos(self.file_anchor.left_bottom() + vec2(0.0, 8.0))
            .fade_in(false)
            .show(ctx, |ui| {
                popover_frame(ctx).inner_margin(6).show(ui, |ui| {
                    ui.set_width(232.0);
                    egui::containers::menu::menu_style(ui.style_mut());
                    ui.spacing_mut().button_padding = vec2(8.0, 4.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (label, shortcut, action) in [
                        ("New", "Ctrl+N", TabAction::New),
                        ("Open...", "Ctrl+O", TabAction::Open),
                        ("Save", "Ctrl+S", TabAction::Save),
                        ("Save as...", "Ctrl+Shift+S", TabAction::SaveAs),
                        ("Close note", "Ctrl+W", TabAction::Close(self.active)),
                    ] {
                        let button = egui::Button::new(label)
                            .shortcut_text(shortcut)
                            .min_size(vec2(ui.available_width(), 28.0));
                        if ui.add(button).clicked() {
                            chosen = Some(action);
                        }
                    }
                    ui.separator();
                    for label in ["Edit", "Help"] {
                        let button = egui::Button::new(label)
                            .right_text(egui::containers::menu::SubMenuButton::arrow_atom(None))
                            .min_size(vec2(ui.available_width(), 28.0));
                        let (_, submenu) = egui::containers::menu::SubMenuButton::from_button(button).ui(ui, |ui| {
                            if label == "Edit" {
                                self.edit_menu(ui);
                            } else {
                                ui.set_width(200.0);
                                if ui.add(egui::Button::new("Check for updates")
                                    .min_size(vec2(ui.available_width(), 28.0))).clicked()
                                {
                                    chosen = Some(TabAction::CheckUpdates);
                                    ui.close();
                                }
                                if ui.add(egui::Button::new("GitHub releases")
                                    .min_size(vec2(ui.available_width(), 28.0))).clicked()
                                {
                                    ctx.open_url(egui::OpenUrl::new_tab(updates::RELEASES_URL));
                                    close = true;
                                    ui.close();
                                }
                            }
                        });
                        if let Some(submenu) = submenu {
                            submenu_rect = submenu_rect.union(submenu.response.rect);
                        }
                    }
                    ui.separator();
                    if ui.add(egui::Button::new("Settings").min_size(vec2(ui.available_width(), 28.0))).clicked() {
                        chosen = Some(TabAction::Settings);
                    }
                });
            });
        if let Some(action) = chosen {
            self.file_open = false;
            self.focus_editor = true;
            self.apply(action, ctx, frame);
        } else if close || self.edit_command.is_some()
            || clicked_outside(ctx, area.response.rect.union(submenu_rect), self.file_anchor)
        {
            self.file_open = false;
            self.focus_editor = true;
        }
    }

    fn show_hub(&mut self, ctx: &egui::Context) {
        if !self.hub_open {
            return;
        }
        let colors = theme::palette(ctx);
        let tab = &self.tabs[self.active];
        let target = hub_target(tab, self.selection.as_ref());
        let has_selection = self.selection.as_ref().is_some_and(|s| s.tab_id == tab.meta.id);
        let context = if has_selection {
            "Using selection"
        } else if tab.text.is_empty() {
            "Write something new"
        } else {
            "Using whole note"
        };
        let can_ask = self.op.is_none();
        let can_transform = can_ask && !textio::char_slice(&tab.text, &target.range).trim().is_empty();
        let mut submit = false;
        let mut chosen = None;
        let area = egui::Area::new(Id::unique("nv-command-hub"))
            .order(Order::Foreground)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(self.hub_anchor.right_top() - vec2(0.0, 8.0))
            .fade_in(false)
            .show(ctx, |ui| {
                popover_frame(ctx).inner_margin(14).show(ui, |ui| {
                    ui.set_width((ctx.content_rect().width() - 56.0).clamp(240.0, 380.0));
                    ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
                    text_label(ui, "Ask Copilot", FontId::new(14.0, theme::semibold()), colors.ink);
                    let edit = ui.add_enabled(
                        can_ask,
                        egui::TextEdit::singleline(&mut self.hub_prompt)
                            .id(Id::unique("nv-hub-prompt"))
                            .desired_width(ui.available_width())
                            .hint_text("Ask AI..."),
                    );
                    if self.hub_focus && can_ask {
                        edit.request_focus();
                        self.hub_focus = false;
                    }
                    submit |= edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        text_label(ui, context, FontId::proportional(11.5), colors.muted);
                        submit |= ui.add_enabled(
                            can_ask && !self.hub_prompt.trim().is_empty(),
                            egui::Button::new("Send"),
                        ).clicked();
                    });
                    if !can_ask {
                        ui.label("Accept or reject the current suggestion first.");
                    }
                    ui.horizontal_wrapped(|ui| {
                        for item in [MenuItem::Rewrite, MenuItem::Shorter, MenuItem::Translate] {
                            if menu_button(ui, item.label(), if can_transform { colors.ink } else { colors.faint }, can_transform).clicked() {
                                chosen = Some(item);
                            }
                        }
                    });
                });
            });
        if let Some(item) = chosen {
            self.hub_open = false;
            self.choose(ctx, item, target);
        } else if submit && can_ask && !self.hub_prompt.trim().is_empty() {
            let request = self.hub_prompt.trim().to_owned();
            self.start_ai(ctx, target, Action::Ask(request));
            self.hub_prompt.clear();
        } else if clicked_outside(ctx, area.response.rect, self.hub_anchor) {
            self.hub_open = false;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Editor and AI overlay

    fn editor_locked(&self) -> bool {
        self.op.as_ref().is_some_and(|op| op.tab_id == self.tabs[self.active].meta.id)
            || self.settings_open || self.updates_open || self.notes_open || self.more_open
    }

    fn editor_cursor(&self, ctx: &egui::Context) -> CCursorRange {
        egui::TextEdit::load_state(ctx, editor_id(self.tabs[self.active].meta.id))
            .and_then(|state| state.cursor.char_range())
            .unwrap_or_else(|| CCursorRange::one(CCursor::new(0)))
    }

    fn edit_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(200.0);
        let tab = &self.tabs[self.active];
        let cursor = self.editor_cursor(ui.ctx());
        let editable = !self.editor_locked();
        let has_selection = !cursor.is_empty();
        let can_undo = tab.ai_undo.as_ref().is_some_and(|undo| undo.after == tab.text)
            || egui::TextEdit::load_state(ui.ctx(), editor_id(tab.meta.id))
                .is_some_and(|state| state.undoer().has_undo(&(cursor, tab.text.clone())));
        for (label, shortcut, command, enabled) in [
            ("Undo", "Ctrl+Z", EditCommand::Undo, can_undo),
            ("Cut", "Ctrl+X", EditCommand::Cut, has_selection),
            ("Copy", "Ctrl+C", EditCommand::Copy, has_selection),
            ("Paste", "Ctrl+V", EditCommand::Paste, true),
            ("Delete", "Del", EditCommand::Delete, has_selection || cursor.primary.index.0 < tab.text.chars().count()),
            ("Find", "Ctrl+F", EditCommand::Find, true),
            ("Find next", "F3", EditCommand::FindNext, !self.find.query.is_empty()),
            ("Find previous", "Shift+F3", EditCommand::FindPrevious, !self.find.query.is_empty()),
            ("Select all", "Ctrl+A", EditCommand::SelectAll, !tab.text.is_empty()),
        ] {
            if matches!(command, EditCommand::Find | EditCommand::SelectAll) {
                ui.separator();
            }
            if ui.add_enabled(editable && enabled, egui::Button::new(label)
                .shortcut_text(shortcut).min_size(vec2(ui.available_width(), 26.0))).clicked()
            {
                self.edit_command = Some(command);
                ui.close();
                ui.ctx().request_repaint();
            }
        }
        ui.separator();
        for (label, shortcut, delta, enabled) in [
            ("Increase text size", "Ctrl++", 1.0, self.text_size < MAX_TEXT_SIZE),
            ("Decrease text size", "Ctrl+-", -1.0, self.text_size > MIN_TEXT_SIZE),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(label)
                .shortcut_text(shortcut).min_size(vec2(ui.available_width(), 26.0))).clicked()
            {
                self.change_text_size(delta);
                self.file_open = false;
                self.focus_editor = true;
                ui.close();
                ui.ctx().request_repaint();
            }
        }
    }

    fn refresh_find(&mut self, ctx: &egui::Context) {
        let tab = &self.tabs[self.active];
        let cache = (tab.meta.id, tab.rev, self.find.query.clone(), self.find.case_sensitive);
        if self.find.cache.as_ref() == Some(&cache) {
            return;
        }
        let caret = self.editor_cursor(ctx).as_sorted_char_range().start.0;
        self.find.matches = find_matches(&tab.text, &self.find.query, self.find.case_sensitive);
        self.find.current = self.find.matches.iter().position(|range| range.start >= caret)
            .or_else(|| (!self.find.matches.is_empty()).then_some(0));
        self.find.cache = Some(cache);
    }

    fn select_find_match(&mut self, ctx: &egui::Context) {
        if let Some(range) = self.find.current.and_then(|index| self.find.matches.get(index)) {
            let id = editor_id(self.tabs[self.active].meta.id);
            let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(cursor_range(range)));
            state.store(ctx, id);
            self.find.reveal = true;
            self.selection = None;
            ctx.request_repaint();
        }
    }

    fn navigate_find(&mut self, ctx: &egui::Context, previous: bool) {
        self.refresh_find(ctx);
        let cursor = self.editor_cursor(ctx).as_sorted_char_range();
        let selected = cursor.start.0..cursor.end.0;
        let count = self.find.matches.len();
        self.find.current = if count == 0 {
            None
        } else if let Some(index) = self.find.matches.iter().position(|range| *range == selected) {
            Some(if previous { (index + count - 1) % count } else { (index + 1) % count })
        } else if previous {
            Some(self.find.matches.iter().rposition(|range| range.start < selected.start).unwrap_or(count - 1))
        } else {
            Some(self.find.matches.iter().position(|range| range.start >= selected.end).unwrap_or(0))
        };
        self.select_find_match(ctx);
    }

    fn apply_edit_command(&mut self, ctx: &egui::Context) {
        let Some(command) = self.edit_command.take() else { return };
        if self.editor_locked() {
            return;
        }
        self.file_open = false;
        self.hub_open = false;
        self.input = None;
        let id = editor_id(self.tabs[self.active].meta.id);
        egui::Popup::close_id(ctx, id.with("popup"));
        match command {
            EditCommand::Find => {
                let cursor = self.editor_cursor(ctx).as_sorted_char_range();
                if cursor.start != cursor.end {
                    self.find.query = textio::char_slice(&self.tabs[self.active].text,
                        &(cursor.start.0..cursor.end.0)).to_owned();
                }
                self.find.open = true;
                self.find.focus = true;
                self.focus_editor = false;
                self.refresh_find(ctx);
                self.select_find_match(ctx);
                return;
            }
            EditCommand::FindNext | EditCommand::FindPrevious => {
                self.find.open = true;
                if self.find.query.is_empty() {
                    self.find.focus = true;
                    self.focus_editor = false;
                    return;
                }
                self.navigate_find(ctx, matches!(command, EditCommand::FindPrevious));
            }
            EditCommand::SelectAll => {
                let range = 0..self.tabs[self.active].text.chars().count();
                let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                state.cursor.set_char_range(Some(cursor_range(&range)));
                state.store(ctx, id);
            }
            EditCommand::Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
            EditCommand::Cut | EditCommand::Copy => ctx.input_mut(|i| {
                i.events.push(if matches!(command, EditCommand::Cut) { egui::Event::Cut } else { egui::Event::Copy });
            }),
            EditCommand::Undo | EditCommand::Delete => ctx.input_mut(|i| {
                i.events.push(egui::Event::Key {
                    key: if matches!(command, EditCommand::Undo) { Key::Z } else { Key::Delete },
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: if matches!(command, EditCommand::Undo) { Modifiers::COMMAND } else { Modifiers::NONE },
                });
            }),
        }
        self.find.focus = false;
        self.focus_editor = true;
        ctx.memory_mut(|m| m.request_focus(id));
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        if !self.find.open {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut direction = None;
        let mut close = false;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Find");
            let find_id = Id::unique("nv-find-query");
            if self.find.focus {
                let mut state = egui::TextEdit::load_state(&ctx, find_id).unwrap_or_default();
                state.cursor.set_char_range(Some(cursor_range(&(0..self.find.query.chars().count()))));
                state.store(&ctx, find_id);
            }
            let edit = ui.add(egui::TextEdit::singleline(&mut self.find.query)
                .id(find_id).hint_text("Search this note")
                .desired_width((ui.available_width() - 230.0).clamp(100.0, 260.0)));
            changed |= edit.changed();
            if self.find.focus {
                edit.request_focus();
                self.find.focus = false;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                direction = Some(ui.input(|i| i.modifiers.shift));
                edit.request_focus();
            }
            changed |= ui.checkbox(&mut self.find.case_sensitive, "Match case").changed();
            let enabled = !self.find.matches.is_empty();
            if ui.add_enabled(enabled, egui::Button::new("Previous")).clicked() {
                direction = Some(true);
            }
            if ui.add_enabled(enabled, egui::Button::new("Next")).clicked() {
                direction = Some(false);
            }
            let count = self.find.matches.len();
            if !self.find.query.is_empty() {
                if count == 0 {
                    ui.label("No matches");
                } else {
                    ui.label(format!("{} of {count}", self.find.current.map_or(0, |index| index + 1)));
                }
            }
            close = ui.button("Close").clicked();
        });
        ui.separator();
        if changed {
            self.refresh_find(&ctx);
            self.select_find_match(&ctx);
        } else if let Some(previous) = direction {
            self.navigate_find(&ctx, previous);
        }
        if close {
            self.find.open = false;
            self.focus_editor = true;
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        let code_size = markdown::code_size(self.design_style);
        let text_scale = self.text_size / markdown::BODY_SIZE;
        self.ensure_loaded(self.active);
        self.apply_edit_command(&ctx);
        self.ai_undo_shortcut(&ctx);
        if self.find.open {
            self.refresh_find(&ctx);
        }

        let tab_id = self.tabs[self.active].meta.id;
        let id = editor_id(tab_id);
        let context_open = egui::Popup::is_id_open(&ctx, id.with("popup"));
        let locked = self.editor_locked() || context_open || self.file_open;
        let context_selection = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
            .then(|| self.editor_cursor(&ctx))
            .filter(|range| !range.is_empty());
        let editing = ctx.memory(|m| m.has_focus(id)) && ctx.input(|input| {
            input.events.iter().any(|event| match event {
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut
                | egui::Event::Ime(_) => true,
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    matches!(key, Key::Backspace | Key::Delete | Key::Enter | Key::Tab)
                        || (modifiers.command && matches!(key, Key::Z | Key::Y))
                }
                _ => false,
            })
        });
        if !locked && editing {
            self.tabs[self.active].folds.clear();
        }
        if !locked
            && !self.hub_open
            && !self.file_open
            && !self.notes_open
            && !self.more_open
            && !self.settings_open
            && !self.find.focus
            && (self.focus_editor
                || (self.input.is_none() && ctx.memory(|m| m.focused().is_none())))
        {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        self.focus_editor = false;

        let mut view: Option<EditorView> = None;
        let mut changed = false;
        let mut focused = false;
        let mut cursor: Option<CCursorRange> = None;
        egui::CentralPanel::no_frame()
            .frame(Frame::NONE.fill(colors.background))
            .show(ui, |ui| {
                ui.add_enabled_ui(!locked, |ui| self.find_bar(ui));
                let highlight = self.highlight_for(tab_id);
                if highlight.is_some() {
                    self.tabs[self.active].folds.clear();
                }
                let reveal = if self.find.reveal {
                    self.find.current.and_then(|index| self.find.matches.get(index)).cloned()
                } else {
                    None
                };
                self.find.reveal = false;
                let panel = ui.max_rect();
                let clearance = if self.review_in_pane() { 0.0 } else { COMPANION_CLEARANCE };
                let available = (panel.width() - clearance).max(160.0);
                let margin = (available * 0.06).clamp(24.0, 96.0);
                let max_column = if self.workflow == Workflow::WritingSheet { 680.0 } else { 980.0 };
                let column = (available - margin * 2.0).clamp(160.0, max_column);
                let margin = if self.workflow == Workflow::WritingSheet {
                    ((available - column) / 2.0).max(24.0)
                } else {
                    margin
                };
                let min_height = (panel.height() - 64.0).max(80.0);
                let cursor_before = self.editor_cursor(&ctx);
                let tab = &mut self.tabs[self.active];
                let is_markdown = tab.meta.mode == Mode::Markdown;
                let gutter = if self.show_line_numbers {
                    let lines = tab.text.bytes().filter(|&b| b == b'\n').count() + 1;
                    ui.painter().layout_no_wrap(
                        lines.to_string(), FontId::monospace(12.0), colors.muted,
                    ).size().x + if is_markdown { 40.0 } else { 20.0 }
                } else {
                    0.0
                };
                let column = (column - gutter).max(80.0);
                let headings = if is_markdown { markdown::headings(&tab.text) } else { Vec::new() };
                let hidden = tab.folds.hidden_ranges(&headings);
                let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
                    let mut job = markdown::layout_job(buffer.as_str(), is_markdown, wrap_width, highlight.as_ref(), colors, code_size);
                    markdown::scale_text(&mut job, text_scale);
                    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                    markdown::fold_galley(galley, &hidden)
                };
                let scroll = egui::ScrollArea::vertical()
                    .id_salt(("nv-scroll", tab_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(22.0);
                        let row = ui.horizontal(|ui| {
                            ui.add_space(margin + gutter);
                            let mut output = egui::TextEdit::multiline(&mut tab.text)
                                .id(id)
                                .frame(Frame::NONE)
                                .desired_width(column)
                                .min_size(vec2(column, min_height))
                                .lock_focus(true)
                                .interactive(!locked)
                                .layouter(&mut layouter)
                                .show(ui);
                            if !output.response.changed() {
                                for heading in &headings {
                                    if heading.body.is_empty()
                                        || hidden.iter().any(|range| range.contains(&heading.start))
                                    {
                                        continue;
                                    }
                                    let caret = output.galley.pos_from_cursor(CCursor::new(heading.start));
                                    let center = output.galley_pos + vec2(-14.0, caret.center().y);
                                    let rect = Rect::from_center_size(center, vec2(20.0, caret.height()));
                                    if !ui.clip_rect().intersects(rect) {
                                        continue;
                                    }
                                    let collapsed = tab.folds.is_collapsed(heading);
                                    let response = ui.interact(
                                        rect, id.with(("fold", heading.start)),
                                        if locked { Sense::hover() } else { Sense::click() },
                                    );
                                    let color = if response.hovered() { colors.accent } else { colors.faint };
                                    let points = if collapsed {
                                        vec![center + vec2(-3.0, -5.0), center + vec2(3.0, 0.0), center + vec2(-3.0, 5.0)]
                                    } else {
                                        vec![center + vec2(-5.0, -3.0), center + vec2(0.0, 3.0), center + vec2(5.0, -3.0)]
                                    };
                                    ui.painter().add(egui::Shape::line(points, Stroke::new(1.5, color)));
                                    let label = if collapsed { "Expand section" } else { "Collapse section" };
                                    response.widget_info(|| egui::WidgetInfo::labeled(
                                        egui::Role::Button, !locked, label,
                                    ));
                                    let response = response.on_hover_text(label);
                                    if !locked && response.clicked() {
                                        tab.folds.toggle(heading);
                                        let caret = CCursorRange::one(CCursor::new(heading.body.start.saturating_sub(1)));
                                        output.state.cursor.set_char_range(Some(caret));
                                        output.state.clone().store(&ctx, id);
                                        output.cursor_range = Some(caret);
                                        ctx.memory_mut(|m| m.request_focus(id));
                                        ctx.request_repaint();
                                    }
                                }
                            }
                            output
                        });
                        if let Some(range) = &reveal {
                            let rect = row.inner.galley.pos_from_cursor(CCursor::new(range.start))
                                .translate(row.inner.galley_pos.to_vec2());
                            ui.scroll_to_rect_animation(rect, Some(egui::Align::Center),
                                egui::style::ScrollAnimation::none());
                        }
                        ui.add_space(40.0);
                        row.inner
                    });
                let mut output = scroll.inner;
                let retained_cursor = if context_open || self.file_open
                    || (self.find.open && !output.response.has_focus())
                {
                    Some(cursor_before)
                } else {
                    context_selection.filter(|_| ctx.input(|i| {
                        i.pointer.interact_pos().is_some_and(|pos| output.response.rect.contains(pos))
                    }))
                };
                // TextEdit collapses selections when another widget owns keyboard input.
                if let Some(range) = retained_cursor {
                    output.state.cursor.set_char_range(Some(range));
                    output.state.clone().store(&ctx, id);
                    output.cursor_range = Some(range);
                }
                if self.show_line_numbers {
                    draw_line_numbers(
                        &ui.painter().with_clip_rect(scroll.inner_rect.intersect(ui.clip_rect())),
                        &output.galley, output.galley_pos, colors.muted,
                        if is_markdown { 32.0 } else { 12.0 },
                    );
                }
                changed = output.response.changed();
                cursor = output.cursor_range;
                if !changed && let Some(cursor) = cursor {
                    let revealed = tab.folds.reveal(&headings, cursor.primary.index.0)
                        | tab.folds.reveal(&headings, cursor.secondary.index.0);
                    if revealed {
                        ctx.request_repaint();
                    }
                }
                output.response.context_menu(|ui| self.edit_menu(ui));
                focused = output.response.has_focus();
                let origin = output.galley_pos - vec2(output.galley.rect.left(), 0.0);
                view = Some(EditorView {
                    galley: output.galley,
                    origin,
                    viewport: scroll.inner_rect,
                });
            });
        let Some(view) = view else {
            return;
        };
        if changed {
            self.ink_sprite.edited();
            ctx.request_repaint();
            self.on_edited(cursor);
        }
        if focused {
            self.input = None;
            self.update_selection(tab_id, cursor);
        }
        self.draw_ai_overlay(&ctx, &view, tab_id);
    }

    fn on_edited(&mut self, cursor: Option<CCursorRange>) {
        let tab = &mut self.tabs[self.active];
        tab.folds.clear();
        tab.rev += 1;
        if tab.meta.mode == Mode::Plain
            && !tab.meta.md_dismissed
            && let Some(cursor) = cursor
        {
            let byte = textio::byte_index(&tab.text, cursor.primary.index.0);
            let (line_index, line) = markdown::line_at(&tab.text, byte);
            if tab.detector.observe(line_index, line) {
                tab.meta.mode = Mode::Markdown;
                tab.meta.md_auto = true;
            }
        }
        self.cancel_proactive();
        self.proactive_schedule.edited(self.active_target(), Instant::now());
        self.schedule_persist();
    }

    fn update_selection(&mut self, tab_id: u64, cursor: Option<CCursorRange>) {
        let text = &self.tabs[self.active].text;
        self.selection = cursor
            .filter(|c| !c.is_empty())
            .map(|c| {
                let range = c.as_sorted_char_range();
                Selection {
                    tab_id,
                    range: range.start.0..range.end.0,
                }
            })
            .filter(|s| !textio::char_slice(text, &s.range).trim().is_empty());
    }

    fn highlight_for(&self, tab_id: u64) -> Option<Range<usize>> {
        if let Some(op) = &self.op
            && op.tab_id == tab_id
        {
            return Some(op.range.clone());
        }
        if self.hub_open {
            return self.selection.as_ref()
                .filter(|s| s.tab_id == tab_id)
                .map(|s| s.range.clone());
        }
        if self.find.open {
            return self.find.current.and_then(|index| self.find.matches.get(index)).cloned();
        }
        self.input
            .as_ref()
            .filter(|input| input.selection.tab_id == tab_id)
            .map(|input| input.selection.range.clone())
    }

    fn handle_ai_keys(&mut self, ctx: &egui::Context) {
        if self.idea_open && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.idea_open = false;
            self.writing_idea = None;
            return;
        }
        if self.op.is_some() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.reject_ai(ctx);
            } else if self.op.as_ref().is_some_and(|op| op.done)
                && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter))
            {
                self.accept_ai(ctx);
            }
        } else if self.input.is_none()
            && let Some(selection) = self.selection.clone()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            // Esc dismisses the AI menu by collapsing the selection.
            let end = selection.range.end;
            self.restore_selection(ctx, &Selection {
                tab_id: selection.tab_id,
                range: end..end,
            });
        }
    }

    fn draw_ai_overlay(&mut self, ctx: &egui::Context, view: &EditorView, tab_id: u64) {
        if self.hub_open || self.file_open || self.settings_open || self.find.open
            || egui::Popup::is_id_open(ctx, editor_id(tab_id).with("popup"))
        {
            return;
        }
        let running = self
            .op
            .as_ref()
            .filter(|op| op.tab_id == tab_id)
            .map(|op| (view.range_rect(&op.range), op.done, op.text.is_empty(), op.action.label()));
        if let Some((anchor, done, empty, label)) = running {
            if !done && view.viewport.intersects(anchor) {
                draw_progress(ctx, view, anchor);
            }
            if self.workflow == Workflow::RevisionBench {
                return;
            }
            if empty && !done {
                self.show_menu(ctx, view, anchor, None, Some(label));
            } else {
                self.show_review(ctx, view, anchor);
            }
            return;
        }
        if let Some(input) = &self.input
            && input.selection.tab_id == tab_id
        {
            let anchor = view.range_rect(&input.selection.range);
            self.show_input(ctx, view, anchor);
            return;
        }
        if self.op.is_none()
            && let Some(selection) = self.selection.clone()
            && selection.tab_id == tab_id
            && !ctx.input(|i| i.pointer.any_down())
        {
            let anchor = view.range_rect(&selection.range);
            if view.viewport.intersects(anchor) {
                self.show_menu(ctx, view, anchor, Some(selection), None);
            }
        }
    }

    fn show_menu(
        &mut self,
        ctx: &egui::Context,
        view: &EditorView,
        anchor: Rect,
        selection: Option<Selection>,
        running: Option<&'static str>,
    ) {
        let colors = theme::palette(ctx);
        let pos = popover_pos(view, anchor, vec2(380.0, 36.0));
        let mut chosen: Option<MenuItem> = None;
        egui::Area::new(Id::unique("nv-ai-menu"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .fade_in(false)
            .constrain_to(view.viewport)
            .show(ctx, |ui| {
                popover_frame(ctx).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for item in MENU {
                            let color = match running {
                                Some(label) if label == item.label() => colors.accent,
                                Some(_) => colors.faint,
                                None => colors.ink,
                            };
                            if menu_button(ui, item.label(), color, running.is_none()).clicked() {
                                chosen = Some(item);
                            }
                        }
                    });
                });
            });
        if let (Some(item), Some(selection)) = (chosen, selection) {
            self.choose(ctx, item, selection);
        }
    }

    fn choose(&mut self, ctx: &egui::Context, item: MenuItem, selection: Selection) {
        match item {
            MenuItem::Rewrite => self.start_ai(ctx, selection, Action::Rewrite),
            MenuItem::Formal => self.start_ai(ctx, selection, Action::Formal),
            MenuItem::Shorter => self.start_ai(ctx, selection, Action::Shorter),
            MenuItem::Translate => {
                self.input = Some(PromptInput {
                    kind: InputKind::Translate,
                    text: self.translate_to.clone(),
                    selection,
                    focus: true,
                });
            }
            MenuItem::Ask => {
                self.input = Some(PromptInput {
                    kind: InputKind::Ask,
                    text: String::new(),
                    selection,
                    focus: true,
                });
            }
        }
    }

    fn show_input(&mut self, ctx: &egui::Context, view: &EditorView, anchor: Rect) {
        let colors = theme::palette(ctx);
        let Some(mut input) = self.input.take() else {
            return;
        };
        let pos = popover_pos(view, anchor, vec2(440.0, 40.0));
        let mut submit = false;
        egui::Area::new(Id::unique("nv-ai-input"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .fade_in(false)
            .constrain_to(view.viewport)
            .show(ctx, |ui| {
                popover_frame(ctx)
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (label, hint, width) = match input.kind {
                                InputKind::Translate => ("Translate to", "Language", 150.0),
                                InputKind::Ask => ("Ask", "What should Copilot do with the selection?", 300.0),
                            };
                            text_label(ui, label, FontId::proportional(13.5), colors.muted);
                            ui.add_space(10.0);
                            let edit = egui::TextEdit::singleline(&mut input.text)
                                .id(Id::unique("nv-ai-input-text"))
                                .frame(Frame::NONE)
                                .font(FontId::proportional(13.5))
                                .desired_width(width)
                                .hint_text(hint)
                                .show(ui);
                            if input.focus {
                                edit.response.request_focus();
                                input.focus = false;
                            }
                            if edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                submit = true;
                            }
                            ui.add_space(6.0);
                            if menu_button(ui, "\u{21b5}", colors.accent, true).clicked() {
                                submit = true;
                            }
                        });
                    });
            });
        let cancel = ctx.input(|i| i.key_pressed(Key::Escape));
        let text = input.text.trim().to_owned();
        if submit && !text.is_empty() {
            let action = match input.kind {
                InputKind::Translate => Action::Translate(text),
                InputKind::Ask => Action::Ask(text),
            };
            self.start_ai(ctx, input.selection, action);
        } else if cancel {
            self.restore_selection(ctx, &input.selection);
        } else {
            self.input = Some(input);
        }
    }

    fn review_in_pane(&self) -> bool {
        self.workflow == Workflow::RevisionBench
            && self.op.as_ref().is_some_and(|op| op.tab_id == self.tabs[self.active].meta.id)
    }

    fn review_panel(&mut self, ui: &mut Ui) {
        if !self.review_in_pane() {
            return;
        }
        let ctx = ui.ctx().clone();
        let colors = theme::palette(&ctx);
        let Some(op) = &self.op else {
            return;
        };
        let (mut accept, mut copy, mut reject) = (false, false, false);
        let max_width = (ui.available_width() - 220.0).max(220.0);
        egui::Panel::right("nv-review-bench")
            .default_size((ui.available_width() * 0.35).clamp(220.0, max_width))
            .min_size(220.0)
            .max_size(max_width)
            .resizable(true)
            .frame(Frame::NONE.fill(colors.review).inner_margin(Margin::symmetric(16, 14)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
                ui.label(egui::RichText::new("AI suggestion").size(16.0).color(colors.ink));
                ui.label(egui::RichText::new(op.action.label()).size(12.0).color(colors.muted));
                let height = (ui.available_height() - 124.0).max(1.0);
                egui::ScrollArea::vertical()
                    .id_salt(("nv-bench-text", op.id))
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if op.text.is_empty() && !op.done {
                            ui.label(egui::RichText::new("Copilot is writing\u{2026}").color(colors.muted));
                        } else {
                            ui.add(egui::Label::new(
                                egui::RichText::new(op.text.as_str())
                                    .font(FontId::new(self.text_size, theme::document()))
                                    .color(colors.ink),
                            ).wrap());
                        }
                    });
                let foreground = theme::accent_text(ui.ctx());
                ui.columns(3, |columns| {
                    let button = egui::Button::new(egui::RichText::new("Accept").color(foreground))
                        .fill(colors.accent);
                    accept = columns[0].add_enabled_ui(op.done, |ui| {
                        ui.add_sized(vec2(ui.available_width(), 30.0), button).clicked()
                    }).inner;
                    copy = columns[1].add_enabled_ui(op.done, |ui| {
                        ui.add_sized(vec2(ui.available_width(), 30.0), egui::Button::new("Copy")).clicked()
                    }).inner;
                    let reject_width = columns[2].available_width();
                    reject = columns[2].add_sized(
                        vec2(reject_width, 30.0),
                        egui::Button::new(if op.done { "Reject" } else { "Stop" }),
                    ).clicked();
                });
                ui.label(egui::RichText::new("Ctrl+Enter \u{00b7} Esc").size(11.5).color(colors.muted));
                ui.add_space(64.0);
            });
        if accept {
            self.accept_ai(&ctx);
        } else if copy {
            ctx.copy_text(op.text.clone());
            self.status = Some(StatusMsg::info("Copied Copilot's text"));
        } else if reject {
            self.reject_ai(&ctx);
        }
    }

    fn show_review(&mut self, ctx: &egui::Context, view: &EditorView, anchor: Rect) {
        let colors = theme::palette(ctx);
        let Some(op) = &self.op else {
            return;
        };
        let done = op.done;
        let text = op.text.clone();
        let title = if done {
            format!("{} \u{00b7} Copilot", op.action.label())
        } else {
            format!("{} \u{00b7} Copilot is writing\u{2026}", op.action.label())
        };
        let width = (view.viewport.width() * 0.7).clamp(300.0, 620.0);
        let pos = popover_pos(view, anchor, vec2(width + 28.0, 150.0));
        let (mut accept, mut copy, mut reject) = (false, false, false);
        egui::Area::new(Id::unique("nv-ai-review"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .fade_in(false)
            .constrain_to(view.viewport)
            .show(ctx, |ui| {
                popover_frame(ctx)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.vertical(|ui| {
                            text_label(ui, &title, FontId::proportional(11.5), colors.muted);
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical()
                                .id_salt("nv-ai-review-scroll")
                                .max_height(260.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    let galley = ui.painter().layout(text.clone(), FontId::new(self.text_size, theme::document()), colors.ink, width - 10.0);
                                    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                                    ui.painter().galley(rect.min, galley, colors.ink);
                                });
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if menu_button(ui, "Accept", if done { colors.accent } else { colors.faint }, done).clicked() {
                                    accept = true;
                                }
                                if menu_button(ui, "Copy", if done { colors.ink } else { colors.faint }, done).clicked() {
                                    copy = true;
                                }
                                if menu_button(ui, if done { "Reject" } else { "Stop" }, colors.ink, true).clicked() {
                                    reject = true;
                                }
                                ui.add_space(10.0);
                                text_label(ui, "Ctrl+Enter \u{00b7} Esc", FontId::proportional(11.5), colors.faint);
                            });
                        });
                    });
            });
        if accept {
            self.accept_ai(ctx);
        } else if copy {
            ctx.copy_text(text);
            self.status = Some(StatusMsg::info("Copied Copilot's text"));
        } else if reject {
            self.reject_ai(ctx);
        }
    }

    fn start_ai(&mut self, ctx: &egui::Context, selection: Selection, action: Action) {
        if self.op.is_some() {
            self.status = Some(StatusMsg::info("Accept or reject the current AI suggestion first"));
            return;
        }
        self.cancel_proactive();
        self.proactive_schedule.clear();
        self.hub_open = false;
        self.selection = None;
        self.input = None;
        let Some(tab) = self.tabs.iter().find(|t| t.meta.id == selection.tab_id) else {
            return;
        };
        let original = textio::char_slice(&tab.text, &selection.range).to_owned();
        if original.trim().is_empty() && !matches!(action, Action::Ask(_)) {
            return;
        }
        if !self.ensure_ai(ctx) {
            return;
        }
        if let Action::Translate(language) = &action {
            self.translate_to.clone_from(language);
        }
        self.next_request += 1;
        let id = self.next_request;
        let prompt = ai::build_prompt(&action, &original);
        let sent = self.ai.as_ref().is_some_and(|worker| {
            worker.send(ai::Command::Run {
                id,
                prompt,
                original: original.clone(),
                internet_search: self.ai_internet_search,
            })
        });
        if sent {
            self.op = Some(AiOp {
                id,
                tab_id: selection.tab_id,
                action,
                range: selection.range,
                original,
                text: String::new(),
                done: false,
            });
        } else {
            self.ai = None;
            self.status = Some(StatusMsg::error("AI worker stopped \u{2014} try again"));
        }
    }

    fn accept_ai(&mut self, ctx: &egui::Context) {
        let Some(op) = self.op.take_if(|op| op.done) else {
            return;
        };
        let Some(index) = self.tabs.iter().position(|t| t.meta.id == op.tab_id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        let range = if textio::char_slice(&tab.text, &op.range) == op.original {
            Some(op.range.clone())
        } else {
            textio::find_chars(&tab.text, &op.original)
        };
        let Some(range) = range else {
            ctx.copy_text(op.text);
            self.status = Some(StatusMsg::info(
                "The text changed meanwhile \u{2014} Copilot's version is on the clipboard",
            ));
            return;
        };
        let before = tab.text.clone();
        tab.folds.clear();
        let bytes = textio::byte_range(&tab.text, &range);
        tab.text.replace_range(bytes, &op.text);
        let new_range = range.start..range.start + op.text.chars().count();
        tab.rev += 1;
        tab.ai_undo = Some(AiUndo {
            before: before.clone(),
            before_range: range.clone(),
            after: tab.text.clone(),
        });
        // Make Ctrl+Z restore the original text in one step.
        let id = editor_id(tab.meta.id);
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(cursor_range(&range), before));
        undoer.add_undo(&(cursor_range(&new_range), tab.text.clone()));
        state.set_undoer(undoer);
        state.cursor.set_char_range(Some(cursor_range(&new_range)));
        state.store(ctx, id);
        self.focus_editor = true;
        self.schedule_persist();
    }

    fn reject_ai(&mut self, ctx: &egui::Context) {
        let Some(op) = self.op.take() else {
            return;
        };
        if !op.done
            && let Some(worker) = &self.ai
        {
            let _ = worker.send(ai::Command::Cancel { id: op.id });
        }
        self.restore_selection(ctx, &Selection {
            tab_id: op.tab_id,
            range: op.range,
        });
    }

    fn restore_selection(&mut self, ctx: &egui::Context, selection: &Selection) {
        let id = editor_id(selection.tab_id);
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(cursor_range(&selection.range)));
        state.store(ctx, id);
        self.selection = None;
        self.focus_editor = true;
    }

    /// One-step undo of an accepted AI edit, even after the caret has moved.
    fn ai_undo_shortcut(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(undo) = tab.ai_undo.take() else {
            return;
        };
        if undo.after != tab.text {
            return;
        }
        let id = editor_id(tab.meta.id);
        let pressed = ctx.memory(|m| m.has_focus(id))
            && ctx.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::COMMAND, Key::Z));
        if !pressed {
            tab.ai_undo = Some(undo);
            return;
        }
        tab.text = undo.before;
        tab.folds.clear();
        tab.rev += 1;
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        let mut undoer = state.undoer();
        undoer.add_undo(&(cursor_range(&undo.before_range), tab.text.clone()));
        state.set_undoer(undoer);
        state.cursor.set_char_range(Some(cursor_range(&undo.before_range)));
        state.store(ctx, id);
        self.schedule_persist();
    }

    // -----------------------------------------------------------------------------------------
    // Persistence

    fn autosave_if_due(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.autosave.enabled {
            return;
        }
        if now >= self.autosave_due {
            self.autosave_due = now + Duration::from_secs(u64::from(self.autosave.seconds));
            let mut error = None;
            let mut saved_draft = false;
            for index in 0..self.tabs.len() {
                let tab = &self.tabs[index];
                if !tab.loaded || tab.save_state() != SaveState::Unsaved {
                    continue;
                }
                if let Some(path) = tab.meta.path.clone() {
                    if !self.save_to_path(index, path) {
                        error = self.status.take();
                    }
                } else {
                    let tab = &mut self.tabs[index];
                    match tab.sync_backup() {
                        Ok(()) => {
                            tab.saved_rev = Some(tab.rev);
                            saved_draft = true;
                        }
                        Err(e) => {
                            let message = format!("Could not save unnamed draft {}: {e}", tab.title());
                            startup::log(&message);
                            error = Some(StatusMsg::error(message));
                        }
                    }
                }
            }
            if saved_draft {
                self.persist_now();
            }
            if let Some(error) = error {
                self.status = Some(error);
            }
        }
        ctx.request_repaint_after(self.autosave_due.saturating_duration_since(now));
    }

    fn schedule_persist(&mut self) {
        if self.persist_due.is_none() {
            self.persist_due = Some(Instant::now() + PERSIST_DELAY);
        }
    }

    fn persist_if_due(&mut self, ctx: &egui::Context) {
        if let Some(due) = self.persist_due {
            let now = Instant::now();
            if now >= due {
                self.persist_now();
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
    }

    fn persist_now(&mut self) {
        self.persist_due = None;
        if self.exit_after_first_frame {
            return;
        }
        for tab in &mut self.tabs {
            if let Err(e) = tab.sync_backup() {
                startup::log(&format!("backup of tab {} failed: {e}", tab.meta.id));
            }
        }
        let mut tabs: Vec<TabMeta> = Vec::new();
        for tab in &mut self.tabs {
            if tab.loaded && tab.meta.path.is_none() && !tab.meta.has_backup && tab.text.is_empty() {
                continue; // nothing to remember about an empty untitled tab
            }
            tab.meta.title = tab.title();
            tabs.push(tab.meta.clone());
        }
        tabs.extend(self.hidden.iter().cloned());
        let session = Session {
            version: 1,
            next_id: self.next_id,
            last_active: self.last_used.filter(|id| tabs.iter().any(|t| t.id == *id)),
            translate_to: Some(self.translate_to.clone()),
            window_size: self.window_size,
            maximized: self.maximized,
            appearance: self.appearance,
            workflow: self.workflow,
            design_style: self.design_style,
            autosave: self.autosave,
            ai_internet_search: self.ai_internet_search,
            ai_grouping_suggestions: self.ai_grouping_suggestions,
            ai_proactive: self.ai_proactive,
            show_line_numbers: self.show_line_numbers,
            text_size: Some(self.text_size),
            tabs,
        };
        if let Err(e) = doc::save_session(&session) {
            startup::log(&format!("saving the session failed: {e}"));
        }
    }
}

impl eframe::App for NoteVibe {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.startup_tick(&ctx);
        self.poll_ai(&ctx);
        self.poll_preload();
        self.proactive_tick(&ctx, Instant::now());
        self.poll_updates();
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx, frame);
        self.grouping_tick(&ctx);
        if !self.settings_open {
            self.handle_ai_keys(&ctx);
        }
        self.track_window(&ctx);
        self.edge = if self.native_frame { None } else { Self::resize_edge(&ctx) };
        self.title_bar(ui, frame);
        if self.settings_open {
            self.show_settings(ui);
        } else {
            self.status_bar(ui);
            self.review_panel(ui);
            self.editor(ui);
            self.show_companion(&ctx);
            self.show_grouping(&ctx);
            self.show_hub(&ctx);
            self.show_writing_idea(&ctx);
        }
        self.show_file_menu(&ctx, frame);
        self.show_notes(&ctx, frame);
        self.show_note_actions(&ctx, frame);
        self.show_updates(&ctx);
        self.apply_edge(&ctx);
        self.sync_window_title(&ctx);
        if let Some(tab) = self.tabs.get(self.active)
            && !tab.is_pristine()
        {
            self.last_used = Some(tab.meta.id);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.persist_now();
        }
        self.persist_if_due(&ctx);
        self.autosave_if_due(&ctx, Instant::now());
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // Intercept before egui turns Ctrl+wheel/keys into whole-interface zoom.
        self.handle_text_size_input(raw_input);
        // Windows clipboard text uses CRLF; the editor works with LF only.
        for event in &mut raw_input.events {
            if let egui::Event::Paste(text) = event
                && text.contains('\r')
            {
                *text = textio::normalize_newlines(text);
            }
        }
    }

    fn on_exit(&mut self) {
        self.persist_now();
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(theme::Palette::new(visuals.dark_mode, self.design_style).background).to_array()
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing helpers

fn popover_frame(ctx: &egui::Context) -> Frame {
    let colors = theme::palette(ctx);
    Frame::new()
        .fill(colors.background)
        .stroke(Stroke::new(1.0, colors.hairline))
        .corner_radius(theme::design_style(ctx).corners())
        .inner_margin(Margin::symmetric(4, 2))
}

fn companion_rect(bar: Rect) -> Rect {
    Rect::from_center_size(
        pos2(bar.right() - 52.0, bar.top() - 12.0),
        vec2(COMPANION_HIT, COMPANION_HIT),
    )
}

fn hub_target(tab: &Tab, selection: Option<&Selection>) -> Selection {
    selection.filter(|s| s.tab_id == tab.meta.id).cloned().unwrap_or_else(|| Selection {
        tab_id: tab.meta.id,
        range: 0..tab.text.chars().count(),
    })
}

fn clicked_outside(ctx: &egui::Context, popup: Rect, trigger: Rect) -> bool {
    ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|p| !popup.contains(p) && !trigger.contains(p))
    })
}

fn draw_theme_icon(painter: &egui::Painter, center: Pos2, dark: bool, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    if dark {
        // Two arcs make a crescent without depending on an icon font or a bitmap.
        let points: Vec<Pos2> = (0..=20)
            .map(|i| {
                let angle = (0.25 + 1.5 * i as f32 / 20.0) * std::f32::consts::PI;
                center + vec2(angle.cos(), angle.sin()) * 8.0
            })
            .chain((0..=20).map(|i| {
                let angle = (-0.5 - i as f32 / 20.0) * std::f32::consts::PI;
                center + vec2(5.65, 0.0) + vec2(angle.cos(), angle.sin()) * 5.65
            }))
            .collect();
        painter.add(egui::Shape::closed_line(points, stroke));
    } else {
        painter.circle_stroke(center, 4.0, stroke);
        for i in 0..8 {
            let angle = i as f32 * TAU / 8.0;
            let direction = vec2(angle.cos(), angle.sin());
            painter.line_segment([center + direction * 7.0, center + direction * 9.0], stroke);
        }
    }
}

/// Below the anchor when there is room, otherwise above it; always inside the editor.
fn popover_pos(view: &EditorView, anchor: Rect, size: Vec2) -> Pos2 {
    let viewport = view.viewport;
    let below = anchor.bottom() + 12.0;
    let y = if below + size.y > viewport.bottom() - 6.0 {
        (anchor.top() - size.y - 12.0).max(viewport.top() + 6.0)
    } else {
        below
    };
    let max_x = (viewport.right() - size.x - 8.0).max(viewport.left() + 8.0);
    pos2(anchor.left().clamp(viewport.left() + 8.0, max_x), y)
}

fn menu_button(ui: &mut Ui, label: &str, color: Color32, enabled: bool) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(13.5), color);
    let size = vec2(galley.size().x + 22.0, 30.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if enabled && response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(2.0, 3.0)), CornerRadius::same(3), theme::palette(ui.ctx()).hover);
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn text_label(ui: &mut Ui, text: &str, font: FontId, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

fn draw_line_numbers(painter: &egui::Painter, galley: &Galley, origin: Pos2, color: Color32, right_margin: f32) {
    let mut line = 1;
    let mut first_row = true;
    for row in &galley.rows {
        let rect = row.rect().translate(origin.to_vec2());
        if first_row && row.height() > 0.0 && rect.bottom() >= painter.clip_rect().top()
            && rect.top() <= painter.clip_rect().bottom()
        {
            painter.text(
                pos2(origin.x - right_margin, rect.center().y), Align2::RIGHT_CENTER,
                line.to_string(), FontId::monospace(12.0), color,
            );
        }
        first_row = row.ends_with_newline;
        if first_row {
            line += 1;
        }
    }
}

fn elided(painter: &egui::Painter, text: &str, font: FontId, color: Color32, max_width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(max_width.max(8.0));
    painter.layout_job(job)
}

/// A thin red bar running under the selection while Copilot works.
fn draw_progress(ctx: &egui::Context, view: &EditorView, anchor: Rect) {
    let painter = ctx
        .layer_painter(LayerId::new(Order::Foreground, Id::unique("nv-ai-progress")))
        .with_clip_rect(view.viewport);
    let left = anchor.left();
    let width = anchor.width().max(160.0);
    let y = anchor.bottom() + 4.0;
    painter.hline(left..=left + width, y, Stroke::new(2.0, theme::palette(ctx).hairline));
    let phase = (ctx.input(|i| i.time) / 1.2).fract() as f32;
    let segment = width * 0.32;
    let start = left - segment + (width + segment) * phase;
    let (from, to) = (start.max(left), (start + segment).min(left + width));
    if to > from {
        painter.hline(from..=to, y, Stroke::new(2.0, theme::palette(ctx).accent));
    }
}

fn settings_section(ui: &mut Ui, title: &str, description: &str) {
    let colors = theme::palette(ui.ctx());
    ui.add_space(16.0);
    ui.separator();
    ui.add_space(10.0);
    ui.label(egui::RichText::new(title).font(FontId::new(18.0, theme::semibold())).color(colors.ink));
    ui.label(egui::RichText::new(description).color(colors.muted));
    ui.add_space(2.0);
}

fn settings_style_choice(ui: &mut Ui, design: DesignStyle, selected: bool) -> bool {
    let colors = theme::Palette::new(ui.visuals().dark_mode, design);
    let current = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, design.label()));
    let painter = ui.painter();
    painter.rect(
        rect,
        design.corners(),
        colors.background,
        Stroke::new(
            if selected || response.has_focus() { 2.0 } else { 1.0 },
            if selected || response.has_focus() {
                current.accent
            } else if response.hovered() {
                current.muted
            } else {
                current.hairline
            },
        ),
        StrokeKind::Inside,
    );
    let preview = Rect::from_min_max(rect.min + vec2(12.0, 10.0), pos2(rect.right() - 12.0, rect.bottom() - 32.0));
    painter.rect_filled(preview, design.corners(), colors.title);
    let x = preview.left() + 10.0;
    for (row, fraction) in [0.55, 0.85, 0.68].into_iter().enumerate() {
        let y = preview.top() + 12.0 + row as f32 * 11.0;
        painter.hline(
            x..=x + (preview.width() - 20.0) * fraction,
            y,
            Stroke::new(if row == 0 { 3.0 } else { 1.5 }, if row == 0 { colors.accent } else { colors.muted }),
        );
    }
    painter.text(
        pos2(rect.left() + 12.0, rect.bottom() - 17.0),
        Align2::LEFT_CENTER,
        design.label(),
        FontId::new(13.0, theme::semibold()),
        colors.ink,
    );
    let indicator = pos2(rect.right() - 16.0, rect.bottom() - 17.0);
    painter.circle_stroke(indicator, 5.0, Stroke::new(1.0, if selected { current.accent } else { colors.muted }));
    if selected {
        painter.circle_filled(indicator, 2.5, current.accent);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn spinner(painter: &egui::Painter, center: Pos2, time: f64) {
    const DOTS: usize = 8;
    let head = (time * 12.0) as usize % DOTS;
    for i in 0..DOTS {
        let angle = i as f32 / DOTS as f32 * TAU;
        let age = (head + DOTS - i) % DOTS;
        let alpha = 1.0 - age as f32 / DOTS as f32;
        let point = center + vec2(angle.cos(), angle.sin()) * 5.0;
        painter.circle_filled(point, 1.3, theme::palette(painter.ctx()).accent.gamma_multiply(alpha.max(0.15)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headless_app() -> (egui::Context, NoteVibe, eframe::Frame) {
        let ctx = egui::Context::default();
        let mut app = NoteVibe::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            LaunchOptions {
                files: Vec::new(),
                native_frame: false,
                startup_log: false,
                exit_after_first_frame: true,
                main_ms: None,
            },
            Session { appearance: Appearance::Light, ..Session::default() },
        );
        app.first_frame_done = true;
        (ctx, app, eframe::Frame::_new_kittest())
    }

    fn run_frame(ctx: &egui::Context, app: &mut NoteVibe, frame: &mut eframe::Frame, events: Vec<egui::Event>) -> egui::FullOutput {
        let size = vec2(480.0, if app.settings_open { 640.0 } else { 360.0 });
        run_frame_sized(ctx, app, frame, events, size)
    }

    fn run_frame_sized(ctx: &egui::Context, app: &mut NoteVibe, frame: &mut eframe::Frame, events: Vec<egui::Event>, size: Vec2) -> egui::FullOutput {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(ctx.cumulative_frame_nr() as f64 * 0.25),
            events,
            ..egui::RawInput::default()
        };
        eframe::App::raw_input_hook(app, ctx, &mut raw);
        let mut output = ctx.run_ui(
            raw,
            |ui| eframe::App::ui(app, ui, frame),
        );
        output.textures_delta.clear();
        output
    }

    #[test]
    fn text_size_shortcuts_resize_notes_without_editing_or_zooming_controls() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Selected note text".into();
        let tab_id = app.tabs[0].meta.id;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        app.restore_selection(&ctx, &Selection { tab_id, range: 0..8 });
        let zoom = ctx.zoom_factor();
        for key in [Key::Plus, Key::Equals, Key::Minus] {
            run_frame(&ctx, &mut app, &mut frame, vec![key_event(key, Modifiers::CTRL)]);
        }
        assert_eq!(app.text_size, markdown::BODY_SIZE + 1.0);
        let wheel = |y, modifiers| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers,
            source: egui::MouseWheelSource::Wheel,
        };
        let output = run_frame(&ctx, &mut app, &mut frame, vec![wheel(120.0, Modifiers::CTRL)]);
        assert_eq!(app.text_size, markdown::BODY_SIZE + 2.0);
        assert_eq!(ctx.zoom_factor(), zoom);
        let note = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == app.tabs[0].text
                && text.galley.job.sections[0].format.line_height.is_some() =>
                Some(&text.galley.job),
            _ => None,
        }).expect("Rendered note");
        assert_eq!(note.sections[0].format.font_id.size, app.text_size);
        run_frame(&ctx, &mut app, &mut frame, vec![wheel(-120.0, Modifiers::CTRL)]);
        assert_eq!(app.text_size, markdown::BODY_SIZE + 1.0);
        assert_eq!(app.tabs[0].text, "Selected note text");
        assert_eq!(app.tabs[0].rev, 0);
        let range = app.editor_cursor(&ctx).as_sorted_char_range();
        assert_eq!((range.start.0, range.end.0), (0, 8));
        assert!(app.persist_due.is_some());
    }

    #[test]
    fn text_size_input_is_bounded_and_leaves_other_input_untouched() {
        let (_, mut app, _) = headless_app();
        for (start, key) in [(MIN_TEXT_SIZE, Key::Minus), (MAX_TEXT_SIZE, Key::Plus)] {
            app.text_size = start;
            let mut raw = egui::RawInput {
                events: vec![key_event(key, Modifiers::CTRL)],
                ..Default::default()
            };
            app.handle_text_size_input(&mut raw);
            assert_eq!(app.text_size, start);
            assert!(raw.events.is_empty());
        }
        let events = vec![
            key_event(Key::Plus, Modifiers::NONE),
            egui::Event::Text("+".into()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -120.0),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            },
        ];
        let mut raw = egui::RawInput { events: events.clone(), ..Default::default() };
        app.handle_text_size_input(&mut raw);
        assert_eq!(raw.events, events);
        assert_eq!(app.text_size, MAX_TEXT_SIZE);
    }

    #[test]
    fn text_size_commands_work_in_main_edit_and_context_menus() {
        for size in [vec2(360.0, 360.0), vec2(480.0, 640.0)] {
        for context_menu in [false, true] {
            let (ctx, mut app, mut frame) = headless_app();
            app.tabs[0].text = "My note".into();
            let click_at = |app: &mut NoteVibe, frame: &mut eframe::Frame, pos, button| {
                for pressed in [true, false] {
                    run_frame_sized(&ctx, app, frame, vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos, button, pressed, modifiers: Modifiers::NONE,
                        },
                    ], size);
                }
            };
            run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
            for (label, expected) in [("Increase text size", 16.0), ("Decrease text size", 15.0)] {
                if context_menu {
                    click_at(&mut app, &mut frame, pos2(120.0, 160.0), egui::PointerButton::Secondary);
                } else {
                    let pos = app.file_anchor.center();
                    click_at(&mut app, &mut frame, pos, egui::PointerButton::Primary);
                    let output = run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    click_at(&mut app, &mut frame, label_center(&output, "Edit"), egui::PointerButton::Primary);
                    assert!(app.file_open);
                }
                run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                let output = run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                let local_pos = label_center(&output, label);
                let pos = if context_menu {
                    ctx.layer_transform_to_global(LayerId::new(Order::Foreground,
                        editor_id(app.tabs[0].meta.id).with("popup")))
                        .map_or(local_pos, |transform| transform * local_pos)
                } else {
                    local_pos
                };
                click_at(&mut app, &mut frame, pos, egui::PointerButton::Primary);
                run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                assert_eq!(app.text_size, expected);
                assert!(!app.file_open);
                assert!(!egui::Popup::is_id_open(&ctx, editor_id(app.tabs[0].meta.id).with("popup")));
                assert_eq!(app.tabs[0].text, "My note");
                assert_eq!(app.tabs[0].rev, 0);
                assert_eq!(ctx.zoom_factor(), 1.0);
            }
        }
        }
    }

    fn click(ctx: &egui::Context, app: &mut NoteVibe, frame: &mut eframe::Frame, pos: Pos2) {
        for pressed in [true, false] {
            run_frame(ctx, app, frame, vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }

    fn label_center(output: &egui::FullOutput, label: &str) -> Pos2 {
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        }).unwrap_or_else(|| panic!("Missing UI label: {label}"))
    }

    fn scroll_to_label(ctx: &egui::Context, app: &mut NoteVibe, frame: &mut eframe::Frame, label: &str) -> Pos2 {
        for _ in 0..32 {
            let output = run_frame(ctx, app, frame, Vec::new());
            if let Some(center) = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    let center = text.pos + text.galley.size() / 2.0;
                    shape.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            }) {
                return center;
            }
            run_frame(ctx, app, frame, vec![
                egui::Event::PointerMoved(pos2(240.0, 300.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -80.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        panic!("Could not scroll to UI label: {label}");
    }

    fn key_event(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    #[test]
    fn find_handles_unicode_case_empty_queries_and_character_expansions() {
        assert_eq!(find_matches("a 🌍 ÉTÉ été", "été", false), vec![4..7, 8..11]);
        assert_eq!(find_matches("a 🌍 ÉTÉ été", "été", true), vec![8..11]);
        assert_eq!(find_matches("🌍🌍", "🌍", false), vec![0..1, 1..2]);
        assert_eq!(find_matches("banana", "ana", true), vec![1..4]);
        assert_eq!(find_matches("İ i", "i", false), vec![2..3]);
        assert_eq!(find_matches("İ i", "İ", false), vec![0..1]);
        assert!(find_matches("note", "", false).is_empty());
        assert!(find_matches("", "note", false).is_empty());
        assert!(find_matches("note", "missing", false).is_empty());
    }

    #[test]
    fn edit_commands_preserve_whitespace_selections_and_use_native_undo_and_clipboard() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "a  🌍b".into();
        let tab_id = app.tabs[0].meta.id;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        app.restore_selection(&ctx, &Selection { tab_id, range: 1..3 });
        app.edit_command = Some(EditCommand::Copy);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(output.platform_output.commands.iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == "  ")));
        assert_eq!(app.tabs[0].text, "a  🌍b");
        app.edit_command = Some(EditCommand::Cut);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert_eq!(app.tabs[0].text, "a🌍b");
        assert_eq!(app.tabs[0].rev, 1);
        app.edit_command = Some(EditCommand::Undo);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert_eq!(app.tabs[0].text, "a  🌍b");
        app.restore_selection(&ctx, &Selection { tab_id, range: 3..4 });
        app.edit_command = Some(EditCommand::Paste);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(output.viewport_output.values().any(|viewport| viewport.commands.iter()
            .any(|command| matches!(command, ViewportCommand::RequestPaste))));
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Paste("é\n".into())]);
        assert_eq!(app.tabs[0].text, "a  é\nb");
        app.edit_command = Some(EditCommand::SelectAll);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let range = app.editor_cursor(&ctx).as_sorted_char_range();
        assert_eq!((range.start.0, range.end.0), (0, 6));
        app.edit_command = Some(EditCommand::Delete);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(app.tabs[0].text.is_empty());
        assert!(app.persist_due.is_some());
    }

    #[test]
    fn find_shortcuts_wrap_without_editing_and_close_back_to_editor() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "🌍 alpha ALPHA".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        app.restore_selection(&ctx, &Selection { tab_id: app.tabs[0].meta.id, range: 0..0 });
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::F, Modifiers::COMMAND)]);
        assert!(app.find.open);
        assert!(ctx.memory(|m| m.has_focus(Id::unique("nv-find-query"))));
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("alpha".into())]);
        assert_eq!(app.find.matches, vec![2..7, 8..13]);
        assert_eq!(app.find.current, Some(0));
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.find.current, Some(1));
        assert!(ctx.memory(|m| m.has_focus(Id::unique("nv-find-query"))));
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(app.find.current, Some(0));
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.find.current, Some(1));
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::F3, Modifiers::NONE)]);
        assert_eq!(app.find.current, Some(0));
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::F3, Modifiers::SHIFT)]);
        assert_eq!(app.find.current, Some(1));
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::Escape, Modifiers::NONE)]);
        assert!(!app.find.open);
        assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
        assert_eq!(app.tabs[0].text, "🌍 alpha ALPHA");
        assert_eq!(app.tabs[0].rev, 0);
        assert!(app.ai.is_none());
    }

    #[test]
    fn find_refreshes_for_edits_and_tabs_and_commands_respect_ai_lock() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "first first".into();
        app.find.query = "first".into();
        app.find.open = true;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert_eq!(app.find.matches, vec![0..5, 6..11]);
        app.tabs[0].text = "first".into();
        app.tabs[0].rev += 1;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert_eq!(app.find.matches, vec![0..5]);
        app.new_tab();
        app.tabs[app.active].text = "no result".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(app.find.matches.is_empty());
        let tab_id = app.tabs[app.active].meta.id;
        app.op = Some(AiOp {
            id: 1, tab_id, action: Action::Rewrite, range: 0..9,
            original: "no result".into(), text: String::new(), done: false,
        });
        app.edit_command = Some(EditCommand::SelectAll);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        app.edit_command = Some(EditCommand::Delete);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert_eq!(app.tabs[app.active].text, "no result");
        assert_eq!(app.tabs[app.active].rev, 0);
    }

    #[test]
    fn find_reveals_distant_matches_and_reports_no_results() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = format!("{}needle", "A line of text\n".repeat(200));
        app.find.query = "needle".into();
        app.edit_command = Some(EditCommand::FindNext);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let start = app.find.matches[0].start;
        let visible = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == app.tabs[0].text => {
                let rect = text.galley.pos_from_cursor(CCursor::new(start))
                    .translate(text.pos.to_vec2());
                Some((rect, shape.clip_rect))
            }
            _ => None,
        }).collect::<Vec<_>>();
        assert!(visible.iter().any(|(rect, clip)| clip.contains(rect.center())), "{visible:?}");
        app.find.query = "absent".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "No matches");
        assert!(app.find.current.is_none());
    }

    #[test]
    fn find_expands_collapsed_markdown_before_revealing_a_match() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "# Heading\nHidden needle\n# Next\nVisible".into();
        app.tabs[0].meta.mode = Mode::Markdown;
        let heading = markdown::headings(&app.tabs[0].text).remove(0);
        app.tabs[0].folds.toggle(&heading);
        app.edit_command = Some(EditCommand::Find);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(app.tabs[0].folds.is_collapsed(&heading));
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("needle".into())]);
        assert!(!app.tabs[0].folds.is_collapsed(&heading));
        assert_eq!(app.find.matches, vec![17..23]);
        assert_eq!(app.tabs[0].rev, 0);
    }

    #[test]
    fn edit_commands_are_reachable_from_file_and_context_menus() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "My note".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let anchor = app.file_anchor.center();
        click(&ctx, &mut app, &mut frame, anchor);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Edit"));
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Select all"));
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(!app.file_open);
        let range = app.editor_cursor(&ctx).as_sorted_char_range();
        assert_eq!((range.start.0, range.end.0), (0, 7));
        let pos = pos2(180.0, 170.0);
        for pressed in [true, false] {
            run_frame(&ctx, &mut app, &mut frame, vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
                },
            ]);
        }
        let range = app.editor_cursor(&ctx).as_sorted_char_range();
        assert_eq!((range.start.0, range.end.0), (0, 7), "Right-click must retain the selection");
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(egui::Popup::is_id_open(&ctx, editor_id(app.tabs[0].meta.id).with("popup")));
        let range = app.editor_cursor(&ctx).as_sorted_char_range();
        assert_eq!((range.start.0, range.end.0), (0, 7), "Open popup must retain the selection");
        let local_pos = label_center(&output, "Copy");
        let copy_pos = ctx.layer_transform_to_global(LayerId::new(Order::Foreground,
            editor_id(app.tabs[0].meta.id).with("popup"))).map_or(local_pos, |transform| transform * local_pos);
        let mut commands = Vec::new();
        for pressed in [true, false] {
            let output = run_frame(&ctx, &mut app, &mut frame, vec![
                egui::Event::PointerMoved(copy_pos),
                egui::Event::PointerButton {
                    pos: copy_pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                },
            ]);
            commands.extend(output.platform_output.commands);
        }
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        commands.extend(output.platform_output.commands);
        assert!(commands.iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == "My note")));
        assert_eq!(app.tabs[0].text, "My note");
    }

    #[test]
    fn heading_arrows_fold_sections_without_changing_text_or_source_coordinates() {
        for workflow in [Workflow::WritingSheet, Workflow::RevisionBench] {
            for show_line_numbers in [false, true] {
            let (ctx, mut app, mut frame) = headless_app();
            app.workflow = workflow;
            app.show_line_numbers = show_line_numbers;
            let original = "## Section\nbody\n### Child\n#### Deep\ntext\n## Peer\npeer\n";
            app.tabs[0].text = original.into();
            app.tabs[0].meta.mode = Mode::Markdown;
            let headings = markdown::headings(original);
            let editor_shape = |output: &egui::FullOutput| {
                output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == original => Some(text.clone()),
                    _ => None,
                }).expect("editor text")
            };
            run_frame(&ctx, &mut app, &mut frame, Vec::new());
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            let expanded = editor_shape(&output);
            let caret = expanded.galley.pos_from_cursor(CCursor::new(0));
            let arrow = expanded.pos + vec2(-14.0, caret.center().y);
            click(&ctx, &mut app, &mut frame, arrow);
            assert!(app.tabs[0].folds.is_collapsed(&headings[0]));
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            let folded = editor_shape(&output);
            assert!(folded.galley.size().y < expanded.galley.size().y);
            assert_eq!(folded.galley.end().index.0, original.chars().count());
            let child_row = folded.galley.layout_from_cursor(CCursor::new(headings[1].start)).row;
            assert_eq!(folded.galley.rows[child_row].height(), 0.0);
            assert!(folded.galley.rows[child_row].visuals.mesh.is_empty());
            let peer = folded.galley.pos_from_cursor(CCursor::new(headings[3].start));
            assert!((peer.top() - caret.bottom() - caret.height() * 0.2).abs() < 0.5);
            assert_eq!(app.tabs[0].text, original);
            assert_eq!(app.tabs[0].rev, 0);
            if show_line_numbers {
                label_center(&output, "1");
                label_center(&output, "6");
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if ["2", "3", "4", "5"].contains(&text.galley.text()))));
            }
            let id = editor_id(app.tabs[0].meta.id);
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
            state.cursor.set_char_range(Some(cursor_range(&(0..original.chars().count()))));
            state.store(&ctx, id);
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            assert_eq!(app.selection.as_ref().unwrap().range, 0..original.chars().count());
            let _ = ctx.tessellate(output.shapes, output.pixels_per_point);
            click(&ctx, &mut app, &mut frame, arrow);
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            assert_eq!(editor_shape(&output).galley.size(), expanded.galley.size());
            assert!(!app.tabs[0].folds.is_collapsed(&headings[0]));
            }
        }
    }

    #[test]
    fn status_bar_toggles_line_numbers_without_editing_notes() {
        for workflow in [Workflow::WritingSheet, Workflow::RevisionBench] {
            for style in DesignStyle::ALL {
                let (ctx, mut app, mut frame) = headless_app();
                app.workflow = workflow;
                app.design_style = style;
                app.tabs[0].text = "first\n\nlast\n".into();
                let text = app.tabs[0].text.clone();
                let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
                let toggle = label_center(&output, "42");
                assert!((360.0 - STATUS_H..360.0).contains(&toggle.y));
                assert!(toggle.x < label_center(&output, "Plain text").x);
                let off_color = output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "42" => Some(t.galley.job.sections[0].format.color),
                    _ => None,
                }).unwrap();
                assert!(app.notes_anchor.right() < app.new_anchor.left());
                click(&ctx, &mut app, &mut frame, toggle);
                assert!(app.show_line_numbers);
                assert!(app.persist_due.is_some());
                let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
                for number in ["1", "2", "3", "4"] {
                    label_center(&output, number);
                }
                let on_color = output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "42" => Some(t.galley.job.sections[0].format.color),
                    _ => None,
                }).unwrap();
                assert_ne!(on_color, off_color);
                assert_eq!(ctx.memory(|m| m.focused()), Some(editor_id(app.tabs[0].meta.id)));
                click(&ctx, &mut app, &mut frame, toggle);
                assert!(!app.show_line_numbers);
                let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
                assert!(!output.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::Text(t) if t.galley.job.text == "1")));
                assert_eq!(app.tabs[0].text, text);
                assert_eq!(app.tabs[0].rev, 0);
            }
        }
    }

    #[test]
    fn line_numbers_control_stays_in_status_bar_with_native_frame_and_markdown() {
        for native_frame in [false, true] {
            for mode in [Mode::Plain, Mode::Markdown] {
                for width in [480.0, 900.0] {
                    let (ctx, mut app, mut frame) = headless_app();
                    app.native_frame = native_frame;
                    app.tabs[0].meta.mode = mode;
                    let output = run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), vec2(width, 360.0));
                    let text = output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == "42" => Some(text),
                        _ => None,
                    }).expect("line-number toggle");
                    assert_eq!(text.galley.rows.len(), 1, "42 must stay on one row");
                    let bounds = Rect::from_min_size(text.pos, text.galley.size());
                    assert!(bounds.top() >= 360.0 - STATUS_H);
                    assert!(bounds.bottom() <= 360.0);
                    let toggle = label_center(&output, "42");
                    assert!((360.0 - STATUS_H..360.0).contains(&toggle.y));
                    let mode_label = label_center(&output, if mode == Mode::Plain { "Plain text" } else { "Markdown" });
                    assert!((toggle.y - mode_label.y).abs() < 1.0, "Status controls must align");
                    assert!(toggle.x < mode_label.x);
                    assert!(!companion_rect(Rect::from_min_size(pos2(0.0, 360.0 - STATUS_H), vec2(width, STATUS_H))).contains(toggle));
                }
            }
        }
    }

    #[test]
    fn editing_folded_note_reveals_text_and_keeps_native_undo() {
        let (ctx, mut app, mut frame) = headless_app();
        let original = "# Title\nhidden \u{1f30d}\n";
        app.tabs[0].text = original.into();
        app.tabs[0].meta.mode = Mode::Markdown;
        let headings = markdown::headings(original);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let id = editor_id(app.tabs[0].meta.id);
        app.tabs[0].folds.toggle(&headings[0]);
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(7))));
        state.store(&ctx, id);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("!".into())]);
        assert_eq!(app.tabs[0].text, "# Title!\nhidden \u{1f30d}\n");
        assert!(app.tabs[0].folds.hidden_ranges(&headings).is_empty());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }]);
        assert_eq!(app.tabs[0].text, original);
    }

    #[test]
    fn folding_terminal_section_removes_all_hidden_height_and_preserves_cached_layout() {
        let (ctx, _app, _frame) = headless_app();
        let text = "# Title\nlong body that wraps into several rows\n\u{1f30d}\n";
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let colors = theme::palette(ui.ctx());
            let job = markdown::layout_job(text, true, 120.0, None, colors, markdown::BODY_SIZE);
            let expanded = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let mut folds = markdown::Folds::default();
            let headings = markdown::headings(text);
            folds.toggle(&headings[0]);
            let folded = markdown::fold_galley(expanded.clone(), &folds.hidden_ranges(&headings));
            assert_eq!(folded.text(), text);
            assert_eq!(folded.rows.len(), expanded.rows.len());
            assert!((folded.size().y - expanded.rows[0].height() * 1.2).abs() < 0.01);
            assert!(expanded.size().y > folded.size().y);
            assert!(folded.rows.iter().skip(1).all(|row| {
                row.height() == 0.0 && row.visuals.mesh.is_empty()
            }));
            assert_eq!(folded.end().index.0, text.chars().count());
        });
        output.textures_delta.clear();
    }

    #[test]
    fn folded_heading_margins_scale_and_follow_the_last_wrapped_row() {
        let ctx = egui::Context::default();
        let text = "## A long heading that wraps across rows\nbody\n## Peer\nbody\n## Last\nbody";
        for scale in [0.6, 1.0, 2.0] {
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut job = markdown::layout_job(
                    text, true, 120.0 * scale, None, theme::palette(ui.ctx()), markdown::BODY_SIZE,
                );
                markdown::scale_text(&mut job, scale);
                let expanded = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
                let headings = markdown::headings(text);
                let mut folds = markdown::Folds::default();
                for heading in &headings {
                    folds.toggle(heading);
                }
                let folded = markdown::fold_galley(expanded.clone(), &folds.hidden_ranges(&headings));
                let mut expected_top = 0.0;
                for heading in &headings {
                    let first = expanded.layout_from_cursor(CCursor::new(heading.start)).row;
                    let last = expanded.layout_from_cursor(CCursor::new(heading.body.start - 1)).row;
                    assert!((folded.rows[first].pos.y - expected_top).abs() < 0.01);
                    for index in first..=last {
                        assert_eq!(folded.rows[index].height(), expanded.rows[index].height());
                        assert!((folded.rows[index].pos.y - folded.rows[first].pos.y
                            - (expanded.rows[index].pos.y - expanded.rows[first].pos.y)).abs() < 0.01);
                    }
                    expected_top += expanded.rows[last].rect().bottom()
                        - expanded.rows[first].pos.y + expanded.rows[last].height() * 0.2;
                }
                assert!((folded.size().y - expected_top).abs() < 0.01);
                assert_eq!(folded.text(), text);
                assert_eq!(ui.fonts_mut(|fonts| fonts.layout_job(job)).size(), expanded.size());
            });
        }
    }

    #[test]
    fn gutter_tracks_logical_lines_and_clips_with_the_editor() {
        let ctx = egui::Context::default();
        let wrapped = format!("# Heading\n{}\n\n", "wrapped \u{1f30d} text ".repeat(12));
        for text in ["", "\n", wrapped.as_str()] {
            for scrolled in [false, true] {
                let mut expected = Vec::new();
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let colors = theme::palette(&ctx);
                    let galley = ui.painter().layout_job(markdown::layout_job(
                        text, true, 100.0, None, colors, markdown::BODY_SIZE,
                    ));
                    let origin = pos2(100.0, if scrolled { -60.0 } else { 20.0 });
                    let clip = Rect::from_min_size(
                        Pos2::ZERO, vec2(300.0, if scrolled { 80.0 } else { galley.size().y + 40.0 }),
                    );
                    let painter = ui.painter().with_clip_rect(clip);
                    draw_line_numbers(&painter, &galley, origin, colors.muted, 12.0);
                    expected = galley.rows.iter().enumerate()
                        .filter(|(i, _)| *i == 0 || galley.rows[i - 1].ends_with_newline)
                        .enumerate()
                        .filter_map(|(line, (_, row))| {
                            let rect = row.rect().translate(origin.to_vec2());
                            (rect.bottom() >= clip.top() && rect.top() <= clip.bottom())
                                .then_some(((line + 1).to_string(), rect.center().y))
                        }).collect();
                    if !scrolled {
                        assert_eq!(expected.len(), text.bytes().filter(|&b| b == b'\n').count() + 1);
                    }
                });
                let labels: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.job.text.clone(), t.pos.y + t.galley.size().y / 2.0)),
                    _ => None,
                }).collect();
                assert_eq!(labels.len(), expected.len());
                for ((label, y), (number, start)) in labels.iter().zip(&expected) {
                    assert_eq!(label, number);
                    assert!((y - start).abs() < 1.0);
                }
                output.textures_delta.clear();
            }
        }
    }

    #[test]
    fn hub_uses_selection_or_whole_note_in_character_coordinates() {
        let mut tab = Tab::new_untitled(7);
        tab.text = "hello \u{1f30d}".into();
        assert_eq!(hub_target(&tab, None).range, 0..7);
        let selection = Selection { tab_id: 7, range: 6..7 };
        assert_eq!(hub_target(&tab, Some(&selection)), selection);
        let other_tab = Selection { tab_id: 8, range: 30..40 };
        assert_eq!(hub_target(&tab, Some(&other_tab)).range, 0..7);
        tab.text.clear();
        assert_eq!(hub_target(&tab, None).range, 0..0);
    }

    fn qualified_idea() -> Idea {
        proactive::parse(
            r#"{"helpful":true,"usefulness":9,"kind":"writing","title":"Name the deadline","detail":"Replace soon with a concrete date.","reason":"The recipient needs a deadline.","evidence":"Reply soon"}"#,
            "Reply soon about the project proposal.",
        ).unwrap().unwrap()
    }

    #[test]
    fn proactive_analysis_waits_for_edits_and_idle_and_manual_actions_take_priority() {
        let (ctx, mut app, _frame) = headless_app();
        app.exit_after_first_frame = false;
        app.ai_proactive = true;
        app.tabs[0].text = "Reply soon about the project proposal.".into();
        let (worker, mut commands, events) = ai::Ai::mock();
        app.ai = Some(worker);
        app.ai_state = AiState::Ready("Test".into());
        let now = Instant::now();
        app.proactive_tick(&ctx, now);
        assert!(commands.try_recv().is_err()); // Opening a note is not an edit.
        app.on_edited(None);
        let target = app.active_target();
        app.proactive_schedule.edited(target, now);
        app.proactive_tick(&ctx, now + proactive::IDLE - Duration::from_millis(1));
        assert!(commands.try_recv().is_err());
        app.proactive_tick(&ctx, now + proactive::IDLE);
        let request_id = match commands.try_recv().unwrap() {
            ai::Command::Analyze { id, original } => {
                assert_eq!(original, app.tabs[0].text);
                id
            }
            _ => panic!("Expected background analysis"),
        };
        let selection = hub_target(&app.tabs[0], None);
        app.start_ai(&ctx, selection, Action::Shorter);
        assert!(matches!(commands.try_recv().unwrap(), ai::Command::Cancel { id } if id == request_id));
        assert!(matches!(commands.try_recv().unwrap(), ai::Command::Run { .. }));
        events.send(ai::Event::Idea { id: request_id, idea: Some(qualified_idea()) }).unwrap();
        app.poll_ai(&ctx);
        assert!(app.writing_idea.is_none());
        assert!(app.op.is_some());
    }

    #[test]
    fn ideas_are_discarded_on_revision_changes_tab_switches_and_opt_out() {
        let (ctx, mut app, _frame) = headless_app();
        app.ai_proactive = true;
        app.tabs[0].text = "Reply soon about the project proposal.".into();
        let target = app.active_target();
        app.proactive_running = Some((10, target));
        app.tabs[0].rev += 1;
        app.receive_idea(10, Some(qualified_idea()));
        assert!(app.writing_idea.is_none());
        let target = app.active_target();
        app.proactive_running = Some((11, target));
        app.receive_idea(11, None);
        assert!(app.writing_idea.is_none());
        app.proactive_running = Some((12, target));
        app.receive_idea(12, Some(qualified_idea()));
        assert!(app.writing_idea.is_some());
        assert!(!app.idea_open);
        app.tabs.push(Tab::new_untitled(999));
        app.active = 1;
        app.proactive_tick(&ctx, Instant::now());
        assert!(app.writing_idea.is_none());
        let (worker, mut commands, _events) = ai::Ai::mock();
        app.ai = Some(worker);
        app.proactive_running = Some((13, app.active_target()));
        app.ai_proactive = false;
        app.proactive_tick(&ctx, Instant::now());
        assert!(matches!(commands.try_recv().unwrap(), ai::Command::Cancel { id: 13 }));
        assert!(app.proactive_running.is_none());
    }

    #[test]
    fn every_idea_badge_waits_for_a_click_and_never_edits_the_note() {
        for badge in [IdeaBadge::Lightbulb, IdeaBadge::Exclamation, IdeaBadge::Sparkle] {
            let (ctx, mut app, mut frame) = headless_app();
            app.ai_proactive = true;
            app.tabs[0].text = "Reply soon about the project proposal.".into();
            app.writing_idea = Some(WritingIdea {
                target: app.active_target(), idea: qualified_idea(), badge,
            });
            for _ in 0..4 { run_frame(&ctx, &mut app, &mut frame, Vec::new()); }
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            assert!(!output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Name the deadline")
            }));
            let companion = app.hub_anchor.center();
            click(&ctx, &mut app, &mut frame, companion);
            assert!(app.idea_open);
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            label_center(&output, "Name the deadline");
            assert_eq!(app.tabs[0].text, "Reply soon about the project proposal.");
            assert!(app.ai.is_none());
            click(&ctx, &mut app, &mut frame, label_center(&output, "Dismiss"));
            assert!(app.writing_idea.is_none());
            assert!(!app.idea_open);
        }
    }

    #[test]
    fn translation_idea_requires_a_click_then_uses_existing_review_workflow() {
        let (ctx, mut app, mut frame) = headless_app();
        app.ai_proactive = true;
        let original = "Please reply mañana about the project.";
        app.tabs[0].text = original.into();
        let mut idea = qualified_idea();
        idea.kind = proactive::Kind::Translate;
        idea.target_language = Some("English".into());
        app.writing_idea = Some(WritingIdea {
            target: app.active_target(), idea, badge: IdeaBadge::Lightbulb,
        });
        let (worker, mut commands, _events) = ai::Ai::mock();
        app.ai = Some(worker);
        app.ai_state = AiState::Ready("Test".into());
        for _ in 0..4 { run_frame(&ctx, &mut app, &mut frame, Vec::new()); }
        assert!(commands.try_recv().is_err());
        let companion = app.hub_anchor.center();
        click(&ctx, &mut app, &mut frame, companion);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Review translation"));
        assert!(matches!(commands.try_recv().unwrap(),
            ai::Command::Run { prompt, original: sent, .. }
                if prompt.contains("Translate the text into English.") && sent == original));
        assert!(matches!(&app.op.as_ref().unwrap().action,
            Action::Translate(language) if language == "English"));
        assert!(app.writing_idea.is_none());
        assert_eq!(app.tabs[0].text, original);
    }

    #[test]
    fn proactive_setting_is_opt_in_persisted_and_describes_examples() {
        let (ctx, mut app, mut frame) = headless_app();
        assert!(!app.ai_proactive);
        app.settings_open = true;
        let checkbox = scroll_to_label(&ctx, &mut app, &mut frame, "Offer proactive writing ideas");
        click(&ctx, &mut app, &mut frame, checkbox);
        assert!(app.ai_proactive);
        assert!(app.persist_due.is_some());
        assert!(app.ai.is_none());
        scroll_to_label(&ctx, &mut app, &mut frame,
            "Examples: clarify an awkward sentence, flag a request missing a deadline, or offer translation when languages appear accidentally mixed. Intentional bilingual text, names and code should be left alone.");
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text.contains("missing a deadline"))
        }));
        let session: Session = serde_json::from_str(r#"{"ai_proactive":true}"#).unwrap();
        let restored = NoteVibe::new(
            &eframe::CreationContext::_new_kittest(ctx), LaunchOptions {
                files: Vec::new(), native_frame: false, startup_log: false,
                exit_after_first_frame: true, main_ms: None,
            }, session,
        );
        assert!(restored.ai_proactive);
        assert!(restored.ai.is_none());
    }

    #[test]
    fn both_workflows_in_all_styles_start_ready_without_ai() {
        for workflow in [Workflow::WritingSheet, Workflow::RevisionBench] {
            for design in DesignStyle::ALL {
                let (ctx, mut app, mut frame) = headless_app();
                app.workflow = workflow;
                app.design_style = design;
                theme::install(&ctx, Appearance::Light, design);
                run_frame(&ctx, &mut app, &mut frame, Vec::new());
                run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("First thought".into())]);
                assert_eq!(app.tabs[0].text, "First thought");
                assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
                assert!(app.ai.is_none());
                assert!(matches!(app.ai_state, AiState::Off));
                assert!(!app.review_in_pane());
                assert_eq!(theme::design_style(&ctx), design);
            }
        }
    }

    #[test]
    fn settings_open_from_menu_without_starting_ai_or_editing_note() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Keep my draft".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let menu = app.file_anchor.center();
        click(&ctx, &mut app, &mut frame, menu);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Settings"));
        assert!(app.settings_open);
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("Not a note edit".into())]);
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert!(app.ai.is_none());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Writing Sheet"));
        assert_eq!(app.workflow, Workflow::WritingSheet);
        let nordic = scroll_to_label(&ctx, &mut app, &mut frame, "Nordic");
        click(&ctx, &mut app, &mut frame, nordic);
        assert_eq!(app.design_style, DesignStyle::Nordic);
        assert_eq!(theme::design_style(&ctx), DesignStyle::Nordic);
        assert!(app.persist_due.is_some());
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert!(app.ai.is_none());
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!app.settings_open);
        assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
    }

    #[test]
    fn settings_page_keeps_background_clicks_and_returns_to_the_note() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Keep my draft".into();
        app.settings_open = true;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Back to note");
        assert!(!output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.job.text == "Keep my draft"
                    && text.galley.job.sections[0].format.line_height.is_some())
        }));
        click(&ctx, &mut app, &mut frame, pos2(450.0, 320.0));
        assert!(app.settings_open);
        let about = format!("About NoteVibe {}", env!("NOTEVIBE_BUILD_VERSION"));
        scroll_to_label(&ctx, &mut app, &mut frame, &about);
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::K, Modifiers::COMMAND)]);
        assert!(!app.hub_open);
        assert!(app.settings_open);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Back to note"));
        assert!(!app.settings_open);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
        assert_eq!(app.tabs[0].text, "Keep my draft");
    }

    #[test]
    fn settings_style_previews_reflow_and_keep_themes_and_notes_intact() {
        for size in [vec2(480.0, 300.0), vec2(1060.0, 720.0), vec2(1920.0, 1080.0)] {
            for design in DesignStyle::ALL {
                for appearance in [Appearance::Light, Appearance::Dark] {
                    let (ctx, mut app, mut frame) = headless_app();
                    app.settings_open = true;
                    app.design_style = design;
                    app.tabs[0].text = "Keep my draft".into();
                    theme::install(&ctx, appearance, design);
                    run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    let output = run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    let back = label_center(&output, "Back to note");
                    assert!(Rect::from_min_size(Pos2::ZERO, size).contains(back));
                    if size.y >= 720.0 {
                        let swiss = label_center(&output, "Swiss");
                        let mono = label_center(&output, "Mono");
                        assert_eq!(swiss.y, mono.y);
                        assert!(mono.x > swiss.x);
                        assert!(mono.x < size.x - 20.0);
                    }
                    assert_eq!(app.tabs[0].text, "Keep my draft");
                    assert!(app.ai.is_none());
                }
            }
        }
    }

    #[test]
    fn escape_dismisses_update_dialog_before_leaving_settings() {
        let (ctx, mut app, mut frame) = headless_app();
        app.settings_open = true;
        app.updates_open = true;
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::Escape, Modifiers::NONE)]);
        assert!(!app.updates_open);
        assert!(app.settings_open);
        run_frame(&ctx, &mut app, &mut frame, vec![key_event(Key::Escape, Modifiers::NONE)]);
        assert!(!app.settings_open);
    }

    #[test]
    fn new_note_from_settings_returns_to_an_editable_note() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Keep my draft".into();
        app.settings_open = true;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let new_note = app.new_anchor.center();
        click(&ctx, &mut app, &mut frame, new_note);
        assert!(!app.settings_open);
        assert_eq!(app.tabs.len(), 2);
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("A new thought".into())]);
        assert_eq!(app.tabs[app.active].text, "A new thought");
        assert_eq!(app.tabs[0].text, "Keep my draft");
    }

    #[test]
    fn mono_style_gives_every_character_the_same_width() {
        let text = "iiii WWWW **bold** *ital* `code`";
        let advances = |design| {
            let (ctx, _app, _frame) = headless_app();
            theme::install(&ctx, Appearance::Light, design);
            let mut advances = Vec::new();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let colors = theme::palette(ui.ctx());
                let job = markdown::layout_job(text, true, 2000.0, None, colors, markdown::code_size(design));
                let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                advances = galley.rows[0].glyphs.iter().map(|glyph| glyph.advance_width).collect();
            });
            output.textures_delta.clear();
            advances
        };
        let uniform = |widths: &[f32]| widths.iter().all(|w| (w - widths[0]).abs() < 0.01);
        let mono = advances(DesignStyle::Mono);
        assert_eq!(mono.len(), text.chars().count());
        assert!(uniform(&mono), "{mono:?}");
        assert!(!uniform(&advances(DesignStyle::Swiss)));
    }

    #[test]
    fn updates_are_reachable_from_file_menu_without_startup_network_or_note_changes() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Keep my draft".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(app.update_worker.is_none());
        assert!(!app.updates_open);
        let menu = app.file_anchor.center();
        click(&ctx, &mut app, &mut frame, menu);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Help"));
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "GitHub releases");
        // Hold a fake in-flight check so this UI test never contacts GitHub.
        let (sender, receiver) = mpsc::channel();
        app.update_worker = Some(receiver);
        click(&ctx, &mut app, &mut frame, label_center(&output, "Check for updates"));
        assert!(app.updates_open);
        assert!(!app.file_open);
        sender.send(updates::Event::Checked(Ok(None))).unwrap();
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "You are up to date.");
        label_center(&output, "GitHub releases");
        assert!(app.update_worker.is_none());
        assert!(app.available_update.is_none());
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert!(app.ai.is_none());
    }

    #[test]
    fn update_failures_remain_visible_and_allow_retry() {
        let (ctx, mut app, mut frame) = headless_app();
        app.updates_open = true;
        let (sender, receiver) = mpsc::channel();
        app.update_worker = Some(receiver);
        sender.send(updates::Event::Checked(Err("GitHub is unavailable".into()))).unwrap();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "GitHub is unavailable");
        label_center(&output, "Check for updates");
        assert!(app.update_failed);
        assert!(app.update_worker.is_none());
        assert!(!app.update_installing);
        assert!(app.status.as_ref().unwrap().error);
        let (sender, receiver) = mpsc::channel();
        app.update_worker = Some(receiver);
        drop(sender);
        app.poll_updates();
        assert!(app.update_message.contains("worker stopped"));
        assert!(app.update_worker.is_none());
    }

    #[test]
    fn clicking_outside_updates_closes_them_without_stopping_the_check() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Keep my draft".into();
        app.updates_open = true;
        let (sender, receiver) = mpsc::channel();
        app.update_worker = Some(receiver);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "NoteVibe updates"));
        assert!(app.updates_open);

        click(&ctx, &mut app, &mut frame, pos2(450.0, 260.0));
        assert!(!app.updates_open);
        assert!(app.update_worker.is_some());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
        assert_eq!(app.tabs[0].text, "Keep my draft");

        sender.send(updates::Event::Checked(Ok(None))).unwrap();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(app.update_worker.is_none());
        assert_eq!(app.update_message, "You are up to date.");
        assert!(!app.updates_open);
    }

    #[test]
    fn clicking_releases_in_updates_requests_the_browser_without_closing_the_window() {
        let (ctx, mut app, mut frame) = headless_app();
        app.updates_open = true;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let pos = label_center(&output, "GitHub releases");
        for pressed in [true, false] {
            let output = run_frame(&ctx, &mut app, &mut frame, vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
            if !pressed {
                assert!(output.platform_output.commands.iter().any(|command| {
                    matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == updates::RELEASES_URL)
                }));
            }
            assert!(app.updates_open);
        }
    }

    #[test]
    fn grouping_ignores_passive_chooser_but_records_intentional_scrolling_without_loading() {
        let (ctx, mut app, mut frame) = headless_app();
        app.ai_grouping_suggestions = true;
        app.hidden = (0..20).map(|i| TabMeta {
            id: 100 + i,
            path: Some(PathBuf::from(format!(r"C:\not-a-real-notevibe-folder\Topic {i}.txt"))),
            ..TabMeta::default()
        }).collect();
        let hidden = app.hidden.clone();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let trigger = app.notes_anchor.center();
        click(&ctx, &mut app, &mut frame, trigger);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(!app.grouping.has_context());
        let pos = label_center(&output, "\u{21ba}  Topic 0.txt");
        run_frame(&ctx, &mut app, &mut frame, vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -150.0),
                phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            },
        ]);
        assert!(app.grouping.has_context());
        assert_eq!(app.hidden, hidden);
        assert_eq!(app.tabs.len(), 1);
        assert!(app.ai.is_none());
    }

    #[test]
    fn grouping_setting_is_separate_opt_in_and_does_not_load_ai() {
        let (ctx, mut app, mut frame) = headless_app();
        app.settings_open = true;
        app.tabs[0].text = "Keep my draft".into();
        assert!(!app.ai_grouping_suggestions);
        let checkbox = scroll_to_label(&ctx, &mut app, &mut frame,
            "Suggest groups while browsing recent notes");
        click(&ctx, &mut app, &mut frame, checkbox);
        assert!(app.ai_grouping_suggestions);
        assert!(!app.ai_internet_search);
        assert!(app.persist_due.is_some());
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert!(app.ai.is_none());
        let restored: Session = serde_json::from_value(serde_json::json!({
            "ai_grouping_suggestions": true
        })).unwrap();
        assert!(restored.ai_grouping_suggestions);
        let old: Session = serde_json::from_str("{}").unwrap();
        assert!(!old.ai_grouping_suggestions);
    }

    #[test]
    fn grouping_badge_requires_click_and_never_edits_or_opens_notes() {
        let (ctx, mut app, mut frame) = headless_app();
        app.ai_grouping_suggestions = true;
        app.tabs[0].text = "Keep my draft".into();
        let hidden = vec![
            TabMeta { id: 100, title: "Project plan".into(), ..TabMeta::default() },
            TabMeta { id: 101, title: "Project meeting".into(), ..TabMeta::default() },
        ];
        app.hidden = hidden.clone();
        let notes = hidden.iter().map(|meta| crate::grouping::Note {
            id: meta.id, title: meta.title.clone(),
        }).collect();
        app.grouping.suggestion = Some((crate::grouping::Suggestion {
            confidence: 0.9, group: "Project".into(),
            reason: "Keep planning with meetings.".into(), note_ids: vec![100, 101],
        }, notes));
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(!app.grouping.open);
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.job.text == "Keep planning with meetings.")));
        click(&ctx, &mut app, &mut frame, label_center(&output, "\u{1f4a1} Idea"));
        assert!(app.grouping.open);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Keep planning with meetings.");
        click(&ctx, &mut app, &mut frame, label_center(&output, "Dismiss"));
        assert!(app.grouping.suggestion.is_none());
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert_eq!(app.hidden, hidden);
        assert_eq!(app.tabs.len(), 1);
        assert!(app.ai.is_none());
    }

    #[test]
    fn internet_search_setting_is_opt_in_and_does_not_start_ai() {
        let (ctx, mut app, mut frame) = headless_app();
        app.settings_open = true;
        app.tabs[0].text = "Keep my draft".into();
        assert!(!app.ai_internet_search);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let checkbox = scroll_to_label(&ctx, &mut app, &mut frame, "Allow AI internet search");
        click(&ctx, &mut app, &mut frame, checkbox);
        assert!(app.ai_internet_search);
        assert!(app.persist_due.is_some());
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert!(app.ai.is_none());
        assert!(matches!(app.ai_state, AiState::Off));
        let checkbox = scroll_to_label(&ctx, &mut app, &mut frame, "Allow AI internet search");
        click(&ctx, &mut app, &mut frame, checkbox);
        assert!(!app.ai_internet_search);
    }

    #[test]
    fn autosave_settings_and_about_link_are_shown_and_remembered() {
        let (ctx, mut app, mut frame) = headless_app();
        app.settings_open = true;
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        scroll_to_label(&ctx, &mut app, &mut frame, "Interval (seconds)");
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Autosave"));
        assert!(!app.autosave.enabled);
        assert!(app.persist_due.is_some());
        scroll_to_label(&ctx, &mut app, &mut frame, &format!("About NoteVibe {}", env!("NOTEVIBE_BUILD_VERSION")));
        let settings = AutosaveSettings { enabled: false, seconds: 23 };
        let session: Session = serde_json::from_value(serde_json::json!({
            "autosave": settings,
            "ai_internet_search": true,
        })).unwrap();
        let restored = NoteVibe::new(
            &eframe::CreationContext::_new_kittest(ctx),
            LaunchOptions {
                files: Vec::new(),
                native_frame: false,
                startup_log: false,
                exit_after_first_frame: true,
                main_ms: None,
            },
            session,
        );
        assert_eq!(restored.autosave, settings);
        assert!(restored.ai_internet_search);
    }

    #[test]
    fn settings_shows_windows_default_app_action_without_changing_notes() {
        let (ctx, mut app, mut frame) = headless_app();
        app.settings_open = true;
        app.tabs[0].text = "Keep my draft".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        scroll_to_label(&ctx, &mut app, &mut frame, "Choose defaults in Windows");
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Default app");
        label_center(&output, "Choose defaults in Windows");
        assert_eq!(app.tabs[0].text, "Keep my draft");
        assert!(app.ai.is_none());
    }

    #[test]
    fn overflow_closes_active_note_and_keeps_an_editable_sheet() {
        let (ctx, mut app, mut frame) = headless_app();
        app.workflow = Workflow::WritingSheet;
        let first_id = app.tabs[0].meta.id;
        app.new_tab();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let more = app.more_anchor.center();
        click(&ctx, &mut app, &mut frame, more);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Save as...");
        click(&ctx, &mut app, &mut frame, label_center(&output, "Close note"));
        assert!(!app.more_open);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].meta.id, first_id);
        assert_eq!(app.active, 0);
        assert!(app.persist_due.is_some());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(ctx.memory(|m| m.has_focus(editor_id(first_id))));
        click(&ctx, &mut app, &mut frame, more);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Close note"));
        assert_eq!(app.tabs.len(), 1);
        assert_ne!(app.tabs[0].meta.id, first_id);
        assert!(app.tabs[0].text.is_empty());
        assert!(app.ai.is_none());
        let menu = app.file_anchor.center();
        click(&ctx, &mut app, &mut frame, menu);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Close note");
    }

    #[test]
    fn note_switcher_groups_previous_notes_and_loads_only_the_chosen_note() {
        let (ctx, mut app, mut frame) = headless_app();
        let path = std::env::temp_dir().join(format!("notevibe-switcher-{}.txt", std::process::id()));
        std::fs::write(&path, "Restored writing").unwrap();
        app.tabs.push(Tab::from_previous(TabMeta {
            id: 100,
            title: "Not loaded".into(),
            ..TabMeta::default()
        }));
        app.hidden.push(TabMeta { id: 101, path: Some(path.clone()), ..TabMeta::default() });
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let trigger = app.notes_anchor.center();
        click(&ctx, &mut app, &mut frame, trigger);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(app.notes_open);
        label_center(&output, "OPEN NOTES");
        label_center(&output, "PREVIOUS SESSION");
        label_center(&output, "\u{2713}  Untitled");
        label_center(&output, "\u{21ba}  Not loaded");
        assert!(!app.tabs[1].loaded);
        assert_eq!(app.hidden.len(), 1);
        assert!(app.ai.is_none());
        let chosen = format!("\u{21ba}  {}", path.file_name().unwrap().to_string_lossy());
        click(&ctx, &mut app, &mut frame, label_center(&output, &chosen));
        assert!(!app.notes_open);
        assert!(app.hidden.is_empty());
        assert_eq!(app.tabs[app.active].meta.id, 101);
        assert_eq!(app.tabs[app.active].text, "Restored writing");
        assert!(!app.tabs.iter().find(|t| t.meta.id == 100).unwrap().loaded);
        assert_eq!(app.tabs.len(), 2); // the pristine startup note is replaced
        click(&ctx, &mut app, &mut frame, trigger);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, &format!("\u{2713}  {}", path.file_name().unwrap().to_string_lossy()));
        assert!(app.ai.is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn compact_header_new_switching_and_menu_dismissal_preserve_editing() {
        for workflow in [Workflow::WritingSheet, Workflow::RevisionBench] {
            let (ctx, mut app, mut frame) = headless_app();
            app.workflow = workflow;
            app.tabs[0].text = "My draft".into();
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            label_center(&output, "NoteVibe");
            label_center(&output, "My draft");
            assert!(app.file_anchor.right() < app.notes_anchor.left());
            assert!(app.notes_anchor.width() >= 50.0, "notes {:?}, new {:?}", app.notes_anchor, app.new_anchor);
            assert!(app.notes_anchor.right() < app.new_anchor.left());
            assert!(app.new_anchor.right() < app.appearance_anchor.left());
            assert!(app.appearance_anchor.right() < app.more_anchor.left());
            assert!(app.more_anchor.right() < 480.0 - WINDOW_BUTTON_W * 3.0);
            let new = app.new_anchor.center();
            click(&ctx, &mut app, &mut frame, new);
            assert_eq!(app.tabs.len(), 2);
            assert!(app.tabs[app.active].text.is_empty());
            let notes = app.notes_anchor.center();
            click(&ctx, &mut app, &mut frame, notes);
            run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("Do not edit".into())]);
            assert!(app.tabs[app.active].text.is_empty());
            let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
            click(&ctx, &mut app, &mut frame, label_center(&output, "\u{2022}  My draft *"));
            assert_eq!(app.active, 0);
            assert!(!app.notes_open);
            click(&ctx, &mut app, &mut frame, notes);
            run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Key {
                key: Key::Escape, physical_key: None, pressed: true, repeat: false,
                modifiers: Modifiers::NONE,
            }]);
            assert!(!app.notes_open);
            assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
            let more = app.more_anchor.center();
            click(&ctx, &mut app, &mut frame, more);
            assert!(app.more_open);
            click(&ctx, &mut app, &mut frame, notes);
            assert!(app.notes_open);
            assert!(!app.more_open);
            click(&ctx, &mut app, &mut frame, pos2(200.0, 315.0));
            assert!(!app.notes_open);
            click(&ctx, &mut app, &mut frame, more);
            click(&ctx, &mut app, &mut frame, pos2(200.0, 315.0));
            assert!(!app.more_open);
            run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("!".into())]);
            assert!(app.tabs[0].text.contains('!'));
            assert!(app.ai.is_none());
        }
    }

    #[test]
    fn header_and_long_note_list_fit_minimum_and_normal_window_sizes() {
        for size in [vec2(480.0, 300.0), vec2(1060.0, 720.0)] {
            for native_frame in [false, true] {
                let (ctx, mut app, mut frame) = headless_app();
                app.native_frame = native_frame;
                app.tabs[0].meta.path = Some(PathBuf::from("a-very-long-document-name-that-must-not-overlap-the-header-controls.md"));
                app.tabs[0].saved_rev = Some(0);
                app.hidden = (100..150).map(|id| TabMeta {
                    id,
                    title: format!("Previous session note {id}"),
                    ..TabMeta::default()
                }).collect();
                run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                assert!(app.notes_anchor.width() >= 50.0, "notes {:?}, new {:?}", app.notes_anchor, app.new_anchor);
                assert!(app.notes_anchor.right() < app.new_anchor.left());
                if size.x > 560.0 {
                    let output = run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    label_center(&output, "+ New");
                }
                for (id, notes) in [("nv-note-switcher", true), ("nv-note-actions", false)] {
                    app.notes_open = notes;
                    app.more_open = !notes;
                    for _ in 0..3 {
                        run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    }
                    let popup = ctx.memory(|m| m.area_rect(Id::unique(id))).unwrap();
                    assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(popup),
                        "{id} {popup:?} does not fit {size:?}");
                }
                assert_eq!(app.hidden.len(), 50);
                assert!(app.ai.is_none());
            }
        }
    }

    #[test]
    fn autosave_obeys_deadline_toggle_and_interval_and_preserves_encoding() {
        let before = Instant::now();
        let (ctx, mut app, _) = headless_app();
        let after = Instant::now();
        assert!(app.autosave_due >= before + Duration::from_secs(5));
        assert!(app.autosave_due <= after + Duration::from_secs(5));
        let path = std::env::temp_dir().join(format!(
            "notevibe-autosave-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::write(&path, b"Original").unwrap();
        app.tabs[0] = Tab::from_file(1, path.clone(), doc::Loaded {
            text: "Original".into(),
            encoding: textio::Encoding::Utf16Le,
            crlf: true,
        });
        app.tabs[0].text = "Changed\nnote".into();
        app.tabs[0].rev += 1;
        let draft_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
        let mut untitled = Tab::new_untitled(draft_id);
        untitled.text = "Untitled draft".into();
        untitled.rev += 1;
        untitled.sync_backup().unwrap();
        app.tabs.push(untitled);
        let mut unloaded = Tab::from_previous(TabMeta { id: 3, path: Some(path.clone()), has_backup: true, ..TabMeta::default() });
        unloaded.text = "Must not overwrite the file".into();
        app.tabs.push(unloaded);
        let due = app.autosave_due;
        app.autosave_if_due(&ctx, due - Duration::from_millis(1));
        assert_eq!(std::fs::read(&path).unwrap(), b"Original");
        assert_eq!(app.tabs[1].save_state(), SaveState::Unsaved);
        app.autosave.enabled = false;
        app.autosave_if_due(&ctx, due);
        assert_eq!(std::fs::read(&path).unwrap(), b"Original");
        assert_eq!(app.tabs[1].save_state(), SaveState::Unsaved);
        app.autosave.enabled = true;
        app.autosave.seconds = 11;
        app.autosave_if_due(&ctx, due);
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(saved, textio::encode("Changed\nnote", textio::Encoding::Utf16Le, true));
        assert!(!app.tabs[0].is_dirty());
        assert!(app.tabs[1].is_dirty());
        assert!(app.tabs[1].meta.path.is_none());
        assert_eq!(app.tabs[1].save_state(), SaveState::SavedUnnamed);
        assert_eq!(doc::load_content(&app.tabs[1].meta).unwrap().text, "Untitled draft");
        assert!(!app.tabs[2].loaded);
        assert_eq!(app.autosave_due, due + Duration::from_secs(11));
        app.tabs[0].text = "Next edit".into();
        app.tabs[0].rev += 1;
        app.tabs[1].text.push_str(" edited");
        app.tabs[1].rev += 1;
        assert_eq!(app.tabs[1].save_state(), SaveState::Unsaved);
        app.autosave_if_due(&ctx, due + Duration::from_secs(10));
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert_eq!(app.tabs[1].save_state(), SaveState::Unsaved);
        app.autosave_if_due(&ctx, due + Duration::from_secs(11));
        assert!(!app.tabs[0].is_dirty());
        assert_eq!(app.tabs[1].save_state(), SaveState::SavedUnnamed);
        assert_eq!(doc::load_content(&app.tabs[1].meta).unwrap().text, "Untitled draft edited");
        doc::delete_backup(draft_id);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_autosave_keeps_note_dirty_and_reports_error() {
        let (ctx, mut app, _) = headless_app();
        app.tabs[0].meta.path = Some(std::env::temp_dir());
        app.tabs[0].text = "Keep this draft".into();
        app.tabs[0].rev += 1;
        app.autosave_if_due(&ctx, app.autosave_due);
        assert!(app.tabs[0].is_dirty());
        assert_eq!(app.tabs[0].text, "Keep this draft");
        let status = app.status.as_ref().unwrap();
        assert!(status.error);
        assert!(status.text.starts_with("Could not save "));
    }

    #[test]
    fn failed_unnamed_autosave_does_not_show_a_saved_draft() {
        let (ctx, mut app, _) = headless_app();
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
        let blocked_backup = doc::data_dir().join("tabs").join(format!("{id}.txt"));
        std::fs::create_dir_all(&blocked_backup).unwrap();
        app.tabs[0] = Tab::new_untitled(id);
        app.tabs[0].text = "Keep this unnamed draft".into();
        app.tabs[0].rev += 1;
        app.autosave_if_due(&ctx, app.autosave_due);
        assert_eq!(app.tabs[0].save_state(), SaveState::Unsaved);
        assert_eq!(app.tabs[0].saved_rev, None);
        assert!(!app.tabs[0].meta.has_backup);
        let status = app.status.as_ref().unwrap();
        assert!(status.error);
        assert!(status.text.starts_with("Could not save unnamed draft "));
        std::fs::remove_dir(blocked_backup).unwrap();
    }

    #[test]
    fn revision_pane_streams_then_accepts_without_changing_original_early() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Original".into();
        app.op = Some(AiOp {
            id: 1,
            tab_id: app.tabs[0].meta.id,
            action: Action::Formal,
            range: 0..8,
            original: "Original".into(),
            text: String::new(),
            done: false,
        });
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "AI suggestion");
        label_center(&output, "Copilot is writing\u{2026}");
        click(&ctx, &mut app, &mut frame, label_center(&output, "Accept"));
        assert_eq!(app.tabs[0].text, "Original");
        assert!(app.op.is_some());
        let op = app.op.as_mut().unwrap();
        op.text = "Revised".into();
        op.done = true;
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Revised");
        assert_eq!(app.tabs[0].text, "Original");
        click(&ctx, &mut app, &mut frame, label_center(&output, "Accept"));
        assert_eq!(app.tabs[0].text, "Revised");
        assert!(app.op.is_none());
        assert_eq!(app.tabs[0].ai_undo.as_ref().unwrap().before, "Original");
    }

    #[test]
    fn review_follows_active_tab_and_switching_workflows_preserves_suggestion() {
        let (ctx, mut app, mut frame) = headless_app();
        let tab_id = app.tabs[0].meta.id;
        app.tabs[0].text = "Original".into();
        app.op = Some(AiOp {
            id: 1,
            tab_id,
            action: Action::Formal,
            range: 0..8,
            original: "Original".into(),
            text: "Revised".into(),
            done: true,
        });
        assert!(app.review_in_pane());
        app.new_tab();
        assert!(!app.review_in_pane());
        app.activate(0);
        app.workflow = Workflow::WritingSheet;
        assert!(!app.review_in_pane());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "Formal \u{00b7} Copilot");
        app.workflow = Workflow::RevisionBench;
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        label_center(&output, "AI suggestion");
        click(&ctx, &mut app, &mut frame, label_center(&output, "Reject"));
        assert_eq!(app.tabs[0].text, "Original");
        assert!(app.op.is_none());
    }

    #[test]
    fn companion_straddles_status_seam_and_stays_clear_of_resize_edges() {
        let bar = Rect::from_min_size(pos2(0.0, 328.0), vec2(480.0, STATUS_H));
        let hit = companion_rect(bar);
        assert!(hit.top() < bar.top());
        assert!(hit.bottom() > bar.top());
        assert!(hit.right() < bar.right() - RESIZE_EDGE);
        assert!(hit.bottom() < bar.bottom() - RESIZE_EDGE / 2.0);
        assert_eq!(hit.size(), vec2(COMPANION_HIT, COMPANION_HIT));
    }

    #[test]
    fn hub_keeps_prompt_focus_and_does_not_start_copilot() {
        let (ctx, mut app, mut frame) = headless_app();
        app.tabs[0].text = "Keep this note".into();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        app.toggle_hub();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Text("Summarize".into())]);
        assert_eq!(app.hub_prompt, "Summarize");
        assert_eq!(app.tabs[0].text, "Keep this note");
        assert!(ctx.memory(|m| m.has_focus(Id::unique("nv-hub-prompt"))));
        assert!(app.ai.is_none());
        assert!(matches!(app.ai_state, AiState::Off));

        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!app.hub_open);
        assert!(ctx.memory(|m| m.has_focus(editor_id(app.tabs[0].meta.id))));
    }

    #[test]
    fn accepting_generated_text_in_empty_note_can_be_undone() {
        let (ctx, mut app, _) = headless_app();
        let tab_id = app.tabs[0].meta.id;
        app.op = Some(AiOp {
            id: 1,
            tab_id,
            action: Action::Ask("Write a greeting".into()),
            range: 0..0,
            original: String::new(),
            text: "Hello!".into(),
            done: true,
        });
        app.accept_ai(&ctx);
        assert_eq!(app.tabs[0].text, "Hello!");
        assert_eq!(app.tabs[0].ai_undo.as_ref().unwrap().before, "");
        assert!(app.tabs[0].is_dirty());
    }

    #[test]
    fn theme_click_toggles_resolved_system_appearance_without_loading_ai() {
        let (ctx, mut app, mut frame) = headless_app();
        app.appearance = Appearance::System;
        ctx.set_theme(egui::Theme::Light);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let button = app.appearance_anchor.center();
        click(&ctx, &mut app, &mut frame, button);
        assert_eq!(app.appearance, Appearance::Dark);
        assert!(app.persist_due.is_some());
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        assert!(theme::palette(&ctx).background.r() < 40);
        click(&ctx, &mut app, &mut frame, button);
        assert_eq!(app.appearance, Appearance::Light);
        app.appearance = Appearance::System;
        ctx.set_theme(egui::Theme::Dark);
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, button);
        assert_eq!(app.appearance, Appearance::Light);
        assert!(app.tabs[0].text.is_empty());
        assert!(app.ai.is_none());
        assert!(!app.file_open);
        assert!(!app.hub_open);
    }

    #[test]
    fn main_menu_is_compact_and_aligned_in_every_style_and_window_size() {
        for design in DesignStyle::ALL {
            for appearance in [Appearance::Light, Appearance::Dark] {
                for width in [360.0, 960.0] {
                    let (ctx, mut app, mut frame) = headless_app();
                    app.design_style = design;
                    theme::install(&ctx, appearance, design);
                    let size = vec2(width, 480.0);
                    run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    app.file_open = true;
                    run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    let output = run_frame_sized(&ctx, &mut app, &mut frame, Vec::new(), size);
                    let mut left = None;
                    for label in ["New", "Open...", "Save", "Save as...", "Close note", "Edit", "Help", "Settings"] {
                        let text = output.shapes.iter().find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                            _ => None,
                        }).unwrap_or_else(|| panic!("Missing menu row: {label}"));
                        let x = text.pos.x;
                        assert!((x - *left.get_or_insert(x)).abs() < 1.0, "Misaligned {label}");
                        assert!(text.pos.y + text.galley.size().y < 360.0);
                    }
                    for shortcut in ["Ctrl+N", "Ctrl+O", "Ctrl+S", "Ctrl+Shift+S", "Ctrl+W"] {
                        let center = label_center(&output, shortcut);
                        assert!(center.x < 260.0, "Menu grew with the window: {center:?}");
                    }
                    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                        egui::Shape::Text(text) if matches!(text.galley.job.text.as_str(),
                            "Check for updates" | "GitHub releases" | "Undo")
                    )));
                }
            }
        }
    }

    #[test]
    fn help_release_link_opens_browser_and_closes_main_menu() {
        let (ctx, mut app, mut frame) = headless_app();
        run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let menu = app.file_anchor.center();
        click(&ctx, &mut app, &mut frame, menu);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        click(&ctx, &mut app, &mut frame, label_center(&output, "Help"));
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        let pos = label_center(&output, "GitHub releases");
        for pressed in [true, false] {
            let output = run_frame(&ctx, &mut app, &mut frame, vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
            if pressed {
                assert!(app.file_open, "Submenu clicks must not dismiss the parent early");
            } else {
                assert!(output.platform_output.commands.iter().any(|command| {
                    matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == updates::RELEASES_URL)
                }));
                assert!(!app.file_open);
            }
        }
        assert!(app.update_worker.is_none());
        assert!(app.ai.is_none());
    }

    #[test]
    fn larger_badge_opens_ai_and_hamburger_opens_file_commands() {
        let (ctx, mut app, mut frame) = headless_app();
        for _ in 0..4 {
            run_frame(&ctx, &mut app, &mut frame, Vec::new());
        }
        let badge = app.hub_anchor.center();
        assert_eq!(app.hub_anchor.size(), vec2(80.0, 80.0));
        click(&ctx, &mut app, &mut frame, badge);
        assert!(app.hub_open);
        let menu = app.file_anchor.center();
        click(&ctx, &mut app, &mut frame, menu);
        assert!(app.file_open);
        assert!(!app.hub_open);
        let output = run_frame(&ctx, &mut app, &mut frame, Vec::new());
        for label in ["Open...", "Save", "Save as...", "Close note"] {
            label_center(&output, label);
        }
        click(&ctx, &mut app, &mut frame, label_center(&output, "New"));
        assert_eq!(app.tabs.len(), 2);
        assert!(!app.file_open);
        click(&ctx, &mut app, &mut frame, menu);
        run_frame(&ctx, &mut app, &mut frame, vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!app.file_open);
        click(&ctx, &mut app, &mut frame, menu);
        click(&ctx, &mut app, &mut frame, pos2(400.0, 280.0));
        assert!(!app.file_open);
        assert!(app.ai.is_none());
    }
}
