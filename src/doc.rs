//! Tabs and the persisted session: a tiny index (`session.json`) plus the text of unsaved
//! tabs (`tabs\<id>.txt`), both under `%APPDATA%\NoteVibe`.

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::markdown::{Detector, Folds};
use crate::textio::{self, Encoding};
use crate::theme::{Appearance, DesignStyle};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workflow {
    WritingSheet,
    #[default]
    RevisionBench,
}

impl Workflow {
    pub fn label(self) -> &'static str {
        match self {
            Self::WritingSheet => "Writing Sheet",
            Self::RevisionBench => "Revision Bench",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Plain,
    Markdown,
}

/// What the session remembers about a tab (never the text itself).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabMeta {
    pub id: u64,
    pub title: String,
    pub path: Option<PathBuf>,
    pub mode: Mode,
    /// Markdown mode was switched on by detection rather than by the user or a `.md` file.
    pub md_auto: bool,
    /// The user reverted detected Markdown, so detection stays off for this tab.
    pub md_dismissed: bool,
    /// Unsaved text is stored in `tabs\<id>.txt`.
    pub has_backup: bool,
    pub encoding: Encoding,
    pub crlf: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutosaveSettings {
    pub enabled: bool,
    pub seconds: u32,
}

impl Default for AutosaveSettings {
    fn default() -> Self {
        Self { enabled: true, seconds: 5 }
    }
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub version: u32,
    pub next_id: u64,
    pub last_active: Option<u64>,
    pub translate_to: Option<String>,
    pub window_size: Option<[f32; 2]>,
    pub maximized: bool,
    pub appearance: Appearance,
    pub workflow: Workflow,
    pub design_style: DesignStyle,
    pub autosave: AutosaveSettings,
    pub ai_internet_search: bool,
    pub ai_grouping_suggestions: bool,
    pub ai_proactive: bool,
    pub show_line_numbers: bool,
    pub text_size: Option<f32>,
    pub tabs: Vec<TabMeta>,
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("NOTEVIBE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    std::env::var_os("APPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("NoteVibe")
}

pub fn local_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("NoteVibe")
}

fn session_path() -> PathBuf {
    data_dir().join("session.json")
}

fn backup_path(id: u64) -> PathBuf {
    data_dir().join("tabs").join(format!("{id}.txt"))
}

pub fn load_session() -> Session {
    std::fs::read(session_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_session(session: &Session) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(session).map_err(std::io::Error::other)?;
    write_atomic(&session_path(), &bytes)
}

/// Write via a temporary file and rename, so a crash never leaves a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".nvtmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Save a user file, falling back to a direct write when the folder doesn't allow renames.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic(path, bytes).or_else(|_| std::fs::write(path, bytes))
}

pub fn write_backup(id: u64, text: &str) -> std::io::Result<()> {
    write_atomic(&backup_path(id), text.as_bytes())
}

pub fn delete_backup(id: u64) {
    let _ = std::fs::remove_file(backup_path(id));
}

/// Text loaded for a tab, with the details needed to save it back faithfully.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub text: String,
    pub encoding: Encoding,
    pub crlf: bool,
}

pub fn read_file(path: &Path) -> Result<Loaded, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    let decoded = textio::decode(&bytes);
    Ok(Loaded {
        text: decoded.text,
        encoding: decoded.encoding,
        crlf: decoded.crlf,
    })
}

/// Read a tab's text: the unsaved backup if there is one, otherwise its file.
pub fn load_content(meta: &TabMeta) -> Result<Loaded, String> {
    if meta.has_backup {
        return std::fs::read_to_string(backup_path(meta.id))
            .map(|text| Loaded {
                text,
                encoding: meta.encoding,
                crlf: meta.crlf,
            })
            .map_err(|e| format!("Could not restore \u{201c}{}\u{201d}: {e}", meta.title));
    }
    match &meta.path {
        Some(path) => read_file(path),
        None => Ok(Loaded {
            crlf: meta.crlf,
            ..Loaded::default()
        }),
    }
}

pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

/// Everything needed to undo an accepted AI edit in one step.
pub struct AiUndo {
    pub before: String,
    pub before_range: Range<usize>,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Unsaved,
    SavedUnnamed,
}

impl SaveState {
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Saved => "No unsaved changes",
            Self::Unsaved => "Unsaved changes",
            Self::SavedUnnamed => "Saved as an unnamed draft\nUse Save to choose a filename",
        }
    }
}

pub struct Tab {
    pub meta: TabMeta,
    pub text: String,
    /// The text is in memory (previous-session tabs load lazily when first opened).
    pub loaded: bool,
    /// Restored from the previous session rather than created in this run.
    pub from_previous: bool,
    /// Bumped on every edit.
    pub rev: u64,
    /// The revision saved to a named file or autosaved as an unnamed draft.
    pub saved_rev: Option<u64>,
    /// The revision currently stored in the backup file, if any.
    pub backup_rev: Option<u64>,
    pub detector: Detector,
    pub folds: Folds,
    pub ai_undo: Option<AiUndo>,
}

impl Tab {
    fn with_meta(meta: TabMeta, loaded: bool, from_previous: bool) -> Self {
        Self {
            meta,
            text: String::new(),
            loaded,
            from_previous,
            rev: 0,
            saved_rev: None,
            backup_rev: None,
            detector: Detector::default(),
            folds: Folds::default(),
            ai_undo: None,
        }
    }

    pub fn new_untitled(id: u64) -> Self {
        let meta = TabMeta {
            id,
            crlf: true,
            ..TabMeta::default()
        };
        Self::with_meta(meta, true, false)
    }

    pub fn from_previous(meta: TabMeta) -> Self {
        Self::with_meta(meta, false, true)
    }

    pub fn from_file(id: u64, path: PathBuf, loaded: Loaded) -> Self {
        let mode = if is_markdown_path(&path) {
            Mode::Markdown
        } else {
            Mode::Plain
        };
        let meta = TabMeta {
            id,
            path: Some(path),
            mode,
            ..TabMeta::default()
        };
        let mut tab = Self::with_meta(meta, false, false);
        tab.apply_loaded(loaded);
        tab
    }

    pub fn apply_loaded(&mut self, loaded: Loaded) {
        self.folds.clear();
        self.text = loaded.text;
        self.meta.encoding = loaded.encoding;
        self.meta.crlf = loaded.crlf;
        self.loaded = true;
        self.rev = 0;
        self.saved_rev = if self.meta.path.is_none() {
            self.meta.has_backup.then_some(0)
        } else {
            (!self.meta.has_backup).then_some(0)
        };
        self.backup_rev = self.meta.has_backup.then_some(0);
    }

    /// An empty, never-saved tab that can be replaced or closed without losing anything.
    pub fn is_pristine(&self) -> bool {
        self.loaded && self.meta.path.is_none() && !self.from_previous && self.text.is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        if !self.loaded {
            return self.meta.has_backup;
        }
        match self.meta.path {
            None => !self.text.is_empty(),
            Some(_) => self.saved_rev != Some(self.rev),
        }
    }

    pub fn save_state(&self) -> SaveState {
        if !self.is_dirty() {
            SaveState::Saved
        } else if self.loaded && self.meta.path.is_none()
            && self.meta.has_backup && self.backup_rev == Some(self.rev)
            && self.saved_rev == Some(self.rev)
        {
            SaveState::SavedUnnamed
        } else {
            SaveState::Unsaved
        }
    }

    pub fn title(&self) -> String {
        if let Some(name) = self.meta.path.as_deref().and_then(Path::file_name) {
            return name.to_string_lossy().into_owned();
        }
        let derived = if self.loaded {
            first_line_title(&self.text)
        } else {
            (!self.meta.title.is_empty()).then(|| self.meta.title.clone())
        };
        derived.unwrap_or_else(|| "Untitled".to_owned())
    }

    /// Keep the backup file in step with unsaved text (and remove it once saved).
    pub fn sync_backup(&mut self) -> std::io::Result<()> {
        if !self.loaded {
            return Ok(());
        }
        if self.is_dirty() {
            if !self.meta.has_backup || self.backup_rev != Some(self.rev) {
                write_backup(self.meta.id, &self.text)?;
                self.meta.has_backup = true;
                self.backup_rev = Some(self.rev);
            }
        } else if self.meta.has_backup {
            delete_backup(self.meta.id);
            self.meta.has_backup = false;
            self.backup_rev = None;
        }
        Ok(())
    }
}

/// A short tab title from the first non-empty line, without leading Markdown markers.
pub fn first_line_title(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let line = line
        .trim_start_matches(|c: char| matches!(c, '#' | '>' | '-' | '*' | '+') || c.is_whitespace());
    if line.is_empty() {
        return None;
    }
    const MAX: usize = 28;
    if line.chars().count() <= MAX {
        Some(line.to_owned())
    } else {
        let cut: String = line.chars().take(MAX - 1).collect();
        Some(format!("{}\u{2026}", cut.trim_end()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_round_trips_through_json() {
        let session = Session {
            version: 1,
            next_id: 9,
            last_active: Some(3),
            translate_to: Some("German".into()),
            window_size: Some([900.0, 600.0]),
            maximized: false,
            appearance: Appearance::Dark,
            workflow: Workflow::WritingSheet,
            design_style: DesignStyle::Mono,
            autosave: AutosaveSettings { enabled: false, seconds: 17 },
            ai_internet_search: true,
            ai_grouping_suggestions: true,
            ai_proactive: true,
            show_line_numbers: true,
            text_size: Some(20.0),
            tabs: vec![TabMeta {
                id: 3,
                title: "release notes".into(),
                path: Some(PathBuf::from(r"C:\notes\release.md")),
                mode: Mode::Markdown,
                has_backup: true,
                crlf: true,
                ..TabMeta::default()
            }],
        };
        let json = serde_json::to_vec(&session).unwrap();
        let back: Session = serde_json::from_slice(&json).unwrap();
        assert_eq!(back, session);
        let partial: Session = serde_json::from_str(r#"{"tabs":[{"id":1}]}"#).unwrap();
        assert_eq!(partial.tabs[0].id, 1);
        assert_eq!(partial.tabs[0].mode, Mode::Plain);
        assert_eq!(partial.appearance, Appearance::System);
        assert_eq!(partial.workflow, Workflow::RevisionBench);
        assert_eq!(partial.design_style, DesignStyle::Paper);
        assert_eq!(partial.autosave, AutosaveSettings::default());
        assert!(!partial.ai_internet_search);
        assert!(!partial.ai_grouping_suggestions);
        assert!(!partial.ai_proactive);
        assert!(!partial.show_line_numbers);
    }

    #[test]
    fn titles_come_from_the_first_line() {
        assert_eq!(first_line_title("\n  # Release 1.2\n- item"), Some("Release 1.2".into()));
        assert_eq!(first_line_title("   \n\n"), None);
        let long = "a".repeat(60);
        let title = first_line_title(&long).unwrap();
        assert_eq!(title.chars().count(), 28);
        assert!(title.ends_with('\u{2026}'));
    }

    #[test]
    fn dirty_tracking() {
        let mut tab = Tab::new_untitled(1);
        assert!(tab.is_pristine());
        assert!(!tab.is_dirty());
        tab.text.push_str("hello");
        assert!(tab.is_dirty());
        let file = Tab::from_file(2, PathBuf::from("a.md"), Loaded::default());
        assert_eq!(file.meta.mode, Mode::Markdown);
        assert!(!file.is_dirty());
    }

    #[test]
    fn save_state_distinguishes_recovery_from_autosaved_unnamed_drafts() {
        let mut tab = Tab::new_untitled(1);
        assert_eq!(tab.save_state(), SaveState::Saved);
        tab.text = "Draft".into();
        tab.rev += 1;
        assert_eq!(tab.save_state(), SaveState::Unsaved);
        tab.meta.has_backup = true;
        tab.backup_rev = Some(tab.rev);
        assert_eq!(tab.save_state(), SaveState::Unsaved);
        tab.saved_rev = Some(tab.rev);
        assert_eq!(tab.save_state(), SaveState::SavedUnnamed);
        assert!(tab.is_dirty());
        tab.rev += 1;
        assert_eq!(tab.save_state(), SaveState::Unsaved);

        let mut restored = Tab::from_previous(tab.meta.clone());
        restored.apply_loaded(Loaded { text: "Draft".into(), ..Loaded::default() });
        assert_eq!(restored.save_state(), SaveState::SavedUnnamed);
        restored.meta.path = Some(PathBuf::from("note.txt"));
        restored.saved_rev = None;
        assert_eq!(restored.save_state(), SaveState::Unsaved);
        restored.saved_rev = Some(restored.rev);
        assert_eq!(restored.save_state(), SaveState::Saved);
    }
}
