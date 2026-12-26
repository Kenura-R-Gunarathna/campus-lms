pub mod school;
pub mod types;

use anyhow::{anyhow, bail};
use reqwest::Client;
use types::*;

pub const DEFAULT_BASE: &str = "https://sci.cmb.ac.lk/lms";

static RUNTIME_BASE: std::sync::OnceLock<std::sync::RwLock<String>> = std::sync::OnceLock::new();

pub fn base() -> String {
    RUNTIME_BASE.get_or_init(|| {
        let v = std::env::var("CAMPUS_LMS_BASE_URL")
            .unwrap_or_else(|_| DEFAULT_BASE.into());
        std::sync::RwLock::new(v)
    }).read().unwrap().clone()
}

pub fn set_moodle_base(url: String) {
    let lock = RUNTIME_BASE.get_or_init(|| std::sync::RwLock::new(url.clone()));
    *lock.write().unwrap() = url;
}

/// Request errors carry the full address, and ours has the student's secret key in it. Never show or log that.
pub fn no_url(e: reqwest::Error) -> reqwest::Error { e.without_url() }

/// Moodle answers "200 OK" even when it refuses something, and says so in the text.
fn moodle_error(text: &str) -> anyhow::Result<()> {
    if !text.trim_start().starts_with('{') { return Ok(()); }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return Ok(()) };
    let word = |k: &str| v.get(k).and_then(|m| m.as_str()).unwrap_or_default().to_string();
    if v.get("exception").is_some() || v.get("errorcode").is_some_and(|c| !c.is_null()) {
        let (message, code) = (word("message"), word("errorcode"));
        let message = if message.is_empty() { word("error") } else { message };
        bail!("{} ({code})", if message.is_empty() { "Moodle refused this" } else { &message });
    }
    Ok(())
}

/// Sends a request and reads the answer, or gives Moodle's own reason.
async fn call<T: serde::de::DeserializeOwned>(req: reqwest::RequestBuilder) -> anyhow::Result<T> {
    let text = req.send().await.map_err(no_url)?.text().await.map_err(no_url)?;
    moodle_error(&text)?;
    serde_json::from_str(&text).map_err(|e| anyhow!("Moodle sent something this app doesn't understand: {e}"))
}

/// Signing in has its own kind of error, which login() reads.
async fn plain<T: serde::de::DeserializeOwned>(req: reqwest::RequestBuilder) -> anyhow::Result<T> {
    Ok(req.send().await.map_err(no_url)?.json().await.map_err(no_url)?)
}

/// mod_assign answers [] when it worked, and a list of warnings when it did not.
fn refused(resp: &serde_json::Value) -> anyhow::Result<()> {
    match resp.as_array().and_then(|l| l.first()) {
        None => Ok(()),
        Some(w) => bail!("{}", w.get("message").or_else(|| w.get("item")).and_then(|m| m.as_str()).unwrap_or("Moodle refused this")),
    }
}

/// Adds the student's secret key to a file address, but only when the file is on our own Moodle. A lecturer's page
/// can link anywhere, and whoever gets the key can act as the student.
pub fn with_token(url: &str, token: &str) -> String {
    let ours = || -> Option<reqwest::Url> {
        let (mut u, base) = (reqwest::Url::parse(url).ok()?, reqwest::Url::parse(&base()).ok()?);
        let folder = format!("{}/", base.path().trim_end_matches('/'));
        let same = u.scheme() == base.scheme() && u.host_str() == base.host_str() && u.port_or_known_default() == base.port_or_known_default();
        if !same || !u.path().starts_with(&folder) || !u.path().contains("/pluginfile.php/") { return None; }
        if u.query_pairs().any(|(k, _)| k == "token") { return None; }
        u.query_pairs_mut().append_pair("token", token);
        Some(u)
    };
    if token.is_empty() { return url.to_string(); }
    ours().map(String::from).unwrap_or_else(|| url.to_string())
}

#[derive(Clone)]
pub struct MoodleClient {
    http: Client,
    /// Fixed when the client is made: a key is only ever sent to the school it came from.
    base: String,
    pub token: String,
}

impl MoodleClient {
    pub async fn login(base: &str, username: &str, password: &str) -> anyhow::Result<(String, String, SiteInfo)> {
        let http = Client::new();
        let resp: TokenResponse = plain(http
            .post(format!("{base}/login/token.php"))
            .form(&[
                ("username", username),
                ("password", password),
                ("service", "moodle_mobile_app"),
            ])).await?;

        if let Some(err) = resp.error { bail!("Login failed: {err}"); }
        let token = resp.token.ok_or_else(|| anyhow!("No token"))?;
        let private_token = resp.privatetoken.unwrap_or_default();
        let client = Self { http, base: base.into(), token: token.clone() };
        let info = client.site_info().await?;
        Ok((token, private_token, info))
    }

    pub fn new(token: String) -> Self {
        Self { http: Client::new(), base: base(), token }
    }

    fn base_params(&self, wsfunction: &str) -> Vec<(String, String)> {
        vec![
            ("wstoken".into(), self.token.clone()),
            ("wsfunction".into(), wsfunction.into()),
            ("moodlewsrestformat".into(), "json".into()),
        ]
    }

    pub async fn site_info(&self) -> anyhow::Result<SiteInfo> {
        let info: SiteInfo = call(self.http
            .get(format!("{}/webservice/rest/server.php", self.base))
            .query(&self.base_params("core_webservice_get_site_info"))).await?;
        if let Some(code) = &info.errorcode { bail!("token_invalid:{code}"); }
        Ok(info)
    }

    pub async fn get_autologin_url(&self, privatetoken: &str) -> anyhow::Result<AutoLoginResponse> {
        let mut p = self.base_params("tool_mobile_get_autologin_key");
        p.push(("privatetoken".into(), privatetoken.into()));
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }

    pub async fn enrolled_courses(&self, userid: u64) -> anyhow::Result<Vec<Course>> {
        let mut p = self.base_params("core_enrol_get_users_courses");
        p.push(("userid".into(), userid.to_string()));
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }

    pub async fn course_contents(&self, course_id: u64) -> anyhow::Result<Vec<CourseSection>> {
        // Try with returncontents=1; fall back silently if the course doesn't support it
        match self.fetch_sections(course_id, true).await {
            Err(e) if is_returncontents_error(&e) => self.fetch_sections(course_id, false).await,
            other => other,
        }
    }

    async fn fetch_sections(&self, course_id: u64, with_contents: bool) -> anyhow::Result<Vec<CourseSection>> {
        let mut p = self.base_params("core_course_get_contents");
        p.push(("courseid".into(), course_id.to_string()));
        if with_contents {
            p.push(("options[0][name]".into(), "returncontents".into()));
            p.push(("options[0][value]".into(), "1".into()));
        }
        let text = self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p).send().await.map_err(no_url)?.text().await.map_err(no_url)?;
        moodle_error(&text)?;
        serde_json::from_str::<Vec<CourseSection>>(&text).map_err(|e| {
            let snippet: String = text.chars().take(500).collect();
            anyhow::anyhow!("decode: {e} | {snippet}")
        })
    }

    pub async fn assignments(&self, course_ids: &[u64]) -> anyhow::Result<AssignmentsResponse> {
        let mut p = self.base_params("mod_assign_get_assignments");
        for (i, id) in course_ids.iter().enumerate() {
            p.push((format!("courseids[{i}]"), id.to_string()));
        }
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }

    pub async fn submission_status(&self, assign_id: u64) -> anyhow::Result<SubmissionStatusResponse> {
        let mut p = self.base_params("mod_assign_get_submission_status");
        p.push(("assignid".into(), assign_id.to_string()));
        let mut r: SubmissionStatusResponse = call(self.http.get(format!("{}/webservice/rest/server.php", self.base)).query(&p)).await?;
        if let Some(a) = &mut r.lastattempt { if let Some(team) = a.teamsubmission.take() { a.submission = Some(team); } }
        Ok(r)
    }

    pub async fn upload_file(&self, filename: &str, data: Vec<u8>) -> anyhow::Result<FileUploadResponse> {
        let part = reqwest::multipart::Part::bytes(data)
            .file_name(filename.to_string())
            .mime_str("application/octet-stream")?;
        let form = reqwest::multipart::Form::new()
            .text("token", self.token.clone())
            .text("filearea", "draft")
            .text("itemid", "0")
            .text("filepath", "/")
            .text("filename", filename.to_string())
            .part("file_1", part);
        let resp: serde_json::Value = call(self.http
            .post(format!("{}/webservice/upload.php", self.base))
            .multipart(form)).await?;
        // API returns an array with one item
        let item = resp.get(0).or_else(|| Some(&resp))
            .ok_or_else(|| anyhow::anyhow!("empty upload response"))?;
        let itemid = item.get("itemid").and_then(|v| v.as_u64()).unwrap_or(0);
        if itemid == 0 { bail!("Moodle did not accept the file"); }
        Ok(FileUploadResponse {
            itemid,
            filename: item.get("filename").and_then(|v| v.as_str()).unwrap_or(filename).to_string(),
        })
    }

    /// Uploads, saves and hands in, then asks Moodle whether it really is handed in. Its answer decides, because some
    /// assignments count as submitted when saved, and then refuse the second step.
    pub async fn hand_in(&self, assign_id: u64, filename: &str, data: Vec<u8>) -> anyhow::Result<()> {
        let before = self.submission_status(assign_id).await
            .map_err(|e| anyhow!("{e}. Nothing was sent, because the app could not see what you handed in before."))?;
        // Saving replaces everything, so text the student typed in the browser has to be sent back with the file.
        let typed = before.lastattempt.and_then(|a| a.submission).into_iter().flat_map(|s| s.plugins).flat_map(|p| p.editorfields)
            .find(|f| f.name == "onlinetext").map(|f| (f.text, f.format)).unwrap_or_default();
        if typed.0.contains("pluginfile.php") { bail!("Your typed answer has pictures in it, and this app would lose them. Add the file in the browser. Nothing was sent."); }
        let draft = self.upload_file(filename, data).await?;
        self.save_submission(assign_id, draft.itemid, typed).await?;
        let second = self.submit_for_grading(assign_id).await;
        let now = self.submission_status(assign_id).await
            .map_err(|e| anyhow!("Your file was sent, but Moodle didn't confirm it: {e}. Check it in the browser."))?;
        let submission = now.lastattempt.and_then(|a| a.submission);
        if submission.as_ref().is_some_and(|s| s.status == "submitted" && s.has_file(filename)) { return Ok(()); }
        let why = second.err().map(|e| format!(": {e}")).unwrap_or_default();
        match submission.map(|s| s.status) {
            Some(s) if s == "draft" => bail!("Your file is saved as a draft, but NOT handed in{why}. Finish it in the browser."),
            _ => bail!("Moodle did not take your file{why}. Try again, or use the browser."),
        }
    }

    /// Saves the uploaded file. An assignment that also takes typed text breaks inside Moodle when the text is missing,
    /// so it is always sent. Schools that switched typed text off completely don't know the field, and get only the file.
    async fn save_submission(&self, assign_id: u64, itemid: u64, (text, format): (String, u32)) -> anyhow::Result<()> {
        let mut p = self.base_params("mod_assign_save_submission");
        p.push(("assignmentid".into(), assign_id.to_string()));
        p.push(("plugindata[files_filemanager]".into(), itemid.to_string()));
        let file_only = p.clone();
        p.push(("plugindata[onlinetext_editor][text]".into(), text));
        p.push(("plugindata[onlinetext_editor][format]".into(), if format == 0 { 1 } else { format }.to_string()));
        p.push(("plugindata[onlinetext_editor][itemid]".into(), "0".into()));
        let url = format!("{}/webservice/rest/server.php", self.base);
        let resp: serde_json::Value = match call(self.http.post(&url).form(&p)).await {
            Err(e) if e.to_string().contains("(invalidparameter)") => call(self.http.post(&url).form(&file_only)).await?,
            r => r?,
        };
        refused(&resp)
    }

    /// Submit the saved draft for grading.
    pub async fn submit_for_grading(&self, assign_id: u64) -> anyhow::Result<()> {
        let mut p = self.base_params("mod_assign_submit_for_grading");
        p.push(("assignmentid".into(), assign_id.to_string()));
        p.push(("acceptsubmissionstatement".into(), "1".into()));
        let resp: serde_json::Value = call(self.http
            .post(format!("{}/webservice/rest/server.php", self.base))
            .form(&p)).await?;
        refused(&resp)
    }

    pub async fn forums_by_courses(&self, course_ids: &[u64]) -> anyhow::Result<Vec<Forum>> {
        let mut p = self.base_params("mod_forum_get_forums_by_courses");
        for (i, id) in course_ids.iter().enumerate() {
            p.push((format!("courseids[{i}]"), id.to_string()));
        }
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }

    pub async fn forum_discussions(&self, forum_id: u64) -> anyhow::Result<ForumDiscussionsResponse> {
        // The second name is for Moodle older than 3.7.
        let mut first = None;
        for name in ["mod_forum_get_forum_discussions", "mod_forum_get_forum_discussions_paginated"] {
            let mut p = self.base_params(name);
            p.push(("forumid".into(), forum_id.to_string()));
            p.push(("perpage".into(), "20".into()));
            match call(self.http.get(format!("{}/webservice/rest/server.php", self.base)).query(&p)).await {
                Ok(v) => return Ok(v),
                Err(e) => { first.get_or_insert(e); }
            }
        }
        Err(first.unwrap())
    }

    pub async fn calendar_events(&self, from: i64, to: i64) -> anyhow::Result<CalendarEventList> {
        const PAGE: usize = 50; // Moodle refuses more at a time
        let mut all = CalendarEventList { events: vec![] };
        for _ in 0..10 {
            let mut p = self.base_params("core_calendar_get_action_events_by_timesort");
            p.push(("timesortfrom".into(), from.to_string()));
            p.push(("timesortto".into(), to.to_string()));
            p.push(("limitnum".into(), PAGE.to_string()));
            if let Some(last) = all.events.last() { p.push(("aftereventid".into(), last.id.to_string())); }
            let page: CalendarEventList = call(self.http.get(format!("{}/webservice/rest/server.php", self.base)).query(&p)).await?;
            let n = page.events.len();
            all.events.extend(page.events.into_iter().map(|mut e| {
                if let Some(c) = e.course.take() { (e.courseid, e.coursename) = (c.id, Some(c.fullname)); }
                e
            }));
            if n < PAGE { break; }
        }
        Ok(all)
    }

    pub async fn notifications(&self, userid: u64, offset: u32) -> anyhow::Result<NotificationList> {
        let mut p = self.base_params("message_popup_get_popup_notifications");
        p.push(("useridto".into(), userid.to_string()));
        p.push(("offset".into(), offset.to_string()));
        p.push(("limit".into(), "50".into()));
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }

    pub async fn user_profile(&self, userid: u64) -> anyhow::Result<UserProfile> {
        let mut p = self.base_params("core_user_get_users_by_field");
        p.push(("field".into(), "id".into()));
        p.push(("values[0]".into(), userid.to_string()));
        let users: Vec<UserProfile> = call(self.http
            .get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await?;
        users.into_iter().next().ok_or_else(|| anyhow::anyhow!("Profile not found"))
    }

    pub async fn grades_overview(&self, userid: u64) -> anyhow::Result<GradeOverviewResponse> {
        let mut p = self.base_params("gradereport_overview_get_course_grades");
        p.push(("userid".into(), userid.to_string()));
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }

    pub async fn grades(&self, userid: u64, course_id: u64) -> anyhow::Result<GradeItemsResponse> {
        let mut p = self.base_params("gradereport_user_get_grade_items");
        p.push(("userid".into(), userid.to_string()));
        p.push(("courseid".into(), course_id.to_string()));
        call(self.http.get(format!("{}/webservice/rest/server.php", self.base))
            .query(&p)).await
    }
}

pub fn is_token_error(e: &anyhow::Error) -> bool {
    let s = e.to_string();
    s.contains("token_invalid") || s.contains("invalidtoken") || s.contains("Invalid token")
}

fn is_returncontents_error(e: &anyhow::Error) -> bool {
    let s = e.to_string();
    s.contains("returncontents") || s.contains("param") && s.contains("invalid")
}

#[cfg(test)]
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(()); // the Moodle address is shared

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A pretend Moodle: the first word that is in the request decides the answer.
    fn moodle(answers: Vec<(&'static str, &'static str)>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        set_moodle_base(format!("http://{}/lms", l.local_addr().unwrap()));
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            // Read all of it: an upload comes in several pieces.
            s.set_read_timeout(Some(std::time::Duration::from_millis(60))).unwrap();
            let (mut b, mut asked) = ([0; 16384], String::new());
            while let Ok(n @ 1..) = s.read(&mut b) { asked.push_str(&String::from_utf8_lossy(&b[..n])); }
            let body = answers.iter().find(|(w, _)| asked.contains(w)).map(|(_, a)| *a).unwrap_or("[]");
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
    }
    const UP: (&str, &str) = ("upload.php", r#"[{"itemid":7,"filename":"a.pdf"}]"#);
    const DONE: &str = r#"{"lastattempt":{"submission":{"id":1,"status":"submitted","timemodified":1,"plugins":[{"name":"File","fileareas":[{"area":"submission_files","files":[{"filename":"a.pdf"}]}]}]}}}"#;
    const DRAFT: &str = r#"{"lastattempt":{"submission":{"id":1,"status":"draft","timemodified":1}}}"#;
    const NEW: &str = r#"{"lastattempt":{"submission":{"id":1,"status":"new","timemodified":0}}}"#;
    async fn hand_in(answers: Vec<(&'static str, &'static str)>) -> Result<(), String> {
        moodle(answers);
        MoodleClient::new("SECRETKEY".into()).hand_in(1, "a.pdf", vec![1]).await.map_err(|e| e.to_string())
    }

    #[tokio::test]
    async fn only_says_submitted_when_it_is() {
        let _one = ONE.lock().await;
        assert_eq!(hand_in(vec![UP, ("get_submission_status", DONE)]).await, Ok(()));
        // Assignments without a "submit" button refuse the second step, and are still handed in.
        assert_eq!(hand_in(vec![UP, ("submit_for_grading", r#"[{"message":"Could not submit"}]"#), ("get_submission_status", DONE)]).await, Ok(()));
        let closed = r#"{"exception":"moodle_exception","errorcode":"submissionsclosed","message":"Submissions are closed"}"#;
        const ASK: &str = "get_submission_status";
        assert!(hand_in(vec![UP, ("save_submission", closed), (ASK, DONE)]).await.unwrap_err().contains("Submissions are closed"));
        assert!(hand_in(vec![UP, ("save_submission", r#"[{"warningcode":"couldnotsavesubmission","message":"Could not save"}]"#), (ASK, NEW)]).await.unwrap_err().contains("Could not save"));
        assert!(hand_in(vec![("upload.php", r#"{"error":"File too big","errorcode":"maxbytes"}"#), (ASK, NEW)]).await.unwrap_err().contains("File too big"));
        assert!(hand_in(vec![UP, ("submit_for_grading", closed), (ASK, DRAFT)]).await.unwrap_err().contains("NOT handed in"));
        assert!(hand_in(vec![UP, (ASK, NEW)]).await.unwrap_err().contains("did not take"));
        assert!(hand_in(vec![UP, (ASK, "<html>down</html>")]).await.unwrap_err().contains("Nothing was sent"));
        // A group's work counts, even when the student's own part is still "new".
        assert_eq!(hand_in(vec![UP, (ASK, r#"{"lastattempt":{"submission":{"id":1,"status":"new","timemodified":0},"teamsubmission":{"id":2,"status":"submitted","timemodified":1}}}"#)]).await, Ok(()));
    }

    #[tokio::test]
    async fn typed_text_is_kept() {
        let _one = ONE.lock().await;
        let with = |text| -> &'static str { format!(r#"{{"lastattempt":{{"submission":{{"id":1,"status":"submitted","timemodified":1,"plugins":[{{"editorfields":[{{"name":"onlinetext","text":"{text}","format":1}}]}}]}}}}}}"#).leak() };
        let lost = ("save_submission", r#"[{"message":"text lost"}]"#);
        assert_eq!(hand_in(vec![UP, ("text%5D=MyWords&", "[]"), lost, ("get_submission_status", with("MyWords"))]).await, Ok(()));
        assert!(hand_in(vec![("get_submission_status", with("<img src=x/pluginfile.php/a.png>"))]).await.unwrap_err().contains("Nothing was sent"));
        // No typed text at this school at all.
        assert_eq!(hand_in(vec![UP, ("onlinetext_editor", r#"{"exception":"invalid_parameter_exception","errorcode":"invalidparameter","message":"Invalid parameter"}"#), ("get_submission_status", DONE)]).await, Ok(()));
    }

    #[tokio::test]
    async fn the_key_stays_secret() {
        let _one = ONE.lock().await;
        set_moodle_base("http://127.0.0.1:1".into());
        let error = MoodleClient::new("SECRETKEY".into()).site_info().await.err().unwrap();
        assert!(!format!("{error:?} {error}").contains("SECRETKEY"));
        set_moodle_base("https://sci.cmb.ac.lk/lms".into());
        let ok = "https://sci.cmb.ac.lk/lms/webservice/pluginfile.php/1/a.pdf";
        assert_eq!(with_token(ok, "K"), format!("{ok}?token=K"));
        assert_eq!(with_token(&format!("{ok}?forcedownload=1"), "K"), format!("{ok}?forcedownload=1&token=K"));
        for other in ["https://evil.example/lms/pluginfile.php/a.pdf", "https://sci.cmb.ac.lk.evil.example/lms/pluginfile.php/a", "http://sci.cmb.ac.lk/lms/pluginfile.php/a", "https://sci.cmb.ac.lk@evil.example/lms/pluginfile.php/a", "https://sci.cmb.ac.lk/other/pluginfile.php/a", "https://sci.cmb.ac.lk:8443/lms/pluginfile.php/a", "https://sci.cmb.ac.lk/lms/mod/url/view.php?id=1&x=/pluginfile.php/", "notalink", "file:///etc/passwd"] {
            assert_eq!(with_token(other, "K"), other);
        }
    }

    #[tokio::test]
    async fn an_ended_login_is_noticed() {
        let _one = ONE.lock().await;
        moodle(vec![("get_site_info", r#"{"exception":"moodle_exception","errorcode":"invalidtoken","message":"Invalid token - token not found"}"#)]);
        assert!(is_token_error(&MoodleClient::new("K".into()).site_info().await.err().unwrap()));
    }
}
