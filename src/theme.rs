//! Swiss style: pure white, black text, one red accent and Segoe UI loaded straight from the
//! Windows font folder (memory-mapped, so nothing is copied at startup).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
    TextStyle,
};

pub const ACCENT: Color32 = Color32::from_rgb(0xE6, 0x33, 0x22);
pub const INK: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const SOFT: Color32 = Color32::from_rgb(0x5E, 0x5E, 0x5E);
pub const MUTED: Color32 = Color32::from_rgb(0x8C, 0x8C, 0x8C);
pub const FAINT: Color32 = Color32::from_rgb(0xB4, 0xB4, 0xB4);
pub const QUOTE: Color32 = Color32::from_rgb(0x55, 0x55, 0x55);
pub const HAIRLINE: Color32 = Color32::from_rgb(0xE6, 0xE6, 0xE6);
pub const HOVER: Color32 = Color32::from_rgb(0xF1, 0xF1, 0xF1);
pub const SELECTION: Color32 = Color32::from_rgb(0xFB, 0xD5, 0xD0);
pub const CODE_BG: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF4);
pub const WHITE: Color32 = Color32::WHITE;

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn italic() -> FontFamily {
    FontFamily::Name("italic".into())
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.style_mut_of(egui::Theme::Light, apply_style);
}

fn apply_style(style: &mut egui::Style) {
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.5)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Heading, FontId::proportional(18.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(0.0, 0.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.interaction.tooltip_delay = 0.3;
    style.animation_time = 0.08;

    let visuals = &mut style.visuals;
    visuals.panel_fill = WHITE;
    visuals.window_fill = WHITE;
    visuals.extreme_bg_color = WHITE;
    visuals.faint_bg_color = HOVER;
    visuals.window_stroke = Stroke::new(1.0, INK);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.window_corner_radius = CornerRadius::same(2);
    visuals.menu_corner_radius = CornerRadius::same(2);
    visuals.selection.bg_fill = SELECTION;
    visuals.selection.stroke = Stroke::new(1.0, INK);
    visuals.text_cursor.stroke = Stroke::new(1.5, INK);
    visuals.text_cursor.blink = false;
    visuals.hyperlink_color = ACCENT;
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.fg_stroke.color = INK;
    }
}

fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts")
}

/// Memory-map a system font: no copy, and pages load lazily when glyphs are first needed.
fn map_font(dir: &Path, candidates: &[&str]) -> Option<FontData> {
    candidates.iter().find_map(|name| {
        let file = std::fs::File::open(dir.join(name)).ok()?;
        // SAFETY: fonts in the Windows font folder are not modified while they are in use.
        let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
        Some(FontData::from_blob(Arc::new(map), 0))
    })
}

pub fn font_definitions() -> FontDefinitions {
    let dir = fonts_dir();
    let mut defs = FontDefinitions::empty();
    let faces: [(&str, &[&str]); 6] = [
        ("regular", &["segoeui.ttf", "arial.ttf", "tahoma.ttf"]),
        ("semibold", &["seguisb.ttf"]),
        ("bold", &["segoeuib.ttf", "arialbd.ttf", "tahomabd.ttf"]),
        ("italic", &["segoeuii.ttf", "ariali.ttf"]),
        ("mono", &["consola.ttf", "cour.ttf"]),
        ("symbol", &["seguisym.ttf"]),
    ];
    for (key, files) in faces {
        if let Some(data) = map_font(&dir, files) {
            defs.font_data.insert(key.to_owned(), Arc::new(data));
        }
    }
    let chain = |preferred: &[&str]| -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for name in preferred.iter().chain(&["regular", "symbol"]) {
            if defs.font_data.contains_key(*name) && !names.iter().any(|n| n.as_str() == *name) {
                names.push((*name).to_owned());
            }
        }
        names
    };
    let families = [
        (FontFamily::Proportional, chain(&["regular"])),
        (FontFamily::Monospace, chain(&["mono"])),
        (semibold(), chain(&["semibold", "bold"])),
        (bold(), chain(&["bold"])),
        (italic(), chain(&["italic"])),
    ];
    defs.families.extend(families);
    defs
}

/// A 32×32 red square with a white "N", generated in code (no image decoding at startup).
pub fn app_icon() -> egui::IconData {
    const SIZE: usize = 32;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for (i, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let x = (i % SIZE) as f32 + 0.5;
        let y = (i / SIZE) as f32 + 0.5;
        if !((2.0..30.0).contains(&x) && (2.0..30.0).contains(&y)) {
            continue;
        }
        let band = (8.0..24.0).contains(&y);
        let stem = (9.0..12.5).contains(&x) || (19.5..23.0).contains(&x);
        let diagonal = (x - (10.75 + (y - 8.0) * 0.6)).abs() < 1.8;
        let color = if band && (stem || diagonal) {
            [255, 255, 255, 255]
        } else {
            [0xE6, 0x33, 0x22, 255]
        };
        pixel.copy_from_slice(&color);
    }
    egui::IconData {
        rgba,
        width: 32,
        height: 32,
    }
}
