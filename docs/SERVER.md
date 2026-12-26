# Making your own LMS work with this app

The app doesn't care whether the server is really Moodle. It asks a few simple questions over HTTPS, in the same form as Moodle's own app, and any server that answers them works. Nothing in the app has to change.

Two things follow from that. You can build a new LMS in any language, one answer at a time. And a school can move from Moodle to your LMS while its students keep the same app.

## Before signing in

| Request | Answer |
|---|---|
| `GET /` | Any page. Redirects are followed, only to HTTPS. |
| `POST /lib/ajax/service-nologin.php` | `[{"error":false,"data":{"sitename":"My School","enablemobilewebservice":1,"maintenanceenabled":0,"typeoflogin":1}}]` |
| `POST /login/token.php` with `username`, `password` | `{"token":"…","privatetoken":"…"}`, or `{"error":"Invalid login"}` |

## After signing in

Everything goes to `/webservice/rest/server.php`, with `wstoken` (the key) and `wsfunction` (the question):

| Question | For |
|---|---|
| `core_webservice_get_site_info` | Who is signed in |
| `core_enrol_get_users_courses` | Courses |
| `core_course_get_contents` | Weeks, files and links of a course |
| `mod_assign_get_assignments` | Assignments and deadlines |
| `mod_assign_get_submission_status` | What is handed in |
| `mod_assign_save_submission`, `mod_assign_submit_for_grading` | Handing in |
| `gradereport_overview_get_course_grades`, `gradereport_user_get_grade_items` | Grades |
| `core_calendar_get_action_events_by_timesort` | Calendar, at most 50 at a time |
| `mod_forum_get_forums_by_courses`, `mod_forum_get_forum_discussions` | Announcements |
| `message_popup_get_popup_notifications` | Notifications |
| `core_user_get_users_by_field` | Profile |
| `tool_mobile_get_autologin_key` | Optional: opens the browser already signed in |

Files are sent to `/webservice/upload.php`, and come from addresses with `/pluginfile.php/` in them. The app adds `token` to those.

The exact fields are in [`src/api/types.rs`](../src/api/types.rs). Fields marked `default` may be left out. [`src/bin/mock_server.rs`](../src/bin/mock_server.rs) is a small working example.

Saying no: answer `{"exception":"…","errorcode":"invalidtoken","message":"Words the student can read"}`. The app shows the message. `invalidtoken` signs the student in again.

After a hand-in, the app asks `mod_assign_get_submission_status` and only says "submitted" when the status is `submitted`. Your server must not say so before the file is safely stored.

## Checking a server

```bash
LMS_URL=https://lms.example LMS_USER=student LMS_PASS=… \
  cargo test --bin campus-lms real_server -- --ignored --nocapture
```

It asks every question and lists what works. Add `HAND_IN=<assignment number>` to also hand in a small test file, on a test account.
