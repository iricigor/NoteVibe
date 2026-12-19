//! Swiss style: light and dark palettes, one red accent and Segoe UI loaded straight from the
//! Windows font folder (memory-mapped, so nothing is copied at startup).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
    TextStyle,
};
use serde::{Deserialize, Serialize};

pub const ACCENT: Color32 = Color32::from_rgb(0xE6, 0x33, 0x22);
pub const WHITE: Color32 = Color32::WHITE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn apply(self, ctx: &egui::Context) {
        ctx.set_theme(match self {
            Self::System => egui::ThemePreference::System,
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
        });
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color32,
    pub title: Color32,
    pub ink: Color32,
    pub soft: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub quote: Color32,
    pub hairline: Color32,
    pub hover: Color32,
    pub selection: Color32,
    pub code_bg: Color32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                background: Color32::from_rgb(0x19, 0x1B, 0x1E),
                title: Color32::from_rgb(0x22, 0x25, 0x2A),
                ink: Color32::from_rgb(0xEF, 0xF0, 0xF2),
                soft: Color32::from_rgb(0xC0, 0xC3, 0xC9),
                muted: Color32::from_rgb(0xA1, 0xA6, 0xB0),
                faint: Color32::from_rgb(0x88, 0x8F, 0x99),
                quote: Color32::from_rgb(0xB2, 0xB7, 0xBF),
                hairline: Color32::from_rgb(0x37, 0x3B, 0x42),
                hover: Color32::from_rgb(0x30, 0x34, 0x3B),
                selection: Color32::from_rgb(0x65, 0x32, 0x30),
                code_bg: Color32::from_rgb(0x28, 0x2C, 0x32),
            }
        } else {
            Self {
                background: WHITE,
                title: Color32::from_rgb(0xF7, 0xF7, 0xF8),
                ink: Color32::from_rgb(0x12, 0x12, 0x12),
                soft: Color32::from_rgb(0x5E, 0x5E, 0x5E),
                muted: Color32::from_rgb(0x70, 0x70, 0x70),
                faint: Color32::from_rgb(0x8C, 0x8C, 0x8C),
                quote: Color32::from_rgb(0x55, 0x55, 0x55),
                hairline: Color32::from_rgb(0xE6, 0xE6, 0xE6),
                hover: Color32::from_rgb(0xEA, 0xEB, 0xEE),
                selection: Color32::from_rgb(0xFB, 0xD5, 0xD0),
                code_bg: Color32::from_rgb(0xF4, 0xF4, 0xF4),
            }
        }
    }
}

pub fn palette(ctx: &egui::Context) -> Palette {
    Palette::new(ctx.theme() == egui::Theme::Dark)
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn italic() -> FontFamily {
    FontFamily::Name("italic".into())
}

pub fn install(ctx: &egui::Context, appearance: Appearance) {
    ctx.set_fonts(font_definitions());
    ctx.style_mut_of(egui::Theme::Light, apply_style);
    ctx.style_mut_of(egui::Theme::Dark, apply_style);
    appearance.apply(ctx);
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
    let colors = Palette::new(visuals.dark_mode);
    visuals.panel_fill = colors.background;
    visuals.window_fill = colors.background;
    visuals.extreme_bg_color = colors.background;
    visuals.faint_bg_color = colors.hover;
    visuals.window_stroke = Stroke::new(1.0, colors.hairline);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.window_corner_radius = CornerRadius::same(2);
    visuals.menu_corner_radius = CornerRadius::same(2);
    visuals.selection.bg_fill = colors.selection;
    visuals.selection.stroke = Stroke::new(1.0, colors.ink);
    visuals.text_cursor.stroke = Stroke::new(1.5, colors.ink);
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
        widget.fg_stroke.color = colors.ink;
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
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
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
        *pixel = color;
    }
    egui::IconData {
        rgba,
        width: 32,
        height: 32,
    }
}
