//! A code-drawn Copilot companion; no assets or AI runtime are loaded to display it.

use std::f32::consts::{PI, TAU};
use std::time::Duration;

use eframe::egui::{
    self, Color32, CursorIcon, Id, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke,
    Ui, WidgetInfo, vec2,
};

const REVEAL: f64 = 0.5;
const WAKE: f64 = 1.5;
const CLICK: f64 = 0.6;
const FRAME: Duration = Duration::from_millis(50);
const BODY: Color32 = Color32::from_rgb(0x28, 0x25, 0x34);
const LAVENDER: Color32 = Color32::from_rgb(0xA9, 0x92, 0xD4);
const PAPER: Color32 = Color32::from_rgb(0xF5, 0xEF, 0xFF);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdeaBadge {
    Lightbulb,
    Exclamation,
    Sparkle,
}

impl IdeaBadge {
    pub fn random() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.subsec_nanos());
        match seed % 3 {
            0 => Self::Lightbulb,
            1 => Self::Exclamation,
            _ => Self::Sparkle,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pose {
    Hidden,
    Static,
    Waiting(f32),
    Clicked(f32),
}

#[derive(Default)]
pub struct InkSprite {
    started_at: Option<f64>,
    edited: bool,
    awake_at: Option<f64>,
    clicked_at: Option<f64>,
    motion: Option<bool>,
}

impl InkSprite {
    pub fn edited(&mut self) {
        self.edited = true;
    }

    pub fn paint_idea(&mut self, ui: &Ui, rect: Rect, badge: IdeaBadge) {
        let motion = *self.motion.get_or_insert_with(animations_enabled);
        let now = ui.input(|i| i.time) as f32;
        let bounce = if motion { (now * 3.0).sin() } else { 0.0 };
        let center = rect.right_top() + vec2(-17.0, 18.0 - bounce * 2.0);
        let painter = ui.painter();
        let color = crate::theme::palette(ui.ctx()).accent;
        painter.circle_filled(center, 15.0, color);
        let ink = crate::theme::accent_text(ui.ctx());
        let stroke = Stroke::new(1.8, ink);
        match badge {
            IdeaBadge::Lightbulb => {
                let top = center - vec2(0.0, 3.0);
                painter.circle_stroke(top, 5.0, stroke);
                painter.line_segment([center + vec2(-3.0, 3.0), center + vec2(3.0, 3.0)], stroke);
                painter.line_segment([center + vec2(-2.0, 6.0), center + vec2(2.0, 6.0)], stroke);
                for direction in [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(0.0, -1.0)] {
                    painter.line_segment([top + direction * 8.0, top + direction * 10.0], stroke);
                }
            }
            IdeaBadge::Exclamation => {
                painter.line_segment([center - vec2(bounce, 7.0), center + vec2(bounce, 2.0)], stroke);
                painter.circle_filled(center + vec2(0.0, 6.0), 1.5, ink);
            }
            IdeaBadge::Sparkle => {
                let radius = 7.5 + bounce;
                painter.add(Shape::convex_polygon(
                    vec![center - vec2(0.0, radius), center + vec2(2.0, -2.0),
                        center + vec2(radius, 0.0), center + vec2(2.0, 2.0),
                        center + vec2(0.0, radius), center + vec2(-2.0, 2.0),
                        center - vec2(radius, 0.0), center + vec2(-2.0, -2.0)],
                    ink, Stroke::NONE,
                ));
            }
        }
        if motion {
            ui.ctx().request_repaint_after(FRAME);
        }
    }

    fn click(&mut self, now: f64) {
        self.awake_at.get_or_insert(now);
        self.clicked_at = Some(now);
    }

    fn pose(&mut self, now: f64) -> Pose {
        let started = *self.started_at.get_or_insert(now);
        if now - started < REVEAL {
            return Pose::Hidden;
        }
        if self.edited && now - started >= WAKE {
            self.awake_at.get_or_insert(now);
        }
        if let Some(clicked) = self.clicked_at
            && now - clicked < CLICK
        {
            return Pose::Clicked(((now - clicked) / CLICK) as f32);
        }
        match self.awake_at {
            Some(awake) => Pose::Waiting((now - awake) as f32),
            None => Pose::Static,
        }
    }

    pub fn visible(&mut self, ctx: &egui::Context) -> bool {
        let now = ctx.input(|i| i.time);
        if self.pose(now) == Pose::Hidden {
            let elapsed = now - self.started_at.unwrap_or(now);
            ctx.request_repaint_after(Duration::from_secs_f64((REVEAL - elapsed).max(0.0)));
            return false;
        }
        true
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect) -> Option<Response> {
        let now = ui.input(|i| i.time);
        let pose = self.pose(now);
        let elapsed = now - self.started_at.unwrap_or(now);
        if pose == Pose::Hidden {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(REVEAL - elapsed));
            return None;
        }
        let motion = *self.motion.get_or_insert_with(animations_enabled);
        let response = ui
            .interact(rect, Id::unique("nv-ai-mark"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "AI commands"));
        if response.clicked() {
            self.click(now);
        }
        let pose = self.pose(now);
        let mut painter = ui.painter().clone();
        if motion && elapsed < REVEAL + 0.18 {
            painter.multiply_opacity(((elapsed - REVEAL) / 0.18) as f32);
            ui.ctx().request_repaint_after(FRAME);
        }
        let attentive = response.hovered() || response.has_focus();
        let attention = if motion {
            ui.ctx().animate_bool_with_time(response.id.with("attention"), attentive, 0.15)
        } else if attentive {
            1.0
        } else {
            0.0
        };
        if response.has_focus() {
            painter.rect_stroke(
                rect.shrink(0.5),
                4.0,
                Stroke::new(1.0, LAVENDER),
                egui::StrokeKind::Inside,
            );
        }
        paint(&painter, rect.shrink(4.0), pose, motion, attention);
        match pose {
            Pose::Static if self.edited => {
                ui.ctx().request_repaint_after(Duration::from_secs_f64((WAKE - elapsed).max(0.0)));
            }
            Pose::Clicked(_) if motion => ui.ctx().request_repaint_after(FRAME),
            Pose::Clicked(_) => {
                let remaining = CLICK - (now - self.clicked_at.unwrap_or(now));
                ui.ctx().request_repaint_after(Duration::from_secs_f64(remaining.max(0.0)));
            }
            Pose::Waiting(age) if motion => {
                let cycle = age % 5.0;
                let delay = if !(1.2..4.8).contains(&cycle) {
                    FRAME
                } else {
                    Duration::from_secs_f32(4.8 - cycle)
                };
                ui.ctx().request_repaint_after(delay);
            }
            _ => {}
        }
        Some(response)
    }
}

fn animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    let mut enabled: i32 = 1;
    // SAFETY: this query writes one BOOL to a valid, aligned stack variable.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    if result == 0 {
        crate::startup::log(&format!(
            "reading Windows animation preference failed: {}",
            std::io::Error::last_os_error()
        ));
        return false;
    }
    enabled != 0
}

fn paint(painter: &Painter, rect: Rect, pose: Pose, motion: bool, attention: f32) {
    if pose == Pose::Hidden {
        return;
    }
    let (stretch, lift, eyes, rays) = match pose {
        Pose::Clicked(progress) if motion => {
            let bounce = (progress * PI).sin();
            (1.0 + bounce * 0.12, -bounce * 1.3, 1.15, bounce)
        }
        Pose::Waiting(age) if motion => {
            let entrance = (age / 0.4).min(1.0);
            let cycle = age % 5.0;
            let breath = if cycle < 1.2 { (cycle / 1.2 * TAU).sin() } else { 0.0 };
            let blink = if cycle >= 4.8 {
                1.0 - ((cycle - 4.9).abs() / 0.1).min(1.0)
            } else {
                0.0
            };
            (1.0 + breath * 0.018, 0.0, entrance * (1.0 - blink), 0.0)
        }
        Pose::Static => (1.0, 0.0, 0.0, 0.0),
        _ => (1.0, 0.0, 1.0, 0.0),
    };
    let eyes = eyes.max(attention * 1.15);
    let scale = rect.width().min(rect.height()) / 32.0;
    let point = |x: f32, y: f32| -> Pos2 {
        rect.center() + vec2((x - 16.0) / stretch, (y - 16.0) * stretch + lift) * scale
    };
    let stroke = |width, color| Stroke::new(width * scale, color);

    let curves = [
        [(16.0, 8.0), (22.0, 12.0), (26.0, 16.0), (26.0, 22.0)],
        [(26.0, 22.0), (26.0, 28.0), (22.0, 30.0), (16.0, 30.0)],
        [(16.0, 30.0), (10.0, 30.0), (6.0, 28.0), (6.0, 22.0)],
        [(6.0, 22.0), (6.0, 16.0), (10.0, 12.0), (16.0, 8.0)],
    ];
    let mut outline = Vec::with_capacity(40);
    for curve in curves {
        for step in 0..10 {
            let t = step as f32 / 10.0;
            let u = 1.0 - t;
            let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let (mut x, mut y) = (0.0, 0.0);
            for ((cx, cy), weight) in curve.into_iter().zip(weights) {
                x += cx * weight;
                y += cy * weight;
            }
            outline.push(point(x, y));
        }
    }
    let outline_stroke = if painter.ctx().theme() == egui::Theme::Dark {
        stroke(1.0, LAVENDER)
    } else {
        Stroke::NONE
    };
    painter.add(Shape::convex_polygon(outline, BODY, outline_stroke));
    painter.add(Shape::convex_polygon(
        vec![point(16.0, 1.0), point(20.0, 6.0), point(17.5, 10.0),
             point(14.5, 10.0), point(12.0, 6.0)],
        PAPER,
        stroke(1.3, BODY),
    ));
    painter.line_segment([point(16.0, 2.0), point(16.0, 9.0)], stroke(0.9, BODY));
    painter.circle_filled(point(16.0, 6.0), 0.8 * scale, BODY);
    painter.line_segment([point(10.0, 18.0), point(13.0, 14.5)], stroke(1.2, LAVENDER));
    for x in [12.0, 20.0] {
        if eyes < 0.15 {
            painter.add(Shape::line(
                vec![point(x - 1.6, 22.0), point(x, 22.8), point(x + 1.6, 22.0)],
                stroke(1.1, PAPER),
            ));
        } else {
            painter.add(egui::epaint::EllipseShape::filled(
                point(x, 22.0),
                vec2(2.1, 2.7 * eyes) * scale,
                PAPER,
            ));
            painter.add(egui::epaint::EllipseShape::filled(
                point(x + 0.6, 21.7),
                vec2(0.85, 1.5 * eyes) * scale,
                BODY,
            ));
        }
    }
    painter.add(Shape::line(
        vec![point(14.5, 26.0), point(16.0, 26.7), point(17.5, 26.0)],
        stroke(1.0, LAVENDER),
    ));
    if rays > 0.0 {
        for (a, b) in [
            ((24.0, 5.0), (25.5, 2.5)),
            ((26.0, 8.0), (29.0, 6.5)),
            ((27.0, 11.0), (30.0, 11.0)),
        ] {
            painter.line_segment(
                [point(a.0, a.1), point(b.0, b.1)],
                stroke(1.5, LAVENDER.gamma_multiply(rays)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_reserves_half_a_second_before_revealing_the_static_icon() {
        let mut sprite = InkSprite::default();
        assert_eq!(sprite.pose(10.0), Pose::Hidden);
        assert_eq!(sprite.pose(10.499), Pose::Hidden);
        assert_eq!(sprite.pose(10.5), Pose::Static);
        assert_eq!(sprite.pose(100.0), Pose::Static);
    }

    #[test]
    fn early_typing_still_waits_a_second_after_the_icon_appears() {
        let mut sprite = InkSprite::default();
        sprite.pose(0.0);
        sprite.edited();
        assert_eq!(sprite.pose(0.499), Pose::Hidden);
        assert_eq!(sprite.pose(0.5), Pose::Static);
        assert_eq!(sprite.pose(1.499), Pose::Static);
        assert_eq!(sprite.pose(1.5), Pose::Waiting(0.0));
    }

    #[test]
    fn late_typing_wakes_the_character_immediately_without_restarting_it() {
        let mut sprite = InkSprite::default();
        sprite.pose(0.0);
        assert_eq!(sprite.pose(30.0), Pose::Static);
        sprite.edited();
        assert_eq!(sprite.pose(30.0), Pose::Waiting(0.0));
        sprite.edited();
        assert_eq!(sprite.pose(31.0), Pose::Waiting(1.0));
    }

    #[test]
    fn clicking_overrides_the_typing_gate_and_returns_to_waiting() {
        let mut sprite = InkSprite::default();
        sprite.pose(0.0);
        assert_eq!(sprite.pose(0.5), Pose::Static);
        sprite.click(0.5);
        assert_eq!(sprite.pose(0.5), Pose::Clicked(0.0));
        assert_eq!(sprite.pose(0.8), Pose::Clicked(0.5));
        assert!(matches!(sprite.pose(1.11), Pose::Waiting(_)));
        sprite.click(2.0);
        assert_eq!(sprite.pose(2.0), Pose::Clicked(0.0));
        assert!(matches!(sprite.pose(2.61), Pose::Waiting(_)));
    }

    #[test]
    fn the_revealed_icon_is_clickable_before_typing() {
        let ctx = egui::Context::default();
        let mut sprite = InkSprite { motion: Some(false), ..Default::default() };
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(28.0, 26.0));
        let mut frame = |time, events| {
            let mut clicked = false;
            let input = egui::RawInput { time: Some(time), events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                if let Some(response) = sprite.show(ui, rect) {
                    clicked = response.clicked();
                }
            });
            output.textures_delta.clear();
            clicked
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(!frame(0.0, vec![]));
        assert!(!frame(0.2, vec![egui::Event::PointerMoved(rect.center()), button(true)]));
        assert!(!frame(0.3, vec![button(false)]));
        assert!(!frame(0.5, vec![]));
        assert!(!frame(0.6, vec![button(true)]));
        assert!(frame(0.7, vec![button(false)]));
        assert!(matches!(sprite.pose(0.7), Pose::Clicked(_)));
        assert!(!sprite.edited);
    }

    #[test]
    fn reduced_motion_poses_are_still_and_all_poses_tessellate() {
        fn shapes(pose: Pose, motion: bool, dark: bool, attention: f32) -> Vec<egui::epaint::ClippedShape> {
            let ctx = egui::Context::default();
            ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            let mut output = ctx.run_ui(Default::default(), |ui| {
                paint(
                    ui.painter(),
                    Rect::from_min_size(Pos2::ZERO, vec2(28.0, 26.0)),
                    pose,
                    motion,
                    attention,
                );
            });
            let primitives = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
            assert!(!primitives.is_empty());
            output.textures_delta.clear();
            output.shapes
        }
        for dark in [false, true] {
            assert_eq!(shapes(Pose::Waiting(0.0), false, dark, 0.0), shapes(Pose::Waiting(4.9), false, dark, 0.0));
            assert_eq!(shapes(Pose::Clicked(0.0), false, dark, 0.0), shapes(Pose::Clicked(0.5), false, dark, 0.0));
            assert_ne!(shapes(Pose::Static, false, dark, 0.0), shapes(Pose::Static, false, dark, 1.0));
            for pose in [Pose::Static, Pose::Waiting(0.2), Pose::Waiting(4.9), Pose::Clicked(0.5)] {
                for attention in [0.0, 0.5, 1.0] {
                    shapes(pose, true, dark, attention);
                }
            }
        }
    }

    #[test]
    fn hovering_opens_eyes_without_a_background_or_permanently_waking_the_sprite() {
        for motion in [false, true] {
            let ctx = egui::Context::default();
            let mut sprite = InkSprite { motion: Some(motion), ..Default::default() };
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(80.0, 80.0));
            let mut frame = |time, hovered| {
                let pos = if hovered { rect.center() } else { rect.max + vec2(20.0, 20.0) };
                let input = egui::RawInput {
                    time: Some(time),
                    events: vec![egui::Event::PointerMoved(pos)],
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    sprite.show(ui, rect);
                });
                output.textures_delta.clear();
                assert!(!output.shapes.iter().any(|shape| {
                    matches!(&shape.shape, Shape::Rect(r) if r.rect == rect && r.fill != Color32::TRANSPARENT)
                }));
                output.shapes.iter().filter(|shape| matches!(shape.shape, Shape::Ellipse(_))).count()
            };
            frame(0.0, false);
            assert_eq!(frame(0.5, false), 0);
            for step in 0..20 {
                frame(0.6 + step as f64 * 0.05, true);
            }
            assert_eq!(frame(1.6, true), 4);
            for step in 0..20 {
                frame(1.7 + step as f64 * 0.05, false);
            }
            assert_eq!(frame(2.7, false), 0);
            assert_eq!(sprite.pose(2.7), Pose::Static);
        }
    }
}
