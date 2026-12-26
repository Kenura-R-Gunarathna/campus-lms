# Campus LMS

[![The Assignments page, with the time left for each assignment](.github/cover.webp)](https://campus-lms.krag.lk)

A desktop app for your school's LMS. Made for the Faculty of Science, University of Colombo, and works with other schools that use Moodle. Built with Rust and egui.

**Unofficial.** This app is made by a student. It isn't made, checked or supported by the university or by Moodle. For something important, such as a deadline, check Moodle in your browser too.

Website: [campus-lms.krag.lk](https://campus-lms.krag.lk)

## Your password

You sign in with your Moodle account. The password goes only to your school's Moodle, and is kept in your computer's own password store. The app talks to Moodle, and once a day to GitHub to look for a new version. Nothing is sent to us.

## Your school

UOC's Faculty of Science is chosen when you start. For another school, click "Change school" on the login page and paste the address of its LMS. It must use Moodle, allow the Moodle app, and let you sign in with a username and password. Schools that only sign in through Google or Microsoft don't work yet.

Building your own LMS? See [docs/SERVER.md](docs/SERVER.md).

## Features

- Browse enrolled courses and content
- Download files, stream video/audio
- Assignment submission with file upload
- Diff-based content change tracking — see exactly what changed since your last visit
- Diff history screen with timeline graph and snapshot comparison
- Desktop notifications for new Moodle notifications and course content updates
- Background daemon for notifications when the app is closed
- Grades, calendar, announcements
- Local SQLite storage — fast, offline-capable

## Install

### Arch Linux (AUR)

Pre-compiled binary (faster install, recommended):
```bash
paru -S campus-lms-bin
# or
yay -S campus-lms-bin
```

Build from source (tracks `main`):
```bash
paru -S campus-lms-git
# or
yay -S campus-lms-git
```

### Windows

Download `campus-lms-windows-x86_64.exe` from the [latest release](https://github.com/Kenura-R-Gunarathna/campus-lms/releases/latest) and run.

Windows may warn you, because the app isn't signed with a paid certificate. Choose "More info", then "Run anyway".

### Mac

Download `campus-lms-macos.dmg` from the [latest release](https://github.com/Kenura-R-Gunarathna/campus-lms/releases/latest), open it, and drag Campus LMS to Applications. It works on Apple and Intel Macs.

The first time, your Mac says it can't check the app, because it isn't signed with a paid Apple account. Open System Settings, Privacy & Security, scroll down and click "Open Anyway".

### Other Linux (build from source)

Requires: `rust`, `cargo`, and a C compiler.

```bash
git clone https://github.com/Kenura-R-Gunarathna/campus-lms
cd campus-lms
cargo build --release
./target/release/campus-lms
```

Runtime dependencies: `libxkbcommon`, `libgl`, `dbus`, `libsecret`, `openssl`, `wayland`

On Fedora: `sudo dnf install libxkbcommon mesa-libGL dbus-devel libsecret-devel openssl-devel`

On Ubuntu: `sudo apt install libxkbcommon-dev libgl1 libdbus-1-dev libsecret-1-dev libssl-dev`

## Background Notifications

The app polls Moodle every 10 minutes for new notifications and every 30 minutes for course content changes, sending desktop notifications.

**Option 1 — In-app toggle (AUR install):**
Open Settings → enable "Run notification daemon on login".

**Option 2 — systemd user service (AUR install):**
```bash
systemctl --user enable --now campus-lms-daemon
```

**Option 3 — manual (source build):**
```bash
cargo build --release
cp target/release/campus-lms ~/.local/bin/campus-lms
# then enable in Settings or run: campus-lms --background
```

> Notifications require a desktop notification daemon: `dunst` (X11) or `mako` (Wayland).

## Diff Tracking

Every time you open a course, the app compares current content against stored fingerprints and records what changed. The "What's New" panel shows recent changes with click-to-expand diffs. The full diff history screen shows a timeline of all snapshots with side-by-side comparison.

## Updates

The app checks GitHub for a newer release at most once every 24 hours. When a new version is found, a banner appears at the top of the window:

- **AUR / system-installed**: banner suggests `yay -Syu` (or your package manager) to update.
- **Standalone build**: banner links to the GitHub release for manual download.

## Releasing (maintainers)

Tag a release; CI builds binaries and auto-publishes both AUR packages:

```bash
make release v=X.Y.Z
```

This triggers `.github/workflows/release.yml` which:
1. Tests and builds on Linux, Windows and Mac
2. Creates the GitHub Release with all three downloads
3. Pushes updated PKGBUILDs + `.SRCINFO` to `campus-lms-bin` and `campus-lms-git` on AUR (SHA256 computed from the freshly built Linux binary)

To try a build without publishing, push it to a branch named `try/anything`.

Required GitHub secret: `AUR_SSH_KEY` (private SSH key whose public key is registered on the AUR account).

## License

MIT
