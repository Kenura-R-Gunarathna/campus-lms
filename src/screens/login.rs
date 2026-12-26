use crate::api::school::School;
use crate::theme;
use eframe::egui::{self, RichText, Ui};

pub enum LoginEvent { SignIn, Find(String) }

#[derive(Default)]
pub struct LoginScreen {
    pub school: School,
    /// The address being typed, while the student chooses another school.
    pub address: Option<String>,
    pub username: String,
    pub password: String,
    pub error: Option<String>,
    pub loading: bool,
}

impl LoginScreen {
    pub fn found(&mut self, school: School) {
        *self = Self { school, username: std::mem::take(&mut self.username), ..Default::default() };
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<LoginEvent> {
        let mut event = None;
        ui.add_space((ui.available_height() * 0.16).max(20.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Campus LMS").size(30.0).family(theme::strong()).color(theme::BRAND));
            ui.add_space(16.0);
            egui::Frame::none().fill(theme::CARD).rounding(12.0).inner_margin(egui::Margin::symmetric(26.0, 22.0)).show(ui, |ui| {
                ui.set_width(330.0);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.add_enabled_ui(!self.loading, |ui| {
                        event = if self.address.is_some() { self.choose(ui) } else { self.sign_in(ui) };
                    });
                    if self.loading { ui.add_space(8.0); ui.spinner(); }
                    if let Some(e) = &self.error { ui.add_space(8.0); ui.colored_label(theme::RED, e); }
                });
            });
        });
        event
    }

    fn sign_in(&mut self, ui: &mut Ui) -> Option<LoginEvent> {
        ui.label(RichText::new(&self.school.name).size(17.0).family(theme::strong()));
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::api::school::host(&self.school.base)).size(13.0).color(theme::SOFT));
            if ui.link(RichText::new("Change school").size(13.0)).clicked() { self.address = Some(String::new()); self.error = None; }
        });
        ui.add_space(12.0);
        let name = field(ui, "Username or email", &mut self.username, "", false);
        let pass = field(ui, "Password", &mut self.password, "", true);
        ui.add_space(8.0);
        let go = main_button(ui, "Log in") || entered(ui, &name) || entered(ui, &pass);
        if go && (self.username.trim().is_empty() || self.password.is_empty()) {
            self.error = Some("Type your username and your password.".into());
            return None;
        }
        go.then(|| { self.username = self.username.trim().into(); LoginEvent::SignIn })
    }

    fn choose(&mut self, ui: &mut Ui) -> Option<LoginEvent> {
        let address = self.address.as_mut()?;
        ui.label(RichText::new("Which school?").size(17.0).family(theme::strong()));
        ui.label(RichText::new("Works with schools that use Moodle.").size(13.0).color(theme::SOFT));
        ui.add_space(12.0);
        let typed = field(ui, "Address of your school's LMS", address, "lms.yourschool.lk", false);
        ui.add_space(8.0);
        let go = main_button(ui, "Find my school") || entered(ui, &typed);
        let address = address.trim().to_string();
        ui.add_space(4.0);
        if ui.link("Go back").clicked() { self.address = None; self.error = None; return None; }
        (go && !address.is_empty()).then_some(LoginEvent::Find(address))
    }
}

fn entered(ui: &Ui, field: &egui::Response) -> bool { field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) }

fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str, secret: bool) -> egui::Response {
    let label = ui.label(RichText::new(label).size(14.0));
    let r = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10.0, 8.0)).hint_text(hint).password(secret)).labelled_by(label.id);
    ui.add_space(6.0);
    r
}

fn main_button(ui: &mut Ui, text: &str) -> bool {
    let b = egui::Button::new(RichText::new(text).size(15.0).family(theme::strong()).color(theme::INK)).fill(theme::BRAND);
    ui.add_sized([ui.available_width(), 38.0], b).clicked()
}
