use crate::api::MoodleClient;
use crate::storage::Storage;

const NOTIF_POLL_SECS: u64 = 600;   // 10 min
const CONTENT_POLL_SECS: u64 = 1800; // 30 min

pub fn desktop_notify(title: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .icon("dialog-information")
        .timeout(notify_rust::Timeout::Milliseconds(6000))
        .show();
}

/// No-GUI daemon mode (`--background` flag)
pub async fn run_daemon() {
    let storage = match Storage::open() {
        Ok(s) => s,
        Err(e) => { eprintln!("storage: {e}"); return; }
    };
    if let Some(base) = storage.get("moodle_base").ok().flatten().filter(|b| !b.is_empty()) { crate::api::set_moodle_base(base); }
    let token    = storage.get("token").ok().flatten().unwrap_or_default();
    let userid: u64 = storage.get("userid").ok().flatten()
        .and_then(|s| s.parse().ok()).unwrap_or(0);
    if token.is_empty() || userid == 0 {
        eprintln!("No session. Log in via GUI first."); return;
    }

    let client = MoodleClient::new(token.clone());
    let mut last_notif_id: u64 = storage.get("last_notif_id").ok().flatten()
        .and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut last_content_poll: std::time::Instant =
        std::time::Instant::now() - std::time::Duration::from_secs(CONTENT_POLL_SECS);

    loop {
        // Notifications
        last_notif_id = poll_notifications(&client, userid, last_notif_id, &storage).await;

        // Course content changes (every 30 min)
        if last_content_poll.elapsed().as_secs() >= CONTENT_POLL_SECS {
            poll_content_changes(&client, &storage).await;
            last_content_poll = std::time::Instant::now();
        }

        tokio::time::sleep(tokio::time::Duration::from_secs(NOTIF_POLL_SECS)).await;
        // Someone logged in again, out, or at another school: start over with what is saved now.
        if storage.get("token").ok().flatten().unwrap_or_default() != token { return Box::pin(run_daemon()).await; }
    }
}

/// In-app background poller (tokio task)
pub fn spawn_poller(token: String, userid: u64, tx: std::sync::mpsc::Sender<u64>) {
    let client = MoodleClient::new(token);
    tokio::spawn(async move {
        let mut last_id: u64 = 0;
        loop {
            tokio::time::sleep(tokio::time::Duration::from_secs(NOTIF_POLL_SECS)).await;
            let new_count = count_new_notifs(&client, userid, last_id).await;
            if let Some((count, newest_id)) = new_count {
                last_id = newest_id;
                if count > 0 { let _ = tx.send(count); }
            }
        }
    });
}

async fn count_new_notifs(client: &MoodleClient, userid: u64, last_id: u64) -> Option<(u64, u64)> {
    let notifs = client.notifications(userid, 0).await.ok()?;
    let new: Vec<_> = notifs.notifications.iter()
        .filter(|n| n.id > last_id && !n.is_read).collect();
    let newest_id = notifs.notifications.iter().map(|n| n.id).max().unwrap_or(last_id);
    let subjects: Vec<String> = new.iter().take(3).map(|n| n.subject.clone()).collect();
    let extra = new.len().saturating_sub(3);
    tokio::task::spawn_blocking(move || {
        for s in &subjects { desktop_notify("Campus LMS", s); }
        if extra > 0 { desktop_notify("Campus LMS", &format!("{extra} more new notifications")); }
    }).await.ok();
    Some((new.len() as u64, newest_id))
}

async fn poll_notifications(client: &MoodleClient, userid: u64, last_id: u64, storage: &Storage) -> u64 {
    if let Some((_count, newest)) = count_new_notifs(client, userid, last_id).await {
        storage.set("last_notif_id", &newest.to_string()).ok();
        return newest;
    }
    last_id
}

/// Poll enrolled courses for content changes, send desktop notification if changes found.
async fn poll_content_changes(client: &MoodleClient, storage: &Storage) {
    // Load enrolled courses from cache
    let courses_json = match storage.load_cache("courses") {
        Ok(Some(j)) => j,
        _ => return,
    };
    let courses: Vec<crate::api::types::Course> = match serde_json::from_str(&courses_json) {
        Ok(c) => c,
        Err(_) => return,
    };

    let mut changed_courses: Vec<String> = vec![];
    let mut total_changes = 0usize;

    for course in &courses {
        let sections = match client.course_contents(course.id).await {
            Ok(s) => s,
            Err(_) => continue,
        };

        let stored_mods = storage.load_fingerprints(course.id).unwrap_or_default();
        let stored_secs = storage.load_section_fingerprints(course.id).unwrap_or_default();

        let (changes, new_mods, new_secs, rem_mods, rem_secs) = 
            crate::telemetry::diff_content(course.id, &sections, &stored_mods, &stored_secs);

        if !changes.is_empty() {
            total_changes += changes.len();
            changed_courses.push(course.shortname.clone());
            let _ = storage.save_changes(&changes);
        }

        let _ = storage.upsert_fingerprints(course.id, &new_mods);
        let _ = storage.upsert_section_fingerprints(course.id, &new_secs);
        let _ = storage.delete_fingerprints(&rem_mods);
        let _ = storage.delete_section_fingerprints(&rem_secs);

        // Small delay to avoid hammering the server
        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
    }

    if !changed_courses.is_empty() {
        let course_list = changed_courses.join(", ");
        let body = format!(
            "{total_changes} change{} in: {course_list}",
            if total_changes == 1 { "" } else { "s" }
        );
        tokio::task::spawn_blocking(move || {
            desktop_notify("Campus LMS — Content Updated", &body);
        }).await.ok();
    }
}

pub fn is_dev_binary() -> bool {
    let p = match std::env::current_exe() {
        Ok(p) => p.to_string_lossy().to_lowercase(),
        Err(_) => return false,
    };
    p.contains("target/debug") || p.contains("target\\debug")
        || p.contains("/tmp/") || p.contains("\\temp\\")
        || ((p.contains("target/release") || p.contains("target\\release")) && p.contains("deps"))
}

pub struct DaemonStatus {
    pub desktop_file_exists: bool, // on Windows, means Registry Key exists
    pub desktop_exe_path: Option<String>,
    pub current_exe_path: String,
    pub paths_match: bool,
    pub is_dev_binary: bool,
}

#[cfg(target_os = "windows")]
mod win_util {
    pub fn get_reg_key() -> Option<String> {
        let hkcu = winreg::enums::HKEY_CURRENT_USER;
        let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let reg = winreg::RegKey::predef(hkcu);
        let key = reg.open_subkey_with_flags(path, winreg::enums::KEY_READ).ok()?;
        key.get_value("CampusLMS").ok()
    }
}

pub fn daemon_status() -> DaemonStatus {
    let current_exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    #[cfg(target_os = "linux")]
    {
        let desktop_path = dirs_next::config_dir()
            .map(|d| d.join("autostart").join("campus-lms.desktop"));
        let desktop_file_exists = desktop_path.as_ref().map(|p| p.exists()).unwrap_or(false);
        let desktop_exe_path = desktop_path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|contents| {
                contents.lines()
                    .find(|l| l.starts_with("Exec="))
                    .map(|l| l["Exec=".len()..].trim().trim_end_matches(" --background").to_string())
            });
        let paths_match = desktop_exe_path.as_deref() == Some(current_exe.as_str());
        DaemonStatus {
            desktop_file_exists,
            paths_match,
            desktop_exe_path,
            current_exe_path: current_exe,
            is_dev_binary: is_dev_binary(),
        }
    }

    #[cfg(target_os = "windows")]
    {
        let reg_path = win_util::get_reg_key();
        let exists = reg_path.is_some();
        let paths_match = reg_path.as_ref().map(|p| p.trim_matches('"').starts_with(&current_exe)).unwrap_or(false);
        DaemonStatus {
            desktop_file_exists: exists,
            paths_match,
            desktop_exe_path: reg_path,
            current_exe_path: current_exe,
            is_dev_binary: is_dev_binary(),
        }
    }

    #[cfg(target_os = "macos")]
    let saved = mac::saved_exe();
    #[cfg(target_os = "macos")]
    DaemonStatus {
        desktop_file_exists: saved.is_some(),
        paths_match: saved.as_deref() == Some(current_exe.as_str()),
        desktop_exe_path: saved,
        current_exe_path: current_exe,
        is_dev_binary: is_dev_binary(),
    }
}

pub fn create_autostart() -> std::io::Result<()> {
    if is_dev_binary() {
        return Err(std::io::Error::other(
            "Dev binary detected. Please use a release build in a stable path."
        ));
    }
    let exe = std::env::current_exe()?;

    #[cfg(target_os = "linux")]
    {
        let dir = dirs_next::config_dir()
            .ok_or_else(|| std::io::Error::other("no config dir"))?
            .join("autostart");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("campus-lms.desktop"), format!(
            "[Desktop Entry]\nType=Application\nName=Campus LMS Notifications\nExec={} --background\nHidden=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        ))?;
    }

    #[cfg(target_os = "windows")]
    {
        let hkcu = winreg::enums::HKEY_CURRENT_USER;
        let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let reg = winreg::RegKey::predef(hkcu);
        let (key, _) = reg.create_subkey(path)?;
        let cmd = format!("\"{}\" --background", exe.display());
        key.set_value("CampusLMS", &cmd)?;
    }

    #[cfg(target_os = "macos")]
    {
        // macOS runs a freshly downloaded app from a temporary place. That address is gone after a restart.
        if exe.to_string_lossy().contains("/AppTranslocation/") {
            return Err(std::io::Error::other("Move Campus LMS to your Applications folder first, and open it from there."));
        }
        mac::save(&exe.to_string_lossy())?;
    }

    Ok(())
}

/// A small file in LaunchAgents starts the notifications when the student logs in to the Mac.
#[cfg(target_os = "macos")]
mod mac {
    use std::path::PathBuf;
    fn file() -> Option<PathBuf> { dirs_next::home_dir().map(|h| h.join("Library/LaunchAgents/lk.krag.campus-lms.plist")) }
    fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }
    fn unescape(s: &str) -> String { s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&") }

    pub fn save(exe: &str) -> std::io::Result<()> {
        let file = file().ok_or_else(|| std::io::Error::other("no home folder"))?;
        std::fs::create_dir_all(file.parent().unwrap())?;
        std::fs::write(file, text(exe))
    }
    pub fn text(exe: &str) -> String {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>lk.krag.campus-lms</string>\n<key>ProgramArguments</key><array><string>{}</string><string>--background</string></array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n", escape(exe))
    }
    pub fn read(text: &str) -> Option<String> {
        Some(unescape(text.split_once("<array><string>")?.1.split_once("</string>")?.0))
    }
    pub fn saved_exe() -> Option<String> { read(&std::fs::read_to_string(file()?).ok()?) }
    pub fn remove() { if let Some(f) = file() { let _ = std::fs::remove_file(f); } }

    #[test]
    fn keeps_the_address() {
        let exe = "/Applications/A & <B>.app/Contents/MacOS/campus-lms";
        assert_eq!(read(&text(exe)).as_deref(), Some(exe));
    }
}

pub fn remove_autostart() {
    #[cfg(target_os = "macos")]
    mac::remove();

    #[cfg(target_os = "linux")]
    if let Some(dir) = dirs_next::config_dir() {
        let _ = std::fs::remove_file(dir.join("autostart").join("campus-lms.desktop"));
    }

    #[cfg(target_os = "windows")]
    {
        let hkcu = winreg::enums::HKEY_CURRENT_USER;
        let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let reg = winreg::RegKey::predef(hkcu);
        if let Ok(key) = reg.open_subkey_with_flags(path, winreg::enums::KEY_WRITE) {
            let _ = key.delete_value("CampusLMS");
        }
    }
}

pub fn autostart_enabled() -> bool {
    #[cfg(target_os = "linux")]
    return dirs_next::config_dir()
        .map(|d| d.join("autostart").join("campus-lms.desktop").exists())
        .unwrap_or(false);

    #[cfg(target_os = "windows")]
    return win_util::get_reg_key().is_some();

    #[cfg(target_os = "macos")]
    return mac::saved_exe().is_some();
}

pub fn check_for_updates(tx: std::sync::mpsc::Sender<crate::app::AppMsg>) {
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .user_agent("campus-lms")
            .build().unwrap_or_default();
        let url = "https://api.github.com/repos/Kenura-R-Gunarathna/campus-lms/releases/latest";
        let resp = client.get(url).send().await;
        if let Ok(resp) = resp {
            if let Ok(release) = resp.json::<serde_json::Value>().await {
                if let Some(tag) = release["tag_name"].as_str() {
                    let latest = tag.trim_start_matches('v');
                    let current = env!("CARGO_PKG_VERSION");
                    if latest != current {
                        let _ = tx.send(crate::app::AppMsg::UpdateAvailable(tag.to_string()));
                    }
                }
            }
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    PackageManager,
    Standalone,
    Unknown,
}

pub fn detect_install_method() -> InstallMethod {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return InstallMethod::Unknown,
    };
    let path = exe.to_string_lossy();

    #[cfg(target_os = "linux")]
    {
        if path.starts_with("/usr/bin/")
            || path.starts_with("/usr/local/bin/")
            || path.starts_with("/opt/")
        {
            return InstallMethod::PackageManager;
        }
    }
    #[cfg(target_os = "windows")]
    {
        let lower = path.to_lowercase();
        if lower.contains("\\program files") || lower.contains("\\programdata") {
            return InstallMethod::PackageManager;
        }
    }

    InstallMethod::Standalone
}
