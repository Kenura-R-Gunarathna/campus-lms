use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;
use crate::api::{is_token_error, types::*, MoodleClient};
use crate::background;
use crate::models::{decode_html, infer_student_year, parse_dept, year_label};
use crate::log::LogEntry;
use crate::screens::{
    activity_log::ActivityLogScreen,
    announcements::{Announcement, AnnouncementsScreen},
    assignment_detail::{AssignmentDetailScreen, AssignmentDetailEvent, DetailSource, UploadState, extract_intro_images},
    assignments::AssignmentsScreen,
    calendar::CalendarScreen,
    changes_feed::ChangesFeedScreen,
    courses::{CoursesEvent, CoursesScreen},
    course_content::{CourseContentScreen, CourseContentEvent, DownloadState},
    diff_history::{DiffHistoryScreen, DiffHistoryEvent, group_into_snapshots},
    grades::GradesScreen,
    login::{LoginEvent, LoginScreen},
    notifications::NotificationsScreen,
    profile::ProfileScreen,
};
use crate::api::school::School;
use crate::storage::{Storage, ActivityEntry};


/// The saved password of one student at one school. Passwords saved by older versions are all from UOC.
fn saved_password(base: &str, username: &str) -> keyring::Result<keyring::Entry> {
    let service = if base == crate::api::DEFAULT_BASE { "campus-lms".to_string() } else { format!("campus-lms {base}") };
    keyring::Entry::new(&service, username)
}

#[derive(PartialEq, Clone, Copy)]
enum Tab { Courses, Changes, Log, Announcements, Assignments, Calendar, Notifications, Grades, Profile }

impl Tab {
    fn icon(self) -> &'static str {
        use egui_phosphor::regular as i;
        match self {
            Tab::Courses => i::BOOKS, Tab::Changes => i::SPARKLE, Tab::Log => i::LIST_DASHES, Tab::Announcements => i::MEGAPHONE,
            Tab::Assignments => i::PAPER_PLANE_TILT, Tab::Calendar => i::CALENDAR_BLANK, Tab::Notifications => i::BELL,
            Tab::Grades => i::CHART_BAR, Tab::Profile => i::USER,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Tab::Courses       => "Courses",
            Tab::Changes       => "What changed",
            Tab::Log           => "App log",
            Tab::Announcements => "Announcements",
            Tab::Assignments   => "Assignments",
            Tab::Calendar      => "Calendar",
            Tab::Notifications => "Notifications",
            Tab::Grades        => "Grades",
            Tab::Profile       => "Profile",
        }
    }
}
/// What students open every day comes first. The rest waits at the bottom of the menu.
const DAILY: &[Tab] = &[Tab::Courses, Tab::Assignments, Tab::Calendar, Tab::Grades];
const NEWS: &[Tab] = &[Tab::Changes, Tab::Announcements, Tab::Notifications];
const MORE: &[Tab] = &[Tab::Profile, Tab::Log];

enum Screen { Login, Main }

pub enum AppMsg {
    LoginOk { token: String, private_token: String, info: SiteInfo },
    LoginErr(String),
    SchoolFound(School),
    CoursesLoaded(Vec<Course>),
    CourseContentLoaded { course_id: u64, sections: Vec<CourseSection> },
    AnnouncementsLoaded(Vec<Announcement>),
    AssignmentsLoaded(AssignmentsResponse),
    AssignmentStatusLoaded { assign_id: u64, status: SubmissionStatusResponse },
    CalendarLoaded(CalendarEventList),
    NotificationsLoaded(NotificationList),
    GradeOverviewLoaded(GradeOverviewResponse),
    GradesDetailLoaded(Vec<UserGrades>),
    ProfileLoaded(UserProfile),
    TokenExpired,
    LoadFailed(&'static str, String),
    NewNotifications(u64),
    OpenUrl(String),
    FileDownloaded { module_id: u64, path: PathBuf },
    FileDownloadFailed { module_id: u64, error: String },
    FilePicked { assign_id: u64, filename: String, data: Vec<u8> },
    AssignmentUploadDone { assign_id: u64 },
    AssignmentUploadFailed { assign_id: u64, error: String },
    UpdateAvailable(String),
}


pub struct App {
    screen: Screen,
    problem: Option<(&'static str, String)>,
    active_tab: Tab,
    login: LoginScreen,
    courses: CoursesScreen,
    course_content: CourseContentScreen,
    announcements: AnnouncementsScreen,
    assignments: AssignmentsScreen,
    assignment_detail: AssignmentDetailScreen,
    calendar: CalendarScreen,
    notifications: NotificationsScreen,
    grades: GradesScreen,
    profile: ProfileScreen,
    storage: Storage,
    token: String,
    private_token: String,
    userid: u64,
    fullname: String,
    student_year: Option<u8>,
    // Time tracking
    focused_course: Option<u64>,
    focus_since: Option<Instant>,
    // Data loaded flags
    announcements_loaded: bool,
    assignments_loaded: bool,
    calendar_loaded: bool,
    notifications_loaded: bool,
    grades_loaded: bool,
    profile_loaded: bool,
    // Settings panel
    show_settings: bool,
    bg_enabled: bool,
    autostart_error: Option<String>,
    daemon_status: Option<background::DaemonStatus>,
    // Activity log
    activity_log_screen: ActivityLogScreen,
    log_entries: Vec<LogEntry>,
    // Changes feed
    changes_feed: ChangesFeedScreen,
    changes_feed_loaded: bool,
    // Diff history
    diff_history: DiffHistoryScreen,
    show_diff_history: bool,
    show_bg_suggestion: bool,
    update_version: Option<String>,
    tx: Sender<AppMsg>,
    rx: Receiver<AppMsg>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = channel();
        let storage = Storage::open().expect("storage init failed");
        crate::theme::apply(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);

        let bg_enabled = background::autostart_enabled();

        let mut app = Self {
            screen: Screen::Login,
            problem: None,
            active_tab: Tab::Courses,
            login: LoginScreen::default(),
            courses: CoursesScreen::default(),
            course_content: CourseContentScreen::default(),
            announcements: AnnouncementsScreen::default(),
            assignments: AssignmentsScreen::default(),
            assignment_detail: AssignmentDetailScreen::default(),
            calendar: CalendarScreen::default(),
            notifications: NotificationsScreen::default(),
            grades: GradesScreen::default(),
            profile: ProfileScreen::default(),
            storage,
            token: String::new(),
            private_token: String::new(),
            userid: 0,
            fullname: String::new(),
            student_year: None,
            focused_course: None,
            focus_since: None,
            announcements_loaded: false,
            assignments_loaded: false,
            calendar_loaded: false,
            notifications_loaded: false,
            grades_loaded: false,
            profile_loaded: false,
            show_settings: false,
            bg_enabled,
            autostart_error: None,
            daemon_status: None,
            activity_log_screen: ActivityLogScreen::default(),
            log_entries: vec![LogEntry::info("system", "App started")],
            changes_feed: ChangesFeedScreen::default(),
            changes_feed_loaded: false,
            diff_history: DiffHistoryScreen::default(),
            show_diff_history: false,
            show_bg_suggestion: false,
            update_version: None,
            tx,
            rx,
        };

        // The school of the last login
        if let Ok(Some(stored_base)) = app.storage.get("moodle_base") {
            if !stored_base.is_empty() {
                crate::api::set_moodle_base(stored_base.clone());
                app.login.school = School { name: app.storage.get("school_name").ok().flatten().unwrap_or_else(|| crate::api::school::host(&stored_base)), base: stored_base };
            }
        }

        if let (Ok(Some(token)), Ok(Some(uid))) = (
            app.storage.get("token"),
            app.storage.get("userid"),
        ) {
            if let Ok(userid) = uid.parse::<u64>() {
                app.token = token.clone();
                let private_token = app.storage.get("private_token").ok().flatten().unwrap_or_default();
                app.private_token = private_token.clone();
                app.userid = userid;
                app.fullname = app.storage.get("fullname").ok().flatten().unwrap_or_default();
                app.screen = Screen::Main;

                // Load unseen change counts + recent activity
                if let Ok(counts) = app.storage.unseen_change_counts() {
                    app.courses.change_counts = counts;
                }
                if let Ok(ra) = app.storage.recent_activity(5) {
                    app.courses.recent_activity = ra;
                }

                // Pre-populate from cache (stale-while-revalidate)
                if let Ok(Some(json)) = app.storage.load_cache("courses") {
                    if let Ok(v) = serde_json::from_str::<Vec<Course>>(&json) {
                        app.courses.courses = v;
                    }
                }
                if let Ok(Some(json)) = app.storage.load_cache("announcements") {
                    if let Ok(v) = serde_json::from_str::<Vec<Announcement>>(&json) {
                        app.announcements.announcements = v;
                    }
                }
                if let Ok(Some(json)) = app.storage.load_cache("assignments") {
                    if let Ok(v) = serde_json::from_str::<Vec<AssignmentCourse>>(&json) {
                        app.assignments.courses = v;
                    }
                }
                if let Ok(Some(json)) = app.storage.load_cache("calendar") {
                    if let Ok(v) = serde_json::from_str::<Vec<CalendarEvent>>(&json) {
                        app.calendar.events = v;
                    }
                }
                if let Ok(Some(json)) = app.storage.load_cache("notifications") {
                    if let Ok(v) = serde_json::from_str::<Vec<MoodleNotification>>(&json) {
                        app.notifications.notifications = v;
                    }
                }
                if let Ok(Some(json)) = app.storage.load_cache("grades") {
                    if let Ok(v) = serde_json::from_str::<Vec<UserGrades>>(&json) {
                        app.grades.grades = v;
                    }
                }

                let tx = app.tx.clone();
                let username = app.storage.get("username").ok().flatten().unwrap_or_default();
                let needs_private_token = private_token.is_empty();
                let base = crate::api::base();
                tokio::spawn(async move {
                    let client = MoodleClient::new(token.clone());
                    match client.enrolled_courses(userid).await {
                        Ok(courses) => { 
                            let _ = tx.send(AppMsg::CoursesLoaded(courses)); 
                            if needs_private_token {
                                if let Ok(entry) = saved_password(&base, &username) {
                                    if let Ok(password) = entry.get_password() {
                                        if let Ok((t, pt, info)) = MoodleClient::login(&base, &username, &password).await {
                                            let _ = tx.send(AppMsg::LoginOk { token: t, private_token: pt, info });
                                        }
                                    }
                                }
                            }
                        }
                        Err(e) if is_token_error(&e) => {
                            if let Ok(entry) = saved_password(&base, &username) {
                                if let Ok(password) = entry.get_password() {
                                    match MoodleClient::login(&base, &username, &password).await {
                                        Ok((t, pt, info)) => { let _ = tx.send(AppMsg::LoginOk { token: t, private_token: pt, info }); }
                                        Err(_) => { let _ = tx.send(AppMsg::TokenExpired); }
                                    }
                                    return;
                                }
                            }
                            let _ = tx.send(AppMsg::TokenExpired);
                        }
                        Err(e) => { let _ = tx.send(AppMsg::LoadFailed("courses", e.to_string())); },
                    }
                });
            }
        }

        let now_ts = chrono::Utc::now().timestamp();
        let last_check = app.storage.get("last_update_check_ts").ok().flatten()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if now_ts - last_check > 86400 {
            let _ = app.storage.set("last_update_check_ts", &now_ts.to_string());
            background::check_for_updates(app.tx.clone());
        }

        app
    }

    fn apply_year_defaults(&mut self) {
        if let Some(y) = self.student_year {
            if self.courses.year_filter.is_none()     { self.courses.year_filter     = Some(y); }
            if self.announcements.year_filter.is_none() { self.announcements.year_filter = Some(y); }
            self.announcements.student_year = Some(y);
            if self.assignments.year_filter.is_none() { self.assignments.year_filter = Some(y); }
            self.assignments.student_year = Some(y);
            if self.grades.year_filter.is_none()      { self.grades.year_filter      = Some(y); }
        }
    }

    fn fetch_announcements(&self) {
        let courses: Vec<(u64, String)> = self.courses.courses.iter()
            .map(|c| (c.id, c.shortname.clone()))
            .collect();
        if courses.is_empty() { return; }
        let token = self.token.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.forums_by_courses(&courses.iter().map(|(id, _)| *id).collect::<Vec<_>>()).await {
                Ok(forums) => {
                    let (mut all_ann, mut failed) = (vec![], None);
                    for forum in forums {
                        if forum.forum_type == "news" || forum.name.to_lowercase().contains("announcement") {
                            let resp = client.forum_discussions(forum.id).await;
                            if let Err(e) = &resp { failed = Some(e.to_string()); }
                            if let Ok(resp) = resp {
                                let course_name = courses.iter().find(|(id, _)| *id == forum.course)
                                    .map(|(_, n)| n.clone()).unwrap_or_default();
                                for disc in resp.discussions {
                                    all_ann.push(Announcement {
                                        discussion: disc,
                                        course_id: forum.course,
                                        course_name: course_name.clone(),
                                    });
                                }
                            }
                        }
                    }
                    // When some forums fail, the rest is still shown, together with the problem.
                    let _ = tx.send(AppMsg::AnnouncementsLoaded(all_ann));
                    if let Some(e) = failed { let _ = tx.send(AppMsg::LoadFailed("announcements", e)); }
                }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("announcements", e.to_string())); },
            }
        });
    }

    fn fetch_assignments(&self) {
        let ids: Vec<u64> = self.courses.courses.iter().map(|c| c.id).collect();
        if ids.is_empty() { return; }
        let token = self.token.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.assignments(&ids).await {
                Ok(r) => { let _ = tx.send(AppMsg::AssignmentsLoaded(r)); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("assignments", e.to_string())); },
            }
        });
    }

    fn fetch_assignment_status(&self, assign_id: u64) {
        let token = self.token.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.submission_status(assign_id).await {
                Ok(status) => { let _ = tx.send(AppMsg::AssignmentStatusLoaded { assign_id, status }); }
                Err(e) => eprintln!("submission status {assign_id}: {e}"),
            }
        });
    }

    fn pick_file_for_assignment(&self, assign_id: u64) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                rfd::FileDialog::new().pick_file().and_then(|path| {
                    let filename = path.file_name()?.to_string_lossy().into_owned();
                    let data = std::fs::read(&path).ok()?;
                    Some((filename, data))
                })
            }).await;
            if let Ok(Some((filename, data))) = result {
                let _ = tx.send(AppMsg::FilePicked { assign_id, filename, data });
            }
        });
    }

    fn upload_and_submit(&self, assign_id: u64, filename: String, data: Vec<u8>) {
        let token = self.token.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            let _ = tx.send(match client.hand_in(assign_id, &filename, data).await {
                Ok(()) => AppMsg::AssignmentUploadDone { assign_id },
                Err(e) => AppMsg::AssignmentUploadFailed { assign_id, error: e.to_string() },
            });
        });
    }

    fn handle_detail_event(&mut self, ev: AssignmentDetailEvent) {
        match ev {
            AssignmentDetailEvent::Back => {
                self.assignment_detail.assignment = None;
            }
            AssignmentDetailEvent::UploadFile => {
                if let Some(assign) = &self.assignment_detail.assignment {
                    let id = assign.id;
                    self.pick_file_for_assignment(id);
                }
            }
            AssignmentDetailEvent::SubmitForGrading => {
                if let Some((fname, data)) = self.assignment_detail.pending_file.clone() {
                    if let Some(assign) = &self.assignment_detail.assignment {
                        let id = assign.id;
                        self.assignment_detail.upload_state = UploadState::Uploading;
                        self.upload_and_submit(id, fname, data);
                    }
                }
            }
            AssignmentDetailEvent::OpenFile { url } => {
                let _ = open::that(crate::api::with_token(&url, &self.token));
            }
            AssignmentDetailEvent::OpenInBrowser { url } => {
                let _ = self.tx.send(AppMsg::OpenUrl(url));
            }
        }
    }

    fn open_assignment_detail(&mut self, assign: crate::api::types::Assignment, course_name: String, source: DetailSource) {
        let assign_id = assign.id;
        let images = assign.intro.as_deref()
            .map(|intro| extract_intro_images(&crate::models::decode_html(intro), assign.id))
            .unwrap_or_default();
        self.assignment_detail.intro_base64_images = images;
        self.assignment_detail.assignment = Some(assign);
        self.assignment_detail.course_name = course_name;
        self.assignment_detail.source = source;
        self.assignment_detail.token = self.token.clone();
        self.assignment_detail.status = self.assignments.submission_statuses.get(&assign_id).cloned();
        self.assignment_detail.loading_status = self.assignment_detail.status.is_none();
        self.assignment_detail.upload_state = UploadState::Idle;
        self.assignment_detail.pending_file = None;
        self.assignment_detail.own_work = false;
        if self.assignment_detail.status.is_none() && !self.assignments.loading_statuses.contains(&assign_id) {
            self.assignments.loading_statuses.insert(assign_id);
            self.fetch_assignment_status(assign_id);
        }
        if !self.assignments_loaded {
            self.assignments_loaded = true;
            self.fetch_assignments();
        }
    }

    fn fetch_calendar(&self) {
        let token = self.token.clone();
        let tx = self.tx.clone();
        let from = chrono::Utc::now().timestamp() - 90 * 86400;
        let to   = chrono::Utc::now().timestamp() + 180 * 86400;
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.calendar_events(from, to).await {
                Ok(r) => { let _ = tx.send(AppMsg::CalendarLoaded(r)); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("calendar", e.to_string())); },
            }
        });
    }

    fn fetch_notifications(&self) {
        let token = self.token.clone();
        let userid = self.userid;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.notifications(userid, 0).await {
                Ok(r) => { let _ = tx.send(AppMsg::NotificationsLoaded(r)); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("notifications", e.to_string())); },
            }
        });
    }

    fn fetch_grades_overview(&self) {
        let token = self.token.clone();
        let userid = self.userid;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.grades_overview(userid).await {
                Ok(r) => { let _ = tx.send(AppMsg::GradeOverviewLoaded(r)); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("grades", e.to_string())); },
            }
        });
    }

    fn fetch_course_grades(&self, course_id: u64) {
        let token = self.token.clone();
        let userid = self.userid;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.grades(userid, course_id).await {
                Ok(r) => { let _ = tx.send(AppMsg::GradesDetailLoaded(r.usergrades)); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("grades of this course", e.to_string())); },
            }
        });
    }

    fn fetch_profile(&self) {
        let token = self.token.clone();
        let userid = self.userid;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.user_profile(userid).await {
                Ok(u) => { let _ = tx.send(AppMsg::ProfileLoaded(u)); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("profile", e.to_string())); },
            }
        });
    }

    fn log(&mut self, entry: LogEntry) {
        if self.log_entries.len() >= 1000 {
            self.log_entries.drain(0..200);
        }
        self.log_entries.push(entry);
    }

    fn fetch_course_content(&self, course_id: u64) {
        let token = self.token.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let client = MoodleClient::new(token);
            match client.course_contents(course_id).await {
                Ok(sections) => { let _ = tx.send(AppMsg::CourseContentLoaded { course_id, sections }); }
                Err(e) => { let _ = tx.send(AppMsg::LoadFailed("course", e.to_string())); },
            }
        });
    }

    fn find_module_info(&self, module_id: u64) -> Option<(String, String)> {
        for section in &self.course_content.sections {
            for module in &section.modules {
                if module.id == module_id {
                    return Some((module.name.clone(), section.name.clone()));
                }
            }
        }
        None
    }

    fn record_activity(&mut self, module_id: u64, action: &str) {
        if let Some((module_name, section_name)) = self.find_module_info(module_id) {
            let course_name = self.courses.courses.iter()
                .find(|c| c.id == self.course_content.course_id)
                .map(|c| c.shortname.clone())
                .unwrap_or_default();
            let entry = ActivityEntry {
                course_id: self.course_content.course_id,
                course_name,
                module_id,
                module_name,
                section_name,
                action: action.to_string(),
                timestamp: chrono::Utc::now().timestamp(),
            };
            let _ = self.storage.record_activity(&entry);
            if let Ok(ra) = self.storage.recent_activity(5) {
                self.courses.recent_activity = ra;
            }
        }
    }

    fn download_file(&self, module_id: u64, url: String, save_path: PathBuf) {
        let token = self.token.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let full_url = crate::api::with_token(&url, &token);
            let result = async {
                let resp = reqwest::get(&full_url).await.and_then(|r| r.error_for_status()).map_err(crate::api::no_url)?;
                let is_json = resp.headers().get("content-type").and_then(|c| c.to_str().ok()).is_some_and(|c| c.starts_with("application/json"));
                let bytes = resp.bytes().await.map_err(crate::api::no_url)?;
                // Moodle sends its errors as "files" too. Don't save one under the name of the lecture notes.
                if is_json && !save_path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                    anyhow::bail!("Moodle didn't give this file. Refresh the course and try again.");
                }
                if let Some(parent) = save_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&save_path, &bytes)?;
                Ok::<_, anyhow::Error>(save_path.clone())
            }.await;
            match result {
                Ok(path) => { let _ = tx.send(AppMsg::FileDownloaded { module_id, path }); }
                Err(e) => { let _ = tx.send(AppMsg::FileDownloadFailed { module_id, error: e.to_string() }); }
            }
        });
    }

    fn flush_course_timer(&mut self) {
        if let (Some(id), Some(since)) = (self.focused_course, self.focus_since.take()) {
            let secs = since.elapsed().as_secs();
            self.storage.add_course_time(id, secs).ok();
            if let Ok(m) = self.storage.get_course_metrics(id) {
                self.courses.metrics.insert(id, m);
            }
        }
        self.focused_course = None;
    }

    fn on_course_event(&mut self, ev: CoursesEvent) {
        match ev {
            CoursesEvent::Selected(id) => {
                self.flush_course_timer();
                self.focused_course = Some(id);
                self.focus_since = Some(Instant::now());
                self.storage.record_course_open(id).ok();
                if let Ok(m) = self.storage.get_course_metrics(id) {
                    self.courses.metrics.insert(id, m);
                }
                
                // Load course content
                self.course_content.course_id = id;
                self.course_content.course_shortname = self.courses.courses.iter()
                    .find(|c| c.id == id)
                    .map(|c| c.shortname.clone())
                    .unwrap_or_default();
                self.course_content.sections.clear();
                self.course_content.loading = true;
                self.course_content.needs_scroll = true;
                self.course_content.download_states.clear();
                // Load recent changes for What's New panel, then mark seen
                if let Ok(rc) = self.storage.recent_changes(id, 20) {
                    self.course_content.recent_changes = rc;
                    self.course_content.show_changes = !self.course_content.recent_changes.is_empty();
                }
                let _ = self.storage.mark_changes_seen(id);
                self.courses.change_counts.remove(&id);
                // Load from cache first (stale-while-revalidate)
                if let Ok(Some(json)) = self.storage.load_cache(&format!("course_content_{id}")) {
                    if let Ok(v) = serde_json::from_str::<Vec<crate::api::types::CourseSection>>(&json) {
                        self.course_content.sections = v;
                        self.course_content.loading = false;
                    }
                }
                self.fetch_course_content(id);
            }
            CoursesEvent::Deselected => {
                self.flush_course_timer();
                self.course_content.course_id = 0;
                self.course_content.sections.clear();
                self.course_content.expanded_change_ids.clear();
                self.show_diff_history = false;
            }
        }
    }

    /// The student pressed "Log out", so the saved password goes too.
    fn log_out(&mut self) {
        let (base, username) = (crate::api::base(), self.storage.get("username").ok().flatten().unwrap_or_default());
        if !username.is_empty() { std::thread::spawn(move || saved_password(&base, &username).and_then(|e| e.delete_credential()).ok()); }
        self.do_logout();
    }

    fn do_logout(&mut self) {
        self.flush_course_timer();
        self.storage.clear_session().ok();
        self.storage.clear_cache().ok();
        self.storage.clear_telemetry().ok();
        self.token.clear();
        self.private_token.clear();
        self.userid = 0;
        self.fullname.clear();
        self.student_year = None;
        self.courses = CoursesScreen::default();
        self.assignments = AssignmentsScreen::default();
        self.assignment_detail = AssignmentDetailScreen::default();
        self.calendar = CalendarScreen::default();
        self.notifications = NotificationsScreen::default();
        self.grades = GradesScreen::default();
        self.profile = ProfileScreen::default();
        let school = self.login.school.clone();
        self.storage.set("moodle_base", &school.base).ok();
        self.storage.set("school_name", &school.name).ok();
        self.login = LoginScreen { school, ..Default::default() };
        self.announcements = Default::default();
        self.announcements_loaded = false;
        self.active_tab = Tab::Courses;
        self.assignments_loaded = false;
        self.calendar_loaded = false;
        self.notifications_loaded = false;
        self.grades_loaded = false;
        self.profile_loaded = false;
        self.screen = Screen::Login;
    }

    fn show_menu(&mut self, ctx: &egui::Context) {
        use crate::theme;
        let mut go = None;
        egui::SidePanel::left("menu").resizable(false).exact_width(188.0)
            .frame(egui::Frame::none().fill(theme::SIDE).inner_margin(egui::Margin::symmetric(10.0, 14.0)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Campus LMS").size(17.0).family(theme::strong()).color(theme::BRAND));
                });
                ui.add_space(12.0);
                let changes: u64 = self.courses.change_counts.values().map(|&n| n as u64).sum();
                let unread = self.notifications.unread_count as u64;
                let count = |tab: Tab| match tab { Tab::Changes => changes, Tab::Notifications => unread, _ => 0 };
                for group in [DAILY, NEWS] {
                    for &tab in group {
                        if theme::menu_item(ui, tab.icon(), tab.label(), count(tab), self.active_tab == tab) { go = Some(tab); }
                    }
                    ui.add_space(14.0);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    if theme::menu_item(ui, egui_phosphor::regular::SIGN_OUT, "Log out", 0, false) { self.log_out(); }
                    if theme::menu_item(ui, egui_phosphor::regular::GEAR, "Settings", 0, self.show_settings) { self.show_settings = !self.show_settings; }
                    for &tab in MORE.iter().rev() {
                        if theme::menu_item(ui, tab.icon(), tab.label(), 0, self.active_tab == tab) { go = Some(tab); }
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&self.fullname).size(13.0)).truncate());
                            if let Some(year) = self.student_year { ui.label(egui::RichText::new(year_label(year)).size(12.0).color(crate::theme::SOFT)); }
                        });
                    });
                });
            });
        let Some(tab) = go else { return };
        self.problem = None;
            if self.active_tab == Tab::Courses && tab != Tab::Courses {
                self.flush_course_timer();
                self.courses.selected_course = None;
            }
            self.active_tab = tab;
            match tab {
                Tab::Announcements if !self.announcements_loaded => {
                    self.announcements_loaded = true;
                    self.fetch_announcements();
                }
                Tab::Assignments if !self.assignments_loaded => {
                    self.assignments_loaded = true;
                    self.fetch_assignments();
                }
                Tab::Calendar if !self.calendar_loaded => {
                    self.calendar_loaded = true;
                    self.fetch_calendar();
                }
                Tab::Notifications if !self.notifications_loaded => {
                    self.notifications_loaded = true;
                    self.fetch_notifications();
                }
                Tab::Grades if !self.grades_loaded => {
                    self.grades_loaded = true;
                    self.fetch_grades_overview();
                }
                Tab::Profile if !self.profile_loaded => {
                    self.profile_loaded = true;
                    self.fetch_profile();
                }
                _ => {}
            }
    }

    fn show_settings_panel(&mut self, ctx: &egui::Context) {
        if !self.show_settings { return; }
        egui::Window::new("Settings")
            .collapsible(false)
            .resizable(false)
            .default_width(340.0)
            .anchor(egui::Align2::RIGHT_TOP, [-10.0, 40.0])
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("Background Notifications").strong());
                ui.separator();
                ui.add_space(4.0);

                let status = self.daemon_status.get_or_insert_with(background::daemon_status);

                if status.is_dev_binary {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_premultiplied(80, 40, 0, 200))
                        .rounding(4.0)
                        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(egui::RichText::new(
                                "Dev binary detected. Autostart won't survive a recompile.\n\
                                 Build with `cargo build --release` and copy the binary to a \
                                 stable path (e.g. ~/.local/bin/campus-lms) first.")
                                .size(10.5).color(egui::Color32::from_rgb(255, 200, 100)));
                        });
                    ui.add_space(6.0);
                }

                let prev = self.bg_enabled;
                ui.checkbox(&mut self.bg_enabled, "Run notification daemon on login");
                if self.bg_enabled != prev {
                    if self.bg_enabled {
                        match background::create_autostart() {
                            Ok(()) => {
                                self.autostart_error = None;
                                let tx_bg: std::sync::mpsc::Sender<u64> = {
                                    let (s, r) = std::sync::mpsc::channel::<u64>();
                                    let tx = self.tx.clone();
                                    std::thread::spawn(move || {
                                        for count in r { let _ = tx.send(AppMsg::NewNotifications(count)); }
                                    });
                                    s
                                };
                                background::spawn_poller(self.token.clone(), self.userid, tx_bg);
                            }
                            Err(e) => {
                                self.bg_enabled = false;
                                self.autostart_error = Some(e.to_string());
                            }
                        }
                    } else {
                        background::remove_autostart();
                        self.autostart_error = None;
                    }
                    self.daemon_status = Some(background::daemon_status());
                }

                if let Some(err) = &self.autostart_error {
                    ui.add_space(2.0);
                    ui.colored_label(crate::theme::RED, err);
                }

                ui.add_space(8.0);
                ui.label(egui::RichText::new("Daemon Status").strong().size(12.0));
                ui.separator();

                let status = self.daemon_status.get_or_insert_with(background::daemon_status);
                ui.label(format!("Desktop file: {}",
                    if status.desktop_file_exists { "exists" } else { "not found" }));
                if status.desktop_file_exists {
                    if status.paths_match {
                        ui.colored_label(egui::Color32::from_rgb(80, 200, 80),
                            "Binary path matches current exe ✓");
                    } else {
                        ui.colored_label(crate::theme::RED,
                            "Binary path MISMATCH — autostart points to stale binary");
                    }
                    if let Some(exe) = &status.desktop_exe_path.clone() {
                        ui.label(egui::RichText::new(format!(".desktop exe: {exe}"))
                            .size(10.0).monospace().color(crate::theme::SOFT));
                    }
                }
                ui.label(egui::RichText::new(format!("Current exe: {}", status.current_exe_path.clone()))
                    .size(10.0).monospace().color(crate::theme::SOFT));

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Test Notification").clicked() {
                        background::desktop_notify("Campus LMS — Test", "Desktop notifications are working.");
                    }
                    if ui.button("Refresh status").clicked() {
                        self.daemon_status = Some(background::daemon_status());
                    }
                });

                ui.add_space(8.0);
                ui.label(egui::RichText::new(
                    "Alternatively (if installed via AUR/package manager): \
                     `systemctl --user enable --now campus-lms-daemon`")
                    .size(10.5).color(crate::theme::SOFT));

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Your school").strong());
                ui.add_space(4.0);
                ui.label(&self.login.school.name);
                ui.label(egui::RichText::new(&self.login.school.base).size(12.0).color(crate::theme::SOFT));
                ui.label(egui::RichText::new("To use another school, log out and choose it on the login page.").size(12.0).color(crate::theme::SOFT));
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Diff tracking data").strong().size(11.0));
                ui.add_space(2.0);
                ui.label(egui::RichText::new(
                    "Clears all stored fingerprints and recorded changes.\nUse this to restart diff tracking or for clean testing.")
                    .size(10.0).color(crate::theme::SOFT));
                ui.add_space(4.0);
                if ui.button("Clear diff data").clicked() {
                    self.storage.clear_telemetry().ok();
                    self.changes_feed_loaded = false;
                    self.changes_feed = ChangesFeedScreen::default();
                    self.log(LogEntry::info("system", "Diff tracking data cleared (fingerprints + changes reset)"));
                }

                ui.add_space(10.0);
                if ui.button("Close").clicked() { self.show_settings = false; }
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(msg) = self.rx.try_recv() {
            use crate::theme::loaded;
            match &msg {
                AppMsg::LoginOk { .. } => for w in ["courses", "announcements", "assignments", "calendar", "notifications", "grades"] { crate::theme::forget(ctx, w); },
                AppMsg::CoursesLoaded(_) => loaded(ctx, "courses"),
                AppMsg::AnnouncementsLoaded(_) => loaded(ctx, "announcements"),
                AppMsg::AssignmentsLoaded(_) => loaded(ctx, "assignments"),
                AppMsg::CalendarLoaded(_) => loaded(ctx, "calendar"),
                AppMsg::NotificationsLoaded(_) => loaded(ctx, "notifications"),
                AppMsg::GradeOverviewLoaded(_) => loaded(ctx, "grades"),
                _ => {}
            }
            match msg {
                AppMsg::LoadFailed(what, why) => {
                    self.log(LogEntry::error("system", format!("Could not load {what}: {why}")));
                    crate::theme::failed(ctx, what, &why);
                    self.problem = Some((what, format!("Could not load {what}. Click the menu again to retry.")));
                    // So a click on the menu asks again.
                    match what {
                        "announcements" => self.announcements_loaded = false,
                        "assignments" => self.assignments_loaded = false,
                        "calendar" => self.calendar_loaded = false,
                        "notifications" => self.notifications_loaded = false,
                        "grades" => self.grades_loaded = false,
                        "profile" => self.profile_loaded = false,
                        _ => {}
                    }
                    ctx.request_repaint();
                }
                AppMsg::LoginOk { token, private_token, info } => {
                    self.log(LogEntry::success("auth", format!("Logged in as {} (uid {})", info.fullname, info.userid)));
                    self.storage.set("token", &token).ok();
                    self.storage.set("private_token", &private_token).ok();
                    self.storage.set("userid", &info.userid.to_string()).ok();
                    self.storage.set("fullname", &info.fullname).ok();
                    let school = self.login.school.clone();
                    self.storage.set("moodle_base", &school.base).ok();
                    self.storage.set("school_name", &school.name).ok();
                    let (username, password) = (self.login.username.clone(), std::mem::take(&mut self.login.password));
                    // Nobody typed anything when the app renewed an old login by itself. Then the saved ones stay.
                    if !username.is_empty() {
                        self.storage.set("username", &username).ok();
                        std::thread::spawn(move || saved_password(&school.base, &username).and_then(|e| e.set_password(&password)).ok());
                    }
                    self.token = token.clone();
                    self.private_token = private_token.clone();
                    self.userid = info.userid;
                    self.fullname = info.fullname;
                    self.login.loading = false;
                    self.screen = Screen::Main;
                    self.show_bg_suggestion = !self.bg_enabled;
                    let tx = self.tx.clone();
                    let t2 = token.clone();
                    let uid = self.userid;
                    tokio::spawn(async move {
                        let _ = tx.send(match MoodleClient::new(t2).enrolled_courses(uid).await {
                            Ok(c) => AppMsg::CoursesLoaded(c),
                            Err(e) => AppMsg::LoadFailed("courses", e.to_string()),
                        });
                    });
                    ctx.request_repaint();
                }
                AppMsg::SchoolFound(school) => {
                    self.login.found(school);
                    ctx.request_repaint();
                }
                AppMsg::LoginErr(err) => {
                    self.log(LogEntry::error("auth", format!("Login failed: {}", err)));
                    self.login.error = Some(err);
                    self.login.loading = false;
                    ctx.request_repaint();
                }
                AppMsg::CoursesLoaded(courses) => {
                    self.log(LogEntry::info("system", format!("Loaded {} courses", courses.len())));
                    self.student_year = infer_student_year(&courses);
                    for c in &courses {
                        if let Ok(m) = self.storage.get_course_metrics(c.id) {
                            if m.0 > 0 || m.1 > 0 { self.courses.metrics.insert(c.id, m); }
                        }
                    }
                    // Populate grades course list for overview display
                    self.grades.course_list = courses.iter()
                        .map(|c| (c.id, c.fullname.clone(), c.shortname.clone()))
                        .collect();
                    // Populate profile dept breakdown
                    let mut dept_map: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
                    for c in &courses {
                        if let Some(d) = parse_dept(&c.shortname) {
                            *dept_map.entry(d).or_insert(0) += 1;
                        }
                    }
                    let mut dept_counts: Vec<(String, usize)> = dept_map.into_iter().collect();
                    dept_counts.sort_by_key(|(d, _)| d.clone());
                    self.profile.dept_counts = dept_counts;
                    self.profile.student_year = self.student_year;
                    self.courses.courses = courses;
                    self.apply_year_defaults();
                    if let Ok(json) = serde_json::to_string(&self.courses.courses) {
                        let _ = self.storage.save_cache("courses", &json);
                    }
                    // Both ask per course, so a click before the courses were here got nothing.
                    if self.courses.courses.is_empty() {
                        crate::theme::loaded(ctx, "assignments");
                        crate::theme::loaded(ctx, "announcements");
                    }
                    // The calendar and the line at the bottom show the deadlines too, so they don't wait for a click.
                    self.assignments_loaded = true;
                    self.fetch_assignments();
                    if self.announcements_loaded { self.fetch_announcements(); }
                    ctx.request_repaint();
                }
                AppMsg::CourseContentLoaded { course_id, sections } => {
                    let course_label = self.courses.courses.iter()
                        .find(|c| c.id == course_id)
                        .map(|c| c.shortname.clone())
                        .unwrap_or_else(|| format!("#{}", course_id));
                    self.log(LogEntry::info("diff", format!("Fetched content for {} ({} sections)", course_label, sections.len())));

                    // Diff against fingerprints to detect changes
                    let stored_mods = self.storage.load_fingerprints(course_id).unwrap_or_default();
                    let stored_secs = self.storage.load_section_fingerprints(course_id).unwrap_or_default();
                    
                    let first_run = stored_mods.is_empty() && stored_secs.is_empty();
                    let (changes, new_mods, new_secs, rem_mods, rem_secs) = 
                        crate::telemetry::diff_content(course_id, &sections, &stored_mods, &stored_secs);
                    
                    if first_run {
                        self.log(LogEntry::info("diff", format!("{}: first visit — fingerprints seeded ({} modules), no diffs yet", course_label, new_mods.len())));
                    } else if changes.is_empty() {
                        self.log(LogEntry::info("diff", format!("{}: no changes detected", course_label)));
                    } else {
                        let types: Vec<String> = changes.iter().map(|c| format!("{} ({})", c.module_name, c.change_type)).collect();
                        self.log(LogEntry::success("diff", format!("{}: {} change(s) detected — {}", course_label, changes.len(), types.join(", "))));
                    }

                    if !changes.is_empty() {
                        let _ = self.storage.save_changes(&changes);
                        self.changes_feed_loaded = false; // force refresh of Changes tab
                        if let Ok(counts) = self.storage.unseen_change_counts() {
                            self.courses.change_counts = counts;
                        }
                        // If currently viewing this course, refresh What's New panel
                        if self.course_content.course_id == course_id {
                            if let Ok(rc) = self.storage.recent_changes(course_id, 20) {
                                self.course_content.recent_changes = rc;
                                self.course_content.show_changes = true;
                            }
                            // Re-mark seen since user is actively looking at it
                            let _ = self.storage.mark_changes_seen(course_id);
                            self.courses.change_counts.remove(&course_id);
                        }
                    }
                    let _ = self.storage.upsert_fingerprints(course_id, &new_mods);
                    let _ = self.storage.upsert_section_fingerprints(course_id, &new_secs);
                    let _ = self.storage.delete_fingerprints(&rem_mods);
                    let _ = self.storage.delete_section_fingerprints(&rem_secs);

                    if self.course_content.course_id == course_id {
                        if let Ok(json) = serde_json::to_string(&sections) {
                            let _ = self.storage.save_cache(&format!("course_content_{course_id}"), &json);
                        }
                        self.course_content.sections = sections;
                        self.course_content.loading = false;
                    }
                    ctx.request_repaint();
                }
                AppMsg::AnnouncementsLoaded(ann) => {
                    self.announcements.announcements = ann;
                    if let Ok(json) = serde_json::to_string(&self.announcements.announcements) {
                        let _ = self.storage.save_cache("announcements", &json);
                    }
                    // Feed announcements into calendar
                    self.calendar.announcement_events = self.announcements.announcements.iter()
                        .map(|a| CalendarEvent {
                            id: a.discussion.id,
                            name: a.discussion.name.clone(),
                            description: Some(a.discussion.message.clone()),
                            timestart: a.discussion.timecreated,
                            timesort: a.discussion.timecreated,
                            courseid: a.course_id,
                            coursename: Some(a.course_name.clone()),
                            modulename: Some("announcement".into()),
                            eventtype: Some("announcement".into()), course: None,
                        }).collect();
                    ctx.request_repaint();
                }
                AppMsg::AssignmentsLoaded(r) => {
                    self.assignments.courses = r.courses;
                    if let Ok(json) = serde_json::to_string(&self.assignments.courses) {
                        let _ = self.storage.save_cache("assignments", &json);
                    }
                    // Feed assignment due dates into calendar (full replace)
                    self.calendar.assignment_events = self.assignments.courses.iter()
                        .flat_map(|c| c.assignments.iter().filter(|a| a.duedate > 0).map(move |a| CalendarEvent {
                            id: a.id,
                            name: format!("{}: {}", c.shortname, a.name),
                            description: a.intro.clone(),
                            timestart: a.duedate,
                            timesort: a.duedate,
                            courseid: c.id,
                            coursename: Some(c.fullname.clone()),
                            modulename: Some("assign".into()),
                            eventtype: Some("due".into()), course: None,
                        }))
                        .collect();
                    ctx.request_repaint();
                }
                AppMsg::AssignmentStatusLoaded { assign_id, status } => {
                    self.assignments.loading_statuses.remove(&assign_id);
                    if self.assignment_detail.assignment.as_ref().map(|a| a.id) == Some(assign_id) {
                        self.assignment_detail.status = Some(status.clone());
                        self.assignment_detail.loading_status = false;
                    }
                    self.assignments.submission_statuses.insert(assign_id, status);
                    ctx.request_repaint();
                }
                AppMsg::CalendarLoaded(r) => {
                    // Assignments are already in the calendar, from their own list.
                    self.calendar.events = r.events.into_iter().filter(|e| e.modulename.as_deref() != Some("assign")).collect();
                    if let Ok(json) = serde_json::to_string(&self.calendar.events) {
                        let _ = self.storage.save_cache("calendar", &json);
                    }
                    ctx.request_repaint();
                }
                AppMsg::NotificationsLoaded(r) => {
                    self.log(LogEntry::info("notification", format!("Notifications loaded: {} unread", r.unreadcount)));
                    self.notifications.unread_count = r.unreadcount;
                    self.notifications.notifications = r.notifications;
                    if let Ok(json) = serde_json::to_string(&self.notifications.notifications) {
                        let _ = self.storage.save_cache("notifications", &json);
                    }
                    ctx.request_repaint();
                }
                AppMsg::UpdateAvailable(ver) => {
                    self.update_version = Some(ver);
                    ctx.request_repaint();
                }
                AppMsg::GradeOverviewLoaded(r) => {
                    self.grades.overview.clear();
                    for item in r.grades {
                        if let Some(g) = item.grade {
                            if !g.is_empty() {
                                self.grades.overview.insert(item.courseid, g);
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                AppMsg::GradesDetailLoaded(detail) => {
                    for ug in detail {
                        self.grades.detail_loading.remove(&ug.courseid);
                        if let Some(existing) = self.grades.grades.iter_mut().find(|g| g.courseid == ug.courseid) {
                            *existing = ug;
                        } else {
                            self.grades.grades.push(ug);
                        }
                    }
                    if let Ok(json) = serde_json::to_string(&self.grades.grades) {
                        let _ = self.storage.save_cache("grades", &json);
                    }
                    ctx.request_repaint();
                }
                AppMsg::ProfileLoaded(user) => {
                    self.profile.user = Some(user);
                    self.profile.student_year = self.student_year;
                    ctx.request_repaint();
                }
                AppMsg::OpenUrl(url) => {
                    let private_token = self.private_token.clone();
                    let token = self.token.clone();
                    tokio::spawn(async move {
                        fn pct_encode(s: &str) -> String {
                            s.bytes().map(|b| match b {
                                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9'
                                | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                                b => format!("%{:02X}", b),
                            }).collect()
                        }

                        // Protected file: append wstoken for direct download
                        let with = crate::api::with_token(&url, &token);
                        if with != url {
                            let _ = open::that(with);
                            return;
                        }

                        // Try autologin if private_token available
                        if !private_token.is_empty() {
                            let client = MoodleClient::new(token);
                            if let Ok(resp) = client.get_autologin_url(&private_token).await {
                                let _ = open::that(
                                    format!("{}&url={}", resp.autologinurl, pct_encode(&url)));
                                return;
                            }
                            eprintln!("autologin API failed, using wantsurl fallback");
                        }

                        // Open directly — Moodle redirects to login+back automatically when
                        // session is missing. wantsurl causes "already logged in" confirm dialog.
                        let _ = open::that(&url);
                    });
                }
                AppMsg::FileDownloaded { module_id, path } => {
                    self.log(LogEntry::success("download", format!("Downloaded: {}", path.display())));
                    self.course_content.download_states.insert(module_id, DownloadState::Done(path.clone()));
                    self.record_activity(module_id, "downloaded");
                    // Never start a program by itself. Show where it is instead.
                    let _ = if opens_safely(&path) { open::that(&path) } else { open::that(path.parent().unwrap_or(&path)) };
                    ctx.request_repaint();
                }
                AppMsg::FileDownloadFailed { module_id, error } => {
                    self.log(LogEntry::error("download", format!("Download failed (module {}): {}", module_id, error)));
                    self.course_content.download_states.insert(module_id, DownloadState::Error(error));
                    ctx.request_repaint();
                }
                AppMsg::NewNotifications(count) => {
                    self.log(LogEntry::success("notification", format!("Background poller: {} new Moodle notification(s) received", count)));
                    self.notifications.unread_count += count;
                    ctx.request_repaint();
                }
                AppMsg::FilePicked { assign_id, filename, data } => {
                    if self.assignment_detail.assignment.as_ref().map(|a| a.id) == Some(assign_id) {
                        self.assignment_detail.pending_file = Some((filename, data));
                        self.assignment_detail.own_work = false; // asked again for every file
                        self.assignment_detail.upload_state = UploadState::Idle;
                    }
                    ctx.request_repaint();
                }
                AppMsg::AssignmentUploadDone { assign_id } => {
                    self.log(LogEntry::success("upload", format!("Assignment {} submitted successfully", assign_id)));
                    if self.assignment_detail.assignment.as_ref().map(|a| a.id) == Some(assign_id) {
                        self.assignment_detail.upload_state = UploadState::Done;
                        self.assignment_detail.pending_file = None;
                        self.assignment_detail.loading_status = true;
                        self.fetch_assignment_status(assign_id);
                    }
                    self.assignments.submission_statuses.remove(&assign_id);
                    ctx.request_repaint();
                }
                AppMsg::AssignmentUploadFailed { assign_id, error } => {
                    self.log(LogEntry::error("upload", format!("Assignment {} upload failed: {}", assign_id, error)));
                    if self.assignment_detail.assignment.as_ref().map(|a| a.id) == Some(assign_id) {
                        // The code at the end, like "(submissionsclosed)", is for the log.
                        let plain = error.rsplit_once(" (").filter(|(_, c)| c.ends_with(')') && !c.contains(' ')).map(|(m, _)| m.to_string());
                        self.assignment_detail.upload_state = UploadState::Error(plain.unwrap_or(error));
                    }
                    ctx.request_repaint();
                }
                AppMsg::TokenExpired => {
                    self.log(LogEntry::warn("auth", "Session token expired — logged out"));
                    self.do_logout();
                    ctx.request_repaint();
                }
            }
        }

        // ── Status bar ───────────────────────────────────────────────────
        if matches!(self.screen, Screen::Main) {
            egui::TopBottomPanel::bottom("status_bar").frame(egui::Frame::none().fill(crate::theme::SIDE).inner_margin(egui::Margin::symmetric(14.0, 6.0))).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let now = chrono::Utc::now().timestamp();

                    if self.notifications.unread_count > 0 {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 180, 50),
                            format!("{} {} unread", egui_phosphor::regular::BELL, self.notifications.unread_count),
                        );
                        ui.separator();
                    }

                    let upcoming: Vec<_> = self.assignments.courses.iter()
                        .flat_map(|c| c.assignments.iter())
                        .filter(|a| a.duedate > now)
                        .collect();
                    if !upcoming.is_empty() {
                        ui.label(egui::RichText::new(format!("{} {} upcoming", egui_phosphor::regular::FILE_TEXT, upcoming.len()))
                            .size(12.0).color(crate::theme::SOFT));
                        ui.separator();
                    }

                    let mut soonest = upcoming.clone();
                    soonest.sort_by_key(|a| a.duedate);
                    if let Some(next) = soonest.first() {
                        let diff = next.duedate - now;
                        let (n, unit) = crate::screens::assignments::time_left(next.duedate, now);
                        let time_str = format!("{n} {unit}");
                        let color = if diff < 86400 {
                            crate::theme::ORANGE
                        } else {
                            crate::theme::SOFT
                        };
                        let short: String = next.name.chars().take(30).collect();
                        ui.label(egui::RichText::new(format!("{} Next: {} — {}", egui_phosphor::regular::CLOCK, short, time_str))
                            .size(12.0).color(color));
                    }

                    if let Some((_, problem)) = &self.problem { ui.label(egui::RichText::new(problem).size(12.0).color(crate::theme::RED)); }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(
                            chrono::Local::now().format("%H:%M").to_string()
                        ).size(11.0).color(crate::theme::SOFT));
                    });
                });
            });
        }

        match self.screen {
            Screen::Login => {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let event = self.login.show(ui);
                    if self.login.loading { return; }
                    if let Some(LoginEvent::Find(address)) = event {
                        let tx = self.tx.clone();
                        self.login.loading = true;
                        self.login.error = None;
                        tokio::spawn(async move {
                            let _ = tx.send(match crate::api::school::find(&address).await {
                                Ok(school) => AppMsg::SchoolFound(school),
                                Err(e) => AppMsg::LoginErr(e.to_string()),
                            });
                        });
                    } else if let Some(LoginEvent::SignIn) = event {
                        let base = self.login.school.base.clone();
                        crate::api::set_moodle_base(base.clone());
                        let username = self.login.username.clone();
                        let password = self.login.password.clone();
                        let tx = self.tx.clone();
                        self.login.loading = true;
                        self.login.error = None;
                        tokio::spawn(async move {
                            match MoodleClient::login(&base, &username, &password).await {
                                Ok((token, private_token, info)) => { let _ = tx.send(AppMsg::LoginOk { token, private_token, info }); }
                                Err(e) => { let _ = tx.send(AppMsg::LoginErr(e.to_string())); }
                            }
                        });
                    }
                });
            }
            Screen::Main => {
                self.show_menu(ctx);
                self.show_settings_panel(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(new_ver) = self.update_version.clone() {
                        let method = background::detect_install_method();
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(40, 80, 150))
                            .rounding(4.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let msg = match method {
                                        background::InstallMethod::PackageManager =>
                                            format!("🚀 New version available: {new_ver} — update via your package manager (e.g. `yay -Syu`)"),
                                        _ => format!("🚀 New version available: {new_ver}"),
                                    };
                                    ui.label(egui::RichText::new(msg)
                                        .color(egui::Color32::WHITE).strong());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let btn_label = match method {
                                            background::InstallMethod::PackageManager => "View Release Notes",
                                            _ => "Update Now",
                                        };
                                        if ui.button(btn_label).clicked() {
                                            self.tx.send(AppMsg::OpenUrl("https://github.com/Kenura-R-Gunarathna/campus-lms/releases/latest".to_string())).ok();
                                        }
                                        if ui.button("Dismiss").clicked() {
                                            self.update_version = None;
                                        }
                                    });
                                });
                            });
                        ui.add_space(4.0);
                    }

                    match self.active_tab {
                        Tab::Courses => {
                            if self.assignment_detail.assignment.is_some()
                                && self.assignment_detail.source == DetailSource::CourseContent {
                                if let Some(ev) = self.assignment_detail.show(ui) {
                                    self.handle_detail_event(ev);
                                }
                            } else if self.show_diff_history {
                                if let Some(DiffHistoryEvent::Back) = self.diff_history.show(ui) {
                                    self.show_diff_history = false;
                                }
                            } else if let Some(selected_id) = self.courses.selected_course {
                                let name = self.courses.courses.iter()
                                    .find(|c| c.id == selected_id)
                                    .map(|c| c.fullname.clone())
                                    .unwrap_or_else(|| "Course".into());

                                egui::TopBottomPanel::top("course_content_top").show_inside(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui.button("⬅ Back").clicked() {
                                            self.on_course_event(CoursesEvent::Deselected);
                                            self.courses.selected_course = None;
                                        }
                                        ui.label(egui::RichText::new(decode_html(&name)).size(16.0).strong());
                                    });
                                });
                                egui::CentralPanel::default().show_inside(ui, |ui| {
                                    match self.course_content.show(ui) {
                                        Some(CourseContentEvent::OpenUrl { url, module_id }) => {
                                            self.record_activity(module_id, "opened");
                                            let _ = self.tx.send(AppMsg::OpenUrl(url));
                                        }
                                        Some(CourseContentEvent::Download { module_id, url, save_path }) => {
                                            self.course_content.download_states.insert(module_id, DownloadState::Downloading);
                                            self.download_file(module_id, url, save_path);
                                        }
                                        Some(CourseContentEvent::OpenFile(path)) => {
                                            let mid = self.course_content.download_states.iter()
                                                .find_map(|(id, ds)| match ds {
                                                    DownloadState::Done(p) if *p == path => Some(*id),
                                                    _ => None,
                                                });
                                            if let Some(mid) = mid { self.record_activity(mid, "opened"); }
                                            let _ = open::that(&path);
                                        }
                                        Some(CourseContentEvent::OpenAssignment { cmid }) => {
                                            let found = self.assignments.courses.iter()
                                                .flat_map(|c| c.assignments.iter().map(move |a| (a, c.fullname.clone())))
                                                .find(|(a, _)| a.cmid == cmid)
                                                .map(|(a, cn)| (a.clone(), cn));
                                            if let Some((assign, course_name)) = found {
                                                self.open_assignment_detail(assign, course_name, DetailSource::CourseContent);
                                            } else {
                                                if !self.assignments_loaded {
                                                    self.assignments_loaded = true;
                                                    self.fetch_assignments();
                                                }
                                                let url = format!("{}/mod/assign/view.php?id={cmid}", crate::api::base());
                                                let _ = self.tx.send(AppMsg::OpenUrl(url));
                                            }
                                        }
                                        Some(CourseContentEvent::ShowFolder(path)) => {
                                            let folder = path.parent()
                                                .map(|p| p.to_path_buf())
                                                .unwrap_or(path);
                                            let _ = open::that(&folder);
                                        }
                                        Some(CourseContentEvent::OpenDiffHistory) => {
                                            let course_id = self.course_content.course_id;
                                            let course_name = self.courses.courses.iter()
                                                .find(|c| c.id == course_id)
                                                .map(|c| c.shortname.clone())
                                                .unwrap_or_default();
                                            if let Ok(all) = self.storage.changes_by_course_all(course_id) {
                                                let groups = group_into_snapshots(all);
                                                let last = groups.len().checked_sub(1);
                                                self.diff_history = DiffHistoryScreen {
                                                    _course_id: course_id,
                                                    course_name,
                                                    selected_group: last,
                                                    groups,
                                                    ..DiffHistoryScreen::default()
                                                };
                                                self.show_diff_history = true;
                                            }
                                        }
                                        None => {}
                                    }
                                });
                            } else {
                                if let Some(ev) = self.courses.show(ui) { self.on_course_event(ev); }
                            }
                        }
                        Tab::Changes => {
                            if !self.changes_feed_loaded {
                                if let Ok(changes) = self.storage.all_recent_changes(200) {
                                    let course_names: std::collections::HashMap<u64, String> =
                                        self.courses.courses.iter()
                                            .map(|c| (c.id, c.fullname.clone()))
                                            .collect();
                                    self.changes_feed.load(changes, course_names);
                                    self.changes_feed_loaded = true;
                                }
                            }
                            self.changes_feed.show(ui);
                        }
                        Tab::Log => {
                            let entries = &self.log_entries;
                            // need to pass borrow — clone ref through local
                            let entries_ref: &[LogEntry] = entries;
                            self.activity_log_screen.show(ui, entries_ref);
                        }
                        Tab::Announcements => { self.announcements.show(ui); }
                        Tab::Assignments  => {
                            use crate::screens::assignments::AssignmentsEvent;
                            if self.assignment_detail.assignment.is_some()
                                && self.assignment_detail.source == DetailSource::Assignments {
                                if let Some(ev) = self.assignment_detail.show(ui) {
                                    self.handle_detail_event(ev);
                                }
                            } else if let Some(ev) = self.assignments.show(ui) {
                                match ev {
                                    AssignmentsEvent::RequestStatus(id) => {
                                        self.assignments.loading_statuses.insert(id);
                                        self.fetch_assignment_status(id);
                                    }
                                    AssignmentsEvent::OpenDetail { assign, course_name } => {
                                        self.open_assignment_detail(assign, course_name, DetailSource::Assignments);
                                    }
                                }
                            }
                        }
                        Tab::Calendar     => {
                            use crate::screens::calendar::CalendarScreenEvent;
                            if let Some(ev) = self.calendar.show(ui) {
                                match ev {
                                    CalendarScreenEvent::DeletePersonal(id) => {
                                        self.calendar.personal_events.retain(|e| e.id != id);
                                    }
                                }
                            }
                        }
                        Tab::Notifications => {
                            use crate::screens::notifications::NotificationsEvent;
                            if let Some(NotificationsEvent::OpenUrl(url)) = self.notifications.show(ui) {
                                let _ = self.tx.send(AppMsg::OpenUrl(url));
                            }
                        }
                        Tab::Grades => {
                            if let Some(cid) = self.grades.show(ui) {
                                if !self.grades.detail_loading.contains(&cid) {
                                    self.grades.detail_loading.insert(cid);
                                    self.fetch_course_grades(cid);
                                }
                            }
                        }
                        Tab::Profile => { self.profile.show(ui); }
                    }

                    if self.show_bg_suggestion {
                        let mut open = true;
                        egui::Window::new("💡 Recommended")
                            .open(&mut open)
                            .anchor(egui::Align2::RIGHT_BOTTOM, egui::Vec2::new(-20.0, -20.0))
                            .resizable(false)
                            .collapsible(false)
                            .show(ui.ctx(), |ui| {
                                ui.set_max_width(220.0);
                                ui.label("Enable background notifications to stay updated without keeping the app open.");
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Enable now").clicked() {
                                        self.bg_enabled = true;
                                        let _ = background::create_autostart();
                                        self.show_bg_suggestion = false;
                                    }
                                    if ui.button("Later").clicked() {
                                        self.show_bg_suggestion = false;
                                    }
                                });
                            });
                        if !open { self.show_bg_suggestion = false; }
                    }
                });
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_course_timer();
    }
}

/// Documents, pictures, sound and video open after a download. Anything that could run code does not.
fn opens_safely(path: &std::path::Path) -> bool {
    const FINE: &[&str] = &["pdf", "txt", "md", "csv", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "odt", "odp", "ods", "rtf", "epub", "png", "jpg", "jpeg", "gif", "webp", "bmp", "mp3", "m4a", "wav", "ogg", "flac", "mp4", "webm", "mkv", "mov", "avi", "zip"];
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| FINE.contains(&e.to_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real password store of this computer, so it only runs when asked for.
    #[test]
    #[ignore]
    fn passwords_are_really_saved() {
        let entry = || saved_password("https://campus-lms.test", "campus-lms-test").unwrap();
        entry().set_password("a secret").unwrap();
        let read = entry().get_password();
        entry().delete_credential().unwrap();
        assert_eq!(read.unwrap(), "a secret");
        assert!(entry().get_password().is_err());
    }
}
