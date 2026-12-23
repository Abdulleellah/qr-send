//! The look of both windows: Windows' own fonts and icons, one dark palette, one type scale.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(15, 17, 21);
pub const CARD: Color32 = Color32::from_rgb(25, 28, 35);
pub const CARD_HOVER: Color32 = Color32::from_rgb(34, 38, 47);
pub const LINE: Color32 = Color32::from_rgb(42, 46, 57);
pub const TEXT: Color32 = Color32::from_rgb(242, 244, 247);
pub const MUTED: Color32 = Color32::from_rgb(154, 162, 175);
pub const ACCENT: Color32 = Color32::from_rgb(59, 130, 246);
pub const GREEN: Color32 = Color32::from_rgb(52, 211, 153);
pub const ORANGE: Color32 = Color32::from_rgb(251, 176, 64);

/// Glyphs in Windows' icon font (Segoe MDL2 Assets, on Windows 10 and 11).
pub mod icon {
    pub const PHOTO: &str = "\u{EB9F}";
    pub const GLOBE: &str = "\u{E774}";
    pub const WIFI: &str = "\u{E701}";
    pub const COPY: &str = "\u{E8C8}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const CHECK: &str = "\u{E73E}";
    pub const RECEIVE: &str = "\u{E896}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const LINK: &str = "\u{E71B}";
    pub const FILE: &str = "\u{E8A5}";
    pub const RECENT: &str = "\u{E81C}";
    pub const SMALLER: &str = "\u{E73F}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const CHEVRON: &str = "\u{E70D}";
}

/// Window options for both windows: draw with Direct3D 12, which Windows composes cleanly
/// over and under other apps.
pub fn native_options(viewport: egui::ViewportBuilder) -> eframe::NativeOptions {
    let mut options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
        // Nothing here needs the big GPU.
        setup.power_preference = eframe::wgpu::PowerPreference::LowPower;
    }
    options
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut load = |name: &str, file: &str| {
        let Ok(bytes) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) else {
            return false;
        };
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
        true
    };
    let has_regular = load("segoe", "segoeui.ttf");
    let has_bold = load("segoe-semibold", "seguisb.ttf");
    let has_icons = load("mdl2", "segmdl2.ttf");

    // Segoe first, egui's own fonts behind it for anything it lacks.
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if has_regular {
        proportional.insert(0, "segoe".into());
    }
    let proportional = proportional.clone();
    for (family, name, present) in [("semibold", "segoe-semibold", has_bold), ("icons", "mdl2", has_icons)] {
        let mut list = proportional.clone();
        if present {
            list.insert(0, name.into());
        }
        fonts.families.insert(FontFamily::Name(family.into()), list);
    }
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, bold(20.0)),
            (TextStyle::Body, regular(14.0)),
            (TextStyle::Button, regular(14.0)),
            (TextStyle::Small, regular(12.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(14.0, 6.0);
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.faint_bg_color = CARD;
        v.hyperlink_color = ACCENT;
        v.weak_text_color = Some(MUTED);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.noninteractive.fg_stroke.color = TEXT;
        v.widgets.noninteractive.bg_stroke.color = LINE;
        for (w, fill) in [
            (&mut v.widgets.inactive, CARD_HOVER),
            (&mut v.widgets.hovered, LINE),
            (&mut v.widgets.active, LINE),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke.color = TEXT;
            w.corner_radius = 10.into();
        }
    });
}
