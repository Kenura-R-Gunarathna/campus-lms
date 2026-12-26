//! Which school the app talks to. Everything else only asks for `base()`.
use anyhow::{anyhow, bail};
use reqwest::{redirect::Policy, Client, Url};

#[derive(Clone, Debug, PartialEq)]
pub struct School {
    pub name: String,
    pub base: String,
}

impl Default for School {
    fn default() -> Self {
        let base = super::base();
        let name = if base == super::DEFAULT_BASE { "University of Colombo, Faculty of Science".into() } else { host(&base) };
        Self { name, base }
    }
}

pub fn host(base: &str) -> String {
    Url::parse(base).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| base.into())
}

/// The password may only travel encrypted. This computer itself is the one exception, for trying things out.
fn safe(u: &Url) -> bool {
    u.username().is_empty() && u.password().is_none()
        && (u.scheme() == "https" || u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1")))
}

/// Moodle's own folders. People copy the address of whatever page they are on.
const INSIDE: &[&str] = &["login", "my", "course", "mod", "user", "grade", "calendar", "message", "admin", "webservice", "local", "theme"];

/// "lms.school.lk/login/index.php" becomes "https://lms.school.lk".
fn tidy(address: &str) -> anyhow::Result<Url> {
    let a = address.trim();
    let local = a.starts_with("localhost") || a.starts_with("127.0.0.1");
    let full = if a.contains("://") { a.to_string() } else { format!("{}://{a}", if local { "http" } else { "https" }) };
    let mut u = Url::parse(&full).ok().filter(|u| u.host_str().is_some()).ok_or_else(|| anyhow!("That doesn't look like a web address."))?;
    if u.scheme() == "http" && !safe(&u) { u.set_scheme("https").ok(); }
    if !safe(&u) { bail!("That doesn't look like a web address."); }
    let folder: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).take_while(|p| !p.ends_with(".php") && !INSIDE.contains(p)).collect();
    let folder = folder.join("/");
    u.set_path(&folder);
    u.set_query(None);
    u.set_fragment(None);
    Ok(u)
}

fn text(u: &Url) -> String { u.as_str().trim_end_matches('/').to_string() }

/// Finds the school behind an address, before anybody types a password.
pub async fn find(address: &str) -> anyhow::Result<School> {
    let u = tidy(address)?;
    // Only encrypted addresses are followed, and the last one is where the password will go.
    let policy = Policy::custom(|a| if a.previous().len() > 5 || !safe(a.url()) { a.stop() } else { a.follow() });
    let http = Client::builder().redirect(policy).timeout(std::time::Duration::from_secs(15)).build()?;
    let mut tries = vec![u.clone()];
    if u.path() == "/" { for folder in ["moodle", "lms"] { let mut v = u.clone(); v.set_path(folder); tries.push(v); } }
    let mut reached = false;
    for t in tries {
        let Ok(page) = http.get(t).send().await else { continue };
        reached = true;
        let Ok(at) = tidy(page.url().as_str()) else { continue };
        if let Some(found) = ask(&http, &text(&at)).await { return found; }
    }
    if reached { bail!("No Moodle was found at {}. Copy the address from the page where you normally log in.", host(u.as_str())) }
    bail!("Can't reach {}. Check the address and your internet.", host(u.as_str()))
}

/// None: this is not a Moodle.
async fn ask(http: &Client, base: &str) -> Option<anyhow::Result<School>> {
    let answer: serde_json::Value = http.post(format!("{base}/lib/ajax/service-nologin.php?info=tool_mobile_get_public_config"))
        .json(&serde_json::json!([{ "index": 0, "methodname": "tool_mobile_get_public_config", "args": {} }]))
        .send().await.ok()?.json().await.ok()?;
    let c = answer.get(0)?.get("data")?;
    let name = crate::models::decode_html(c.get("sitename")?.as_str()?);
    let on = |k: &str| c.get(k).is_some_and(|v| v.as_i64().unwrap_or(v.as_bool().unwrap_or(false) as i64) != 0);
    if on("maintenanceenabled") { return Some(Err(anyhow!("{name} is closed for maintenance. Try again later."))); }
    if !on("enablemobilewebservice") { return Some(Err(anyhow!("{name} has not switched on access for apps. Its LMS team can: Site administration, Mobile app, Enable web services for mobile devices."))); }
    if c.get("typeoflogin").and_then(|v| v.as_i64()).unwrap_or(1) != 1 { return Some(Err(anyhow!("{name} signs in through its own web page (for example Google or Microsoft). This app can't do that yet."))); }
    Some(Ok(School { name, base: base.into() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_copied_address_works() {
        for (typed, want) in [
            ("lms.school.lk", "https://lms.school.lk"), (" https://lms.school.lk/ ", "https://lms.school.lk"),
            ("http://lms.school.lk/login/index.php", "https://lms.school.lk"), ("https://sci.cmb.ac.lk/lms/my/courses.php?x=1#top", "https://sci.cmb.ac.lk/lms"),
            ("school.lk/moodle/mod/assign/view.php?id=3", "https://school.lk/moodle"), ("localhost:8888", "http://localhost:8888"),
        ] { assert_eq!(text(&tidy(typed).unwrap()), want, "{typed}"); }
        for bad in ["", "file:///etc/passwd", "https://school.lk@evil.example", "javascript:alert(1)"] { assert!(tidy(bad).is_err(), "{bad}"); }
    }

    /// Checks a real server from start to end, and hands in a small file if HAND_IN has an assignment's number:
    /// LMS_URL=… LMS_USER=… LMS_PASS=… cargo test --bin campus-lms real_server -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn real_server() {
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is missing"));
        let _one = super::super::ONE.lock().await;
        let school = find(&env("LMS_URL")).await.unwrap();
        println!("school: {school:?}");
        super::super::set_moodle_base(school.base.clone());
        let (token, _, info) = super::super::MoodleClient::login(&school.base, &env("LMS_USER"), &env("LMS_PASS")).await.unwrap();
        let c = super::super::MoodleClient::new(token);
        let mut bad = 0;
        macro_rules! check { ($what:expr, $ask:expr, $show:expr) => { match $ask.await {
            Ok(v) => { println!("ok    {}: {}", $what, $show(&v)); Some(v) }
            Err(e) => { bad += 1; println!("FAIL  {}: {e}", $what); None }
        } } }
        let now = chrono::Utc::now().timestamp();
        let courses = check!("courses", c.enrolled_courses(info.userid), |v: &Vec<_>| v.len()).unwrap_or_default();
        let ids: Vec<u64> = courses.iter().map(|c| c.id).collect();
        for id in ids.iter().take(6) { check!(format!("course {id}"), c.course_contents(*id), |v: &Vec<_>| format!("{} sections", v.len())); }
        let work = check!("assignments", c.assignments(&ids), |v: &super::super::types::AssignmentsResponse| v.courses.iter().map(|c| c.assignments.len()).sum::<usize>());
        for a in work.iter().flat_map(|w| &w.courses).flat_map(|c| &c.assignments).take(8) {
            check!(format!("status of {} {}", a.id, a.name), c.submission_status(a.id), |v: &super::super::types::SubmissionStatusResponse| format!("{:?}", v.lastattempt.as_ref().and_then(|l| l.submission.as_ref()).map(|s| s.status.clone())));
        }
        let forums = check!("forums", c.forums_by_courses(&ids), |v: &Vec<_>| v.len()).unwrap_or_default();
        for f in forums.iter().take(3) { check!(format!("forum {}", f.id), c.forum_discussions(f.id), |v: &super::super::types::ForumDiscussionsResponse| v.discussions.len()); }
        check!("calendar", c.calendar_events(now - 86400 * 30, now + 86400 * 90), |v: &super::super::types::CalendarEventList| v.events.len());
        check!("notifications", c.notifications(info.userid, 0), |v: &super::super::types::NotificationList| v.notifications.len());
        check!("profile", c.user_profile(info.userid), |v: &super::super::types::UserProfile| v.fullname.len());
        check!("grades overview", c.grades_overview(info.userid), |v: &super::super::types::GradeOverviewResponse| v.grades.len());
        for id in ids.iter().take(6) { check!(format!("grades of {id}"), c.grades(info.userid, *id), |v: &super::super::types::GradeItemsResponse| v.usergrades.len()); }
        if let Ok(id) = std::env::var("HAND_IN") { check!("hand in", c.hand_in(id.parse().unwrap(), "campus-lms-test.txt", b"A test file.".to_vec()), |_: &()| "Moodle confirmed it"); }
        assert_eq!(bad, 0);
    }
}
