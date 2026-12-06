use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Frame, Margin, Stroke,
};

// Hydra Launcher–inspired Dark Minimalist palette
pub const BG_DEEP: Color32 = Color32::from_rgb(18, 18, 20); // #121214
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(22, 22, 25); // #161619
pub const BG_CARD: Color32 = Color32::from_rgb(28, 28, 33); // #1C1C21
pub const BG_ELEVATED: Color32 = Color32::from_rgb(36, 36, 43); // #24242B
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(40, 40, 46); // #28282E
pub const BORDER_HOVER: Color32 = Color32::from_rgb(66, 66, 78); // #42424E

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(244, 244, 246);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(154, 154, 166);

pub const ACCENT: Color32 = Color32::from_rgb(59, 130, 246); // #3B82F6
pub const SUCCESS: Color32 = Color32::from_rgb(16, 185, 129); // #10B981
pub const INFO: Color32 = Color32::from_rgb(56, 189, 248); // #38BDF8
pub const WARN: Color32 = Color32::from_rgb(245, 158, 11); // #F59E0B
pub const DANGER: Color32 = Color32::from_rgb(239, 68, 68); // #EF4444

/// Bundled Google Noto Sans Regular (OFL) with full Vietnamese Unicode coverage.
const NOTO_SANS_REGULAR: &[u8] = include_bytes!("../assets/NotoSans-Regular.ttf");

/// Install Vietnamese-capable bundled Noto Sans font, Phosphor vector icon font, and Dark Minimalist theme.
pub fn setup_fonts_and_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "noto_sans_vi".to_owned(),
        FontData::from_static(NOTO_SANS_REGULAR).into(),
    );
    fonts.font_data.insert(
        "phosphor".to_owned(),
        FontData::from_static(egui_phosphor::Variant::Regular.font_bytes()).into(),
    );

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        // Insert Noto Sans at 0 and Phosphor at 1 while preserving all default egui fallback fonts behind them.
        prop.insert(0, "noto_sans_vi".to_owned());
        prop.insert(1, "phosphor".to_owned());
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.push("noto_sans_vi".to_owned());
    }
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_DEEP;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = Color32::from_rgb(14, 14, 16);
    visuals.faint_bg_color = BG_SIDEBAR;
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0, BORDER_SUBTLE);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(46, 46, 56);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_HOVER);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_global_style(style);
}

pub fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
}

pub fn chip(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).small().strong().color(fg));
        });
}

/// Deterministic tasteful dark gradient colors for games without a cover image.
pub fn placeholder_gradient(seed: &str) -> (Color32, Color32) {
    let hash = seed.bytes().fold(5381u32, |acc, b| {
        acc.wrapping_mul(33).wrapping_add(u32::from(b))
    });
    const PALETTES: [(Color32, Color32); 6] = [
        (
            Color32::from_rgb(30, 58, 138),
            Color32::from_rgb(17, 24, 39),
        ),
        (
            Color32::from_rgb(88, 28, 135),
            Color32::from_rgb(24, 24, 37),
        ),
        (Color32::from_rgb(6, 78, 59), Color32::from_rgb(17, 24, 39)),
        (
            Color32::from_rgb(124, 45, 18),
            Color32::from_rgb(24, 24, 27),
        ),
        (
            Color32::from_rgb(12, 74, 110),
            Color32::from_rgb(15, 23, 42),
        ),
        (
            Color32::from_rgb(131, 24, 67),
            Color32::from_rgb(24, 24, 32),
        ),
    ];
    PALETTES[(hash as usize) % PALETTES.len()]
}
