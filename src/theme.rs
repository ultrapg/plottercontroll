use eframe::egui::{self, Color32, Margin, Pos2, Rounding, Stroke, Vec2, Visuals};

// Core dark studio palette
pub const BG_PANEL: Color32 = Color32::from_rgb(24, 26, 32);       // #181A20
pub const BG_CARD: Color32 = Color32::from_rgb(32, 35, 43);        // #20232B
pub const BG_WIDGET: Color32 = Color32::from_rgb(42, 46, 57);      // #2A2E39
pub const BG_WIDGET_HOVER: Color32 = Color32::from_rgb(54, 59, 73);
pub const BG_CANVAS: Color32 = Color32::from_rgb(17, 19, 24);      // #111318
pub const BG_BED: Color32 = Color32::from_rgb(27, 31, 41);         // #1B1F29
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(45, 50, 64);  // #2D3240
pub const BORDER_BED: Color32 = Color32::from_rgb(90, 101, 125);   // #5A657D

pub const ACCENT: Color32 = Color32::from_rgb(59, 130, 246);       // #3B82F6
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(96, 165, 250); // #60A5FA
pub const SUCCESS: Color32 = Color32::from_rgb(34, 197, 94);       // #22C55E
pub const WARNING: Color32 = Color32::from_rgb(245, 158, 11);      // #F59E0B
pub const DANGER: Color32 = Color32::from_rgb(239, 68, 68);        // #EF4444

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(229, 231, 235); // #E5E7EB
pub const TEXT_MUTED: Color32 = Color32::from_rgb(156, 163, 175);   // #9CA3AF

pub const ELEMENT_COLORS: [Color32; 6] = [
    Color32::from_rgb(56, 189, 248),  // Sky #38BDF8
    Color32::from_rgb(251, 191, 36),  // Amber #FBBF24
    Color32::from_rgb(52, 211, 153),  // Mint #34D399
    Color32::from_rgb(251, 113, 133), // Coral #FB7185
    Color32::from_rgb(167, 139, 250), // Lavender #A78BFA
    Color32::from_rgb(251, 146, 60),  // Orange #FB923C
];

pub fn element_color(idx: usize) -> Color32 {
    ELEMENT_COLORS[idx % ELEMENT_COLORS.len()]
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = Visuals::dark();

    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.faint_bg_color = BG_WIDGET;
    visuals.window_rounding = Rounding::same(10.0);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: Vec2::new(0.0, 4.0),
        blur: 12.0,
        spread: 0.0,
        color: Color32::from_black_alpha(110),
    };
    visuals.window_shadow = visuals.popup_shadow;

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(59, 130, 246, 70);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);

    let widget_rounding = Rounding::same(6.0);
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_MUTED);
    visuals.widgets.noninteractive.rounding = widget_rounding;

    visuals.widgets.inactive.bg_fill = BG_WIDGET;
    visuals.widgets.inactive.weak_bg_fill = BG_WIDGET;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = widget_rounding;

    visuals.widgets.hovered.bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_HOVER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = widget_rounding;

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, Color32::WHITE);
    visuals.widgets.active.rounding = widget_rounding;

    visuals.widgets.open.bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_WIDGET_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.rounding = widget_rounding;

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.window_margin = Margin::same(14.0);
    style.spacing.indent = 16.0;
    style.spacing.slider_width = 140.0;

    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
}

pub fn selected_card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(Color32::from_rgb(35, 42, 58))
        .stroke(Stroke::new(1.2_f32, ACCENT))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
}

pub fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(12.5)
            .strong()
            .color(TEXT_PRIMARY),
    );
    ui.add_space(2.0);
}

pub fn primary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(Stroke::new(1.0_f32, ACCENT_HOVER))
}

pub fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE).strong())
        .fill(DANGER)
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(248, 113, 113)))
}

pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36);
    let stroke = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120);
    egui::Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke))
        .rounding(Rounding::same(4.0))
        .inner_margin(Margin::symmetric(5.0, 1.5))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(10.5).strong().color(color));
        });
}

pub fn color_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.5, color);
}

pub fn draw_dashed_segment(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    let delta = b - a;
    let total_len = delta.length();
    if total_len < 0.5 {
        return;
    }
    let dir = delta / total_len;
    let step = (dash_len + gap_len).max(1.0);
    let mut dist = 0.0;
    while dist < total_len {
        let end = (dist + dash_len).min(total_len);
        painter.line_segment([a + dir * dist, a + dir * end], stroke);
        dist += step;
    }
}
