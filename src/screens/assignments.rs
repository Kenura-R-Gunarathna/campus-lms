use egui::Ui;
use chrono::{DateTime, Local, Timelike, Utc};
use std::collections::BTreeSet;
use crate::api::types::{Assignment, AssignmentCourse, SubmissionStatusResponse};
use crate::models::{parse_dept, parse_year};

#[derive(PartialEq, Clone, Copy)]
pub enum StatusFilter { All, Upcoming, Overdue, NoDueDate, Completed }

impl StatusFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All       => "All",
            Self::Upcoming  => "Upcoming",
            Self::Overdue   => "Overdue",
            Self::NoDueDate => "No Deadline",
            Self::Completed => "Completed",
        }
    }
}

pub enum AssignmentsEvent {
    RequestStatus(u64),
    OpenDetail { assign: Assignment, course_name: String },
}

#[derive(Clone, Copy, PartialEq)]
enum Urgency { Overdue, Danger, Alert, Warning, Info, Scheduled }

impl Urgency {
    fn from_diff(diff: i64) -> Self {
        if diff < 0               { Self::Overdue }
        else if diff < 86_400     { Self::Danger  }  // < 24 h
        else if diff < 3 * 86_400 { Self::Alert   }  // < 3 d
        else if diff < 7 * 86_400 { Self::Warning }  // < 7 d
        else if diff < 14* 86_400 { Self::Info    }  // < 14 d
        else                      { Self::Scheduled }
    }

    fn color(self) -> egui::Color32 {
        match self {
            Self::Overdue | Self::Danger => crate::theme::RED,
            Self::Alert => crate::theme::ORANGE,
            Self::Warning => crate::theme::BRAND,
            Self::Info | Self::Scheduled => crate::theme::TEXT,
        }
    }
}

pub struct AssignmentsScreen {
    pub courses: Vec<AssignmentCourse>,
    pub status: StatusFilter,
    pub year_filter: Option<u8>,
    pub dept_filter: Option<String>,
    pub search: String,
    pub my_courses_only: bool,
    pub student_year: Option<u8>,
    pub submission_statuses: std::collections::HashMap<u64, SubmissionStatusResponse>,
    pub loading_statuses: std::collections::HashSet<u64>,
}

impl Default for AssignmentsScreen {
    fn default() -> Self {
        Self {
            courses: vec![],
            status: StatusFilter::Upcoming,
            year_filter: None,
            dept_filter: None,
            search: String::new(),
            my_courses_only: true,
            student_year: None,
            submission_statuses: Default::default(),
            loading_statuses: Default::default(),
        }
    }
}

fn fmt_due(ts: i64) -> (String, Option<&'static str>) {
    let dt: DateTime<Local> = DateTime::from(DateTime::<Utc>::from_timestamp(ts, 0).unwrap());
    // Include day-of-week so Mon/Tue context is visible alongside the date
    let base = dt.format("%a %d %b %Y, %H:%M").to_string();
    // 00:00 is the START of a day, not the end — make that unambiguous
    let midnight_note = if dt.hour() == 0 && dt.minute() == 0 {
        Some("midnight = start of this day, not end of previous")
    } else if dt.hour() == 23 && dt.minute() == 59 {
        Some("11:59 PM = end of this day")
    } else {
        None
    };
    (base, midnight_note)
}

/// "2" and "days left". Rounded down, so nobody thinks they have more time than they do.
pub fn time_left(due: i64, now: i64) -> (String, &'static str) {
    if due == 0 { return (egui_phosphor::regular::INFINITY.to_string(), "no deadline"); }
    let (secs, late) = ((due - now).abs(), due <= now);
    let (n, one, many) = if secs < 3600 { (secs / 60, ["minute left", "minute late"], ["minutes left", "minutes late"]) }
        else if secs < 2 * 86_400 { (secs / 3600, ["hour left", "hour late"], ["hours left", "hours late"]) }
        else { (secs / 86_400, ["day left", "day late"], ["days left", "days late"]) };
    (n.to_string(), if n == 1 { one } else { many }[late as usize])
}

impl AssignmentsScreen {
    pub fn show(&mut self, ui: &mut Ui) -> Option<AssignmentsEvent> {
        let mut event = None;
        let now = Utc::now().timestamp();

        let mut years: BTreeSet<u8> = BTreeSet::new();
        let mut depts: BTreeSet<String> = BTreeSet::new();
        for c in &self.courses {
            if let Some(y) = parse_year(&c.shortname) { years.insert(y); }
            if let Some(d) = parse_dept(&c.shortname) { depts.insert(d); }
        }

        egui::TopBottomPanel::top("assign_topbar").show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                crate::theme::title(ui, "Assignments");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.search)
                        .desired_width(180.0).hint_text("Search..."));
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for &s in &[StatusFilter::Upcoming, StatusFilter::Overdue, StatusFilter::Completed, StatusFilter::NoDueDate, StatusFilter::All] {
                    if ui.selectable_label(self.status == s, s.label()).clicked() {
                        self.status = s;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.student_year.is_some() { ui.checkbox(&mut self.my_courses_only, "My year only"); }
                    crate::theme::course_filters(ui, "assign_filter", &years, &depts, &mut self.year_filter, &mut self.dept_filter);
                });
            });
        });

        egui::CentralPanel::default().show_inside(ui, |ui| {
            if self.courses.is_empty() {
                crate::theme::waiting(ui, "assignments");
                return;
            }

            let search_lower = self.search.to_lowercase();

            // A course whose code has no year in it is never hidden: a missed deadline costs more than a long list.
            let of_year = |c: &AssignmentCourse, want: Option<u8>| want.is_none() || parse_year(&c.shortname).map_or(true, |y| Some(y) == want);
            let shown = |c: &AssignmentCourse| of_year(c, self.year_filter) && (!self.my_courses_only || of_year(c, self.student_year))
                && self.dept_filter.as_ref().map_or(true, |d| parse_dept(&c.shortname).as_deref() == Some(d.as_str()));
            let handed_in = |id: u64| self.submission_statuses.get(&id).and_then(|s| s.lastattempt.as_ref()).and_then(|l| l.submission.as_ref()).is_some_and(|s| s.status == "submitted");
            let hidden = if self.status == StatusFilter::Upcoming { self.courses.iter().filter(|c| !shown(c)).flat_map(|c| &c.assignments).filter(|a| a.duedate > now && !handed_in(a.id)).count() } else { 0 };
            if hidden > 0 {
                let mut all = false;
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format!("{hidden} more upcoming in other years or departments.")).color(crate::theme::ORANGE));
                    all = ui.button("Show all").clicked();
                });
                if all { (self.year_filter, self.dept_filter, self.my_courses_only) = (None, None, false); return; }
            }

            let mut all: Vec<(&AssignmentCourse, &Assignment)> = self.courses.iter()
                .filter(|c| shown(c))
                .flat_map(|c| c.assignments.iter().map(move |a| (c, a)))
                .filter(|(c, a)| {
                    let is_submitted = handed_in(a.id);

                    let status_ok = match self.status {
                        StatusFilter::All       => true,
                        StatusFilter::Upcoming  => a.duedate > now && !is_submitted,
                        StatusFilter::Overdue   => a.duedate > 0 && a.duedate <= now && !is_submitted,
                        StatusFilter::NoDueDate => a.duedate == 0 && !is_submitted,
                        StatusFilter::Completed => is_submitted,
                    };
                    let search_ok = search_lower.is_empty()
                        || a.name.to_lowercase().contains(&search_lower)
                        || c.shortname.to_lowercase().contains(&search_lower);
                    status_ok && search_ok
                })
                .collect();

            all.sort_by(|(_, a), (_, b)| {
                if a.duedate == b.duedate { return std::cmp::Ordering::Equal; }
                if a.duedate == 0 { return std::cmp::Ordering::Greater; }
                if b.duedate == 0 { return std::cmp::Ordering::Less; }
                
                if self.status == StatusFilter::Overdue {
                    b.duedate.cmp(&a.duedate) // descending
                } else {
                    a.duedate.cmp(&b.duedate) // ascending
                }
            });

            if all.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.label(egui::RichText::new("No assignments match filter")
                        .color(crate::theme::SOFT));
                });
                return;
            }

            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (course, assign) in all {
                    let urgency = if assign.duedate > 0 {
                        Urgency::from_diff(assign.duedate - now)
                    } else {
                        Urgency::Scheduled
                    };

                    let status = self.submission_statuses.get(&assign.id);
                    let submitted = status.and_then(|s| s.lastattempt.as_ref()).and_then(|l| l.submission.as_ref()).is_some_and(|s| s.status == "submitted");
                    let color = if submitted { crate::theme::GREEN } else { urgency.color() };
                    let (number, unit) = if submitted { (egui_phosphor::regular::CHECK.to_string(), "handed in") } else { time_left(assign.duedate, now) };

                    let (_, clicked) = crate::theme::card(ui, assign.id, |ui| {
                        ui.horizontal(|ui| {
                            // How long you have is what matters most, so it comes first and biggest.
                            ui.allocate_ui_with_layout(egui::vec2(84.0, 46.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                ui.set_width(84.0);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(egui::RichText::new(number).size(24.0).family(crate::theme::strong()).color(color));
                                ui.label(egui::RichText::new(unit).size(12.0).color(color));
                            });
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.label(egui::RichText::new(&assign.name).size(16.0).family(crate::theme::strong()));
                                let due = if assign.duedate > 0 { fmt_due(assign.duedate) } else { ("No deadline".into(), None) };
                                ui.label(egui::RichText::new(format!("{}  ·  {}", course.shortname, due.0)).size(13.0).color(crate::theme::SOFT));
                                if let Some(note) = due.1 { ui.label(egui::RichText::new(note).size(12.0).color(crate::theme::ORANGE)); }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if status.is_some() { return; }
                                if self.loading_statuses.contains(&assign.id) { ui.add(egui::Spinner::new().size(14.0)); }
                                else if ui.button("Handed in?").on_hover_text("Ask Moodle").clicked() { event = Some(AssignmentsEvent::RequestStatus(assign.id)); }
                            });
                        });
                    });
                    if clicked { event = Some(AssignmentsEvent::OpenDetail { assign: assign.clone(), course_name: course.fullname.clone() }); }
                    ui.add_space(2.0);
                }
            });
        });

        event
    }
}
