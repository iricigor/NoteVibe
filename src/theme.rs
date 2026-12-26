//! Swiss, Paper, Nordic and Mono styles, with memory-mapped Windows fonts and no image assets.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
    TextStyle,
};
use serde::{Deserialize, Serialize};

pub const WHITE: Color32 = Color32::WHITE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesignStyle {
    Swiss,
    #[default]
    Paper,
    Nordic,
    Mono,
}

impl DesignStyle {
    pub const ALL: [Self; 4] = [Self::Swiss, Self::Paper, Self::Nordic, Self::Mono];

    pub fn label(self) -> &'static str {
        match self {
            Self::Swiss => "Swiss",
            Self::Paper => "Paper",
            Self::Nordic => "Nordic",
            Self::Mono => "Mono",
        }
    }

    pub fn corners(self) -> CornerRadius {
        CornerRadius::same(match self {
            Self::Swiss => 2,
            Self::Paper => 4,
            Self::Nordic => 8,
            Self::Mono => 3,
        })
    }
}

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
    pub review: Color32,
    pub accent: Color32,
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
    pub fn new(dark: bool, style: DesignStyle) -> Self {
        match (style, dark) {
            (DesignStyle::Swiss, true) => Self {
                background: Color32::from_rgb(0x19, 0x1B, 0x1E),
                title: Color32::from_rgb(0x22, 0x25, 0x2A),
                review: Color32::from_rgb(0x22, 0x25, 0x2A),
                accent: Color32::from_rgb(0xE6, 0x33, 0x22),
                ink: Color32::from_rgb(0xEF, 0xF0, 0xF2),
                soft: Color32::from_rgb(0xC0, 0xC3, 0xC9),
                muted: Color32::from_rgb(0xA1, 0xA6, 0xB0),
                faint: Color32::from_rgb(0x88, 0x8F, 0x99),
                quote: Color32::from_rgb(0xB2, 0xB7, 0xBF),
                hairline: Color32::from_rgb(0x37, 0x3B, 0x42),
                hover: Color32::from_rgb(0x30, 0x34, 0x3B),
                selection: Color32::from_rgb(0x65, 0x32, 0x30),
                code_bg: Color32::from_rgb(0x28, 0x2C, 0x32),
            },
            (DesignStyle::Swiss, false) => Self {
                background: WHITE,
                title: WHITE,
                review: WHITE,
                accent: Color32::from_rgb(0xE6, 0x33, 0x22),
                ink: Color32::from_rgb(0x12, 0x12, 0x12),
                soft: Color32::from_rgb(0x5E, 0x5E, 0x5E),
                muted: Color32::from_rgb(0x70, 0x70, 0x70),
                faint: Color32::from_rgb(0x70, 0x70, 0x70),
                quote: Color32::from_rgb(0x55, 0x55, 0x55),
                hairline: Color32::from_rgb(0xE6, 0xE6, 0xE6),
                hover: Color32::from_rgb(0xEA, 0xEB, 0xEE),
                selection: Color32::from_rgb(0xFB, 0xD5, 0xD0),
                code_bg: Color32::from_rgb(0xF4, 0xF4, 0xF4),
            },
            (DesignStyle::Paper, false) => Self {
                background: Color32::from_rgb(0xFF, 0xFC, 0xF5),
                title: Color32::from_rgb(0xF5, 0xF1, 0xE8),
                review: Color32::from_rgb(0xF1, 0xEB, 0xDD),
                accent: Color32::from_rgb(0xA6, 0x6C, 0x20),
                ink: Color32::from_rgb(0x30, 0x2B, 0x24),
                soft: Color32::from_rgb(0x65, 0x58, 0x46),
                muted: Color32::from_rgb(0x73, 0x65, 0x51),
                faint: Color32::from_rgb(0x75, 0x66, 0x50),
                quote: Color32::from_rgb(0x65, 0x58, 0x46),
                hairline: Color32::from_rgb(0xD9, 0xD0, 0xC0),
                hover: Color32::from_rgb(0xEA, 0xE0, 0xCC),
                selection: Color32::from_rgb(0xEF, 0xD9, 0xAD),
                code_bg: Color32::from_rgb(0xF1, 0xEB, 0xDD),
            },
            (DesignStyle::Paper, true) => Self {
                background: Color32::from_rgb(0x20, 0x1D, 0x19),
                title: Color32::from_rgb(0x29, 0x25, 0x20),
                review: Color32::from_rgb(0x2D, 0x27, 0x20),
                accent: Color32::from_rgb(0xD8, 0xA2, 0x57),
                ink: Color32::from_rgb(0xF5, 0xEF, 0xE3),
                soft: Color32::from_rgb(0xD2, 0xC4, 0xAC),
                muted: Color32::from_rgb(0xBC, 0xAD, 0x94),
                faint: Color32::from_rgb(0xAF, 0xA0, 0x88),
                quote: Color32::from_rgb(0xD2, 0xC4, 0xAC),
                hairline: Color32::from_rgb(0x49, 0x40, 0x34),
                hover: Color32::from_rgb(0x3C, 0x33, 0x27),
                selection: Color32::from_rgb(0x5B, 0x43, 0x26),
                code_bg: Color32::from_rgb(0x2D, 0x27, 0x20),
            },
            (DesignStyle::Nordic, false) => Self {
                background: Color32::from_rgb(0xFA, 0xFB, 0xF7),
                title: Color32::from_rgb(0xEE, 0xEF, 0xEA),
                review: Color32::from_rgb(0xF0, 0xF4, 0xED),
                accent: Color32::from_rgb(0x55, 0x74, 0x62),
                ink: Color32::from_rgb(0x29, 0x33, 0x2E),
                soft: Color32::from_rgb(0x4F, 0x61, 0x56),
                muted: Color32::from_rgb(0x60, 0x70, 0x65),
                faint: Color32::from_rgb(0x60, 0x6E, 0x64),
                quote: Color32::from_rgb(0x4F, 0x61, 0x56),
                hairline: Color32::from_rgb(0xCE, 0xD8, 0xCE),
                hover: Color32::from_rgb(0xDE, 0xE7, 0xDA),
                selection: Color32::from_rgb(0xCF, 0xDF, 0xCB),
                code_bg: Color32::from_rgb(0xEE, 0xF2, 0xE9),
            },
            (DesignStyle::Nordic, true) => Self {
                background: Color32::from_rgb(0x1C, 0x23, 0x20),
                title: Color32::from_rgb(0x24, 0x2D, 0x28),
                review: Color32::from_rgb(0x25, 0x30, 0x29),
                accent: Color32::from_rgb(0x95, 0xB6, 0x9A),
                ink: Color32::from_rgb(0xEB, 0xF1, 0xE7),
                soft: Color32::from_rgb(0xC1, 0xD0, 0xBF),
                muted: Color32::from_rgb(0xA9, 0xBD, 0xA9),
                faint: Color32::from_rgb(0x9F, 0xB2, 0xA0),
                quote: Color32::from_rgb(0xC1, 0xD0, 0xBF),
                hairline: Color32::from_rgb(0x3C, 0x4D, 0x40),
                hover: Color32::from_rgb(0x32, 0x43, 0x36),
                selection: Color32::from_rgb(0x3C, 0x56, 0x40),
                code_bg: Color32::from_rgb(0x25, 0x30, 0x29),
            },
            (DesignStyle::Mono, false) => Self {
                background: Color32::from_rgb(0xFA, 0xFB, 0xFC),
                title: Color32::from_rgb(0xEE, 0xF1, 0xF5),
                review: Color32::from_rgb(0xF0, 0xF3, 0xF7),
                accent: Color32::from_rgb(0x2F, 0x67, 0xA8),
                ink: Color32::from_rgb(0x1F, 0x27, 0x33),
                soft: Color32::from_rgb(0x4B, 0x58, 0x69),
                muted: Color32::from_rgb(0x5D, 0x69, 0x79),
                faint: Color32::from_rgb(0x5F, 0x6B, 0x7A),
                quote: Color32::from_rgb(0x4B, 0x58, 0x69),
                hairline: Color32::from_rgb(0xD0, 0xD7, 0xE0),
                hover: Color32::from_rgb(0xDF, 0xE6, 0xEF),
                selection: Color32::from_rgb(0xC9, 0xDD, 0xF5),
                code_bg: Color32::from_rgb(0xEC, 0xF0, 0xF5),
            },
            (DesignStyle::Mono, true) => Self {
                background: Color32::from_rgb(0x16, 0x1B, 0x22),
                title: Color32::from_rgb(0x1E, 0x25, 0x2E),
                review: Color32::from_rgb(0x20, 0x28, 0x32),
                accent: Color32::from_rgb(0x7F, 0xB2, 0xE8),
                ink: Color32::from_rgb(0xE4, 0xEA, 0xF1),
                soft: Color32::from_rgb(0xBC, 0xC7, 0xD4),
                muted: Color32::from_rgb(0xA0, 0xAE, 0xBE),
                faint: Color32::from_rgb(0x93, 0xA1, 0xB2),
                quote: Color32::from_rgb(0xBC, 0xC7, 0xD4),
                hairline: Color32::from_rgb(0x34, 0x3F, 0x4C),
                hover: Color32::from_rgb(0x2B, 0x36, 0x43),
                selection: Color32::from_rgb(0x2B, 0x4A, 0x6B),
                code_bg: Color32::from_rgb(0x20, 0x28, 0x32),
            },
        }
    }
}

pub fn design_style(ctx: &egui::Context) -> DesignStyle {
    ctx.data(|data| data.get_temp(egui::Id::unique("nv-design-style")).unwrap_or_default())
}

pub fn palette(ctx: &egui::Context) -> Palette {
    Palette::new(ctx.theme() == egui::Theme::Dark, design_style(ctx))
}

pub fn accent_text(ctx: &egui::Context) -> Color32 {
    if design_style(ctx) == DesignStyle::Swiss {
        Color32::BLACK
    } else if ctx.theme() == egui::Theme::Dark {
        palette(ctx).background
    } else {
        WHITE
    }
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

pub fn document() -> FontFamily {
    FontFamily::Name("document".into())
}

pub fn document_bold() -> FontFamily {
    FontFamily::Name("document-bold".into())
}

pub fn document_italic() -> FontFamily {
    FontFamily::Name("document-italic".into())
}

pub fn install(ctx: &egui::Context, appearance: Appearance, design: DesignStyle) {
    install_style(ctx, appearance, design);
    ctx.set_fonts(font_definitions(design));
}

pub fn install_startup(ctx: &egui::Context, appearance: Appearance, design: DesignStyle) {
    install_style(ctx, appearance, design);
    ctx.set_fonts(font_definitions(DesignStyle::Swiss));
}

fn install_style(ctx: &egui::Context, appearance: Appearance, design: DesignStyle) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("nv-design-style"), design));
    ctx.style_mut_of(egui::Theme::Light, |style| apply_style(style, design));
    ctx.style_mut_of(egui::Theme::Dark, |style| apply_style(style, design));
    appearance.apply(ctx);
}

fn apply_style(style: &mut egui::Style, design: DesignStyle) {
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
    let colors = Palette::new(visuals.dark_mode, design);
    visuals.panel_fill = colors.background;
    visuals.window_fill = colors.background;
    visuals.extreme_bg_color = colors.background;
    visuals.faint_bg_color = colors.hover;
    visuals.window_stroke = Stroke::new(1.0, colors.hairline);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.window_corner_radius = design.corners();
    visuals.menu_corner_radius = design.corners();
    visuals.selection.bg_fill = colors.selection;
    visuals.selection.stroke = Stroke::new(1.0, colors.ink);
    visuals.text_cursor.stroke = Stroke::new(1.5, colors.ink);
    visuals.text_cursor.blink = false;
    visuals.hyperlink_color = colors.accent;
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

pub fn font_definitions(design: DesignStyle) -> FontDefinitions {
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
    let document_faces: &[(&str, &[&str])] = match design {
        DesignStyle::Paper => &[
            ("serif", &["georgia.ttf", "times.ttf"]),
            ("serif-bold", &["georgiab.ttf", "timesbd.ttf"]),
            ("serif-italic", &["georgiai.ttf", "timesi.ttf"]),
        ],
        DesignStyle::Mono => &[
            ("mono-bold", &["consolab.ttf", "courbd.ttf"]),
            ("mono-italic", &["consolai.ttf", "couri.ttf"]),
        ],
        DesignStyle::Swiss | DesignStyle::Nordic => &[],
    };
    for (key, files) in document_faces {
        if let Some(data) = map_font(&dir, files) {
            defs.font_data.insert((*key).to_owned(), Arc::new(data));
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
    let [document_chain, document_bold_chain, document_italic_chain] = if design == DesignStyle::Mono {
        [chain(&["mono"]), chain(&["mono-bold", "mono"]), chain(&["mono-italic", "mono"])]
    } else {
        [chain(&["serif"]), chain(&["serif-bold", "bold"]), chain(&["serif-italic", "italic"])]
    };
    let families = [
        (FontFamily::Proportional, chain(&["regular"])),
        (FontFamily::Monospace, chain(&["mono"])),
        (semibold(), chain(&["semibold", "bold"])),
        (bold(), chain(&["bold"])),
        (italic(), chain(&["italic"])),
        (document(), document_chain),
        (document_bold(), document_bold_chain),
        (document_italic(), document_italic_chain),
    ];
    defs.families.extend(families);
    defs
}

/// A 32×32 red square with a white "N", generated in code (no image decoding at startup).
pub fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: crate::icon::rgba(32),
        width: 32,
        height: 32,
    }
}
