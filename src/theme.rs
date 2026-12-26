//! The look of the whole app: letters, colours, spacing, and the few pieces the screens share.
use eframe::egui::{self, Color32, RichText, Ui};
use std::collections::BTreeSet;

pub const PAGE: Color32 = Color32::from_rgb(0x17, 0x18, 0x1c);
pub const SIDE: Color32 = Color32::from_rgb(0x0f, 0x10, 0x13);
pub const CARD: Color32 = Color32::from_rgb(0x21, 0x23, 0x29);
pub const HOVER: Color32 = Color32::from_rgb(0x2b, 0x2e, 0x36);
pub const LINE: Color32 = Color32::from_rgb(0x33, 0x36, 0x40);
/// The edge of things you can click or type in: 3:1 on the page, so they can be found.
pub const EDGE: Color32 = Color32::from_rgb(0x6b, 0x70, 0x7e);
pub const TEXT: Color32 = Color32::from_rgb(0xf1, 0xf2, 0xf5);
/// Second-rank text. Still 7:1 on a card, so it can really be read.
pub const SOFT: Color32 = Color32::from_rgb(0xb0, 0xb5, 0xc2);
/// The yellow of the app's icon.
pub const BRAND: Color32 = Color32::from_rgb(0xff, 0xe0, 0x1a);
pub const INK: Color32 = Color32::from_rgb(0x15, 0x14, 0x05);
pub const RED: Color32 = Color32::from_rgb(0xff, 0x8a, 0x80);
pub const ORANGE: Color32 = Color32::from_rgb(0xff, 0xb3, 0x5c);
pub const GREEN: Color32 = Color32::from_rgb(0x7f, 0xdc, 0x9a);

pub fn strong() -> egui::FontFamily { egui::FontFamily::Name("strong".into()) }

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.font_data.insert("text".into(), egui::FontData::from_static(include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-Regular.ttf")));
    fonts.font_data.insert("strong".into(), egui::FontData::from_static(include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf")));
    let rest = fonts.families[&egui::FontFamily::Proportional].clone();
    for (family, first) in [(egui::FontFamily::Proportional, "text"), (strong(), "strong")] {
        fonts.families.insert(family, std::iter::once(first.to_string()).chain(rest.iter().cloned()).collect());
    }
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = PAGE;
    v.window_fill = CARD;
    v.faint_bg_color = CARD;
    v.extreme_bg_color = Color32::from_rgb(0x0b, 0x0c, 0x0e);
    v.window_stroke = egui::Stroke::new(1.0, LINE);
    v.window_rounding = 12.0.into();
    v.menu_rounding = 10.0.into();
    v.selection.bg_fill = Color32::from_rgb(0x4a, 0x44, 0x12);
    v.selection.stroke = egui::Stroke::new(1.0, BRAND);
    v.hyperlink_color = Color32::from_rgb(0x9c, 0xc4, 0xff);
    for (w, fill, text) in [(&mut v.widgets.noninteractive, CARD, TEXT), (&mut v.widgets.inactive, HOVER, TEXT), (&mut v.widgets.hovered, LINE, TEXT), (&mut v.widgets.active, LINE, TEXT), (&mut v.widgets.open, LINE, TEXT)] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.fg_stroke = egui::Stroke::new(1.0, text);
        w.bg_stroke = egui::Stroke::new(1.0, EDGE);
        w.rounding = 5.0.into();
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, LINE);
    ctx.set_visuals(v);

    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.interaction.selectable_labels = false;
    });
    // Many small labels are 10 or 11 points. This makes all of them easier to read at once.
    ctx.set_zoom_factor(1.12);
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(23.0).family(strong()));
}

/// A line in the side menu. Returns true when it is clicked.
pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, count: u64, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
    let (fill, ink) = if selected { (BRAND, INK) } else if resp.hovered() || resp.has_focus() { (HOVER, TEXT) } else { (Color32::TRANSPARENT, SOFT) };
    let p = ui.painter();
    p.rect_filled(rect, 8.0, fill);
    let y = rect.center().y;
    p.text(egui::pos2(rect.left() + 11.0, y), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(17.0), ink);
    p.text(egui::pos2(rect.left() + 38.0, y), egui::Align2::LEFT_CENTER, label, egui::FontId::new(14.5, if selected { strong() } else { egui::FontFamily::Proportional }), ink);
    if count > 0 {
        let text = if count > 99 { "99+".into() } else { count.to_string() };
        p.text(egui::pos2(rect.right() - 11.0, y), egui::Align2::RIGHT_CENTER, text, egui::FontId::new(13.0, strong()), if selected { INK } else { BRAND });
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Year and department, as two small menus instead of a whole column.
pub fn course_filters(ui: &mut Ui, id: &str, years: &BTreeSet<u8>, depts: &BTreeSet<String>, year: &mut Option<u8>, dept: &mut Option<String>) {
    if years.is_empty() && depts.is_empty() { return; }
    let name = |y: Option<u8>| y.map_or("All years".to_string(), |y| crate::models::year_label(y).to_string());
    egui::ComboBox::from_id_salt((id, "year")).selected_text(name(*year)).width(104.0).show_ui(ui, |ui| {
        ui.selectable_value(year, None, name(None));
        for &y in years { ui.selectable_value(year, Some(y), name(Some(y))); }
    });
    egui::ComboBox::from_id_salt((id, "dept")).selected_text(dept.clone().unwrap_or("All departments".into())).width(132.0).show_ui(ui, |ui| {
        ui.selectable_value(dept, None, "All departments");
        for d in depts { ui.selectable_value(dept, Some(d.clone()), d); }
    });
}

/// A card that can be clicked anywhere. Buttons inside it still work.
pub fn card<R>(ui: &mut Ui, id: impl std::hash::Hash, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let id = ui.id().with(id);
    let hovered = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let width = ui.available_width();
    // The click area is added first, so anything inside lies on top of it.
    let place = ui.cursor().min;
    let height = ui.ctx().data(|d| d.get_temp::<f32>(id.with("h"))).unwrap_or(0.0);
    let resp = ui.interact(egui::Rect::from_min_size(place, egui::vec2(width, height)), id.with("click"), egui::Sense::click());
    let inner = egui::Frame::none().fill(if hovered { HOVER } else { CARD }).rounding(10.0).inner_margin(egui::Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
        ui.set_width(width - 32.0);
        add(ui)
    });
    ui.ctx().data_mut(|d| { d.insert_temp(id, resp.hovered()); d.insert_temp(id.with("h"), inner.response.rect.height()); });
    (inner.inner, resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked())
}

// What a screen shows while it has nothing: still loading, a problem, or really nothing.
fn key(what: &str) -> egui::Id { egui::Id::new(("load", what)) }
pub fn loaded(ctx: &egui::Context, what: &str) { ctx.data_mut(|d| d.insert_temp(key(what), String::new())); }
pub fn failed(ctx: &egui::Context, what: &str, why: &str) { ctx.data_mut(|d| d.insert_temp(key(what), why.to_string())); }
pub fn forget(ctx: &egui::Context, what: &str) { ctx.data_mut(|d| d.remove_temp::<String>(key(what))); }

pub fn waiting(ui: &mut Ui, what: &str) {
    let state = ui.ctx().data(|d| d.get_temp::<String>(key(what)));
    ui.centered_and_justified(|ui| match state.as_deref() {
        None => { ui.spinner(); }
        Some("") => { ui.label(RichText::new(format!("No {what} yet.")).size(15.0).color(SOFT)); }
        Some(why) => { ui.label(RichText::new(format!("Could not load {what}.\n{why}")).size(15.0).color(RED)); }
    });
}
