//! Run the actual handlers against an on-disk inbox. Only the guest's replies are supplied here.
use super::*;
use doppel_proto::{INBOX_NAME, Inbox, decode_inbox, response_name};
use serde_json::{Value, json};
use std::path::PathBuf;

mod waits;

struct Fixture {
    server: Doppel,
    dir: PathBuf,
    _notes: tokio::sync::MutexGuard<'static, ()>,
}

impl Fixture {
    async fn new() -> Self {
        let notes = crate::mailbox::NOTE_TEST_LOCK.lock().await;
        let dir = std::env::temp_dir().join(format!("doppel-tool-test-{}-{}", std::process::id(), doppel_proto::fresh_id()));
        let mailbox = Mailbox::create(dir.clone()).unwrap();
        let server = Doppel::default();
        // Only the mailbox is used. No Sandbox process or Windows desktop is created.
        *server.session.lock().await = Some(Session::Sandbox(Sandbox { mailbox, boot: Duration::ZERO, killed: true, owned: vec![] }));
        Self { server, dir, _notes: notes }
    }

    async fn reply(&self, seq: u64, mut reply: Value) -> Action {
        let inbox = self.dir.join(INBOX_NAME);
        let read = async {
            loop {
                let raw = std::fs::read(&inbox).unwrap();
                match decode_inbox(&raw, seq - 1) {
                    Inbox::New(request) => break request,
                    Inbox::Bad { error, .. } => panic!("invalid request {seq}: {error}"),
                    Inbox::Idle => tokio::time::sleep(Duration::from_millis(2)).await,
                }
            }
        };
        let request = tokio::time::timeout(Duration::from_secs(3), read).await.expect("handler did not write a request");
        assert_eq!(request.seq, seq);
        reply["seq"] = json!(seq);
        std::fs::write(self.dir.join(response_name(seq)), serde_json::to_vec(&reply).unwrap()).unwrap();
        request.action
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn args<T: serde::de::DeserializeOwned>(value: Value) -> Parameters<T> {
    Parameters(serde_json::from_value(value).unwrap())
}

fn result_text(result: &CallToolResult, error: bool) -> &str {
    assert_eq!(result.is_error.unwrap_or(false), error, "{result:?}");
    &result.content[0].as_text().expect("first block must be text").text
}

#[tokio::test]
async fn ambiguous_clicks_and_incomplete_moves_fail_before_dispatch() {
    let _notes = crate::mailbox::NOTE_TEST_LOCK.lock().await;
    let server = Doppel::default();
    for input in [
        json!({}),
        json!({"x":1}),
        json!({"y":2}),
        json!({"ref":"@1.1","x":1}),
        json!({"ref":"@1.1","y":2}),
        json!({"ref":"@1.1","x":1,"y":2}),
    ] {
        let result = server.click(args(input)).await;
        assert!(result_text(&result, true).contains("either ref (from ui_tree) or both x and y"));
    }
    for key in ["x", "y", "w", "h"] {
        let mut input = json!({"action":"move","window":"Docs","x":1,"y":2,"w":3,"h":4});
        input.as_object_mut().unwrap().remove(key);
        assert_eq!(result_text(&server.window(args(input)).await, true), "move needs x, y, w and h");
    }
}

#[tokio::test]
async fn batch_forwards_points_refs_and_window_rectangles_in_order() {
    let f = Fixture::new().await;
    let steps = json!({"steps":[
        {"tool":"click","x":-4,"y":72,"button":"middle","double":true},
        {"tool":"click","ref":"@2.7","button":"right"},
        {"tool":"set_value","ref":"@2.8","value":"값"},
        {"tool":"scroll","x":19,"y":-2,"dy":-5},
        {"tool":"drag","from_x":-1,"from_y":8,"to_x":37,"to_y":29,"button":"right"},
        {"tool":"window","window":"Docs","action":"move","x":-7,"y":36,"w":41,"h":59},
        {"tool":"launch","command":"editor","args":["A B","C"]}
    ]});
    let actions = [
        Action::Click { x: -4, y: 72, button: Button::Middle, double: true, second: false },
        Action::ClickRef { target: "@2.7".into(), button: Button::Right, double: false },
        Action::SetValue { target: "@2.8".into(), value: "값".into() },
        Action::Scroll { x: 19, y: -2, dy: -5 },
        Action::Drag { from_x: -1, from_y: 8, to_x: 37, to_y: 29, button: Button::Right },
        Action::Window { window: "Docs".into(), hwnd: None, owner: None, op: WindowOp::Move, rect: Some([-7, 36, 41, 59]) },
        Action::Launch { command: "editor".into(), args: vec!["A B".into(), "C".into()] },
    ];
    let (result, ()) = tokio::join!(f.server.batch(args(steps)), async {
        for (i, expected) in actions.into_iter().enumerate() {
            assert_eq!(f.reply(i as u64 + 1, json!({"ok":true,"data":{"pid":51}})).await, expected);
        }
    });
    assert!(result_text(&result, false).ends_with("7. launched editor (pid 51)"));
}

#[tokio::test]
async fn batch_limits_and_guest_failure_leave_later_steps_unsent() {
    let f = Fixture::new().await;
    let step = json!({"tool":"key","keys":"enter"});
    for n in [0, 51] {
        let result = f.server.batch(args(json!({"steps":vec![step.clone();n]}))).await;
        assert_eq!(result_text(&result, true), format!("batch takes 1 to 50 steps, got {n}"));
    }
    let batch = f.server.batch(args(json!({"steps":vec![step;50]})));
    let (result, ()) = tokio::join!(batch, async {
        f.reply(1, json!({"ok":true})).await;
        f.reply(2, json!({"ok":false,"error":"window closed"})).await;
    });
    assert_eq!(result_text(&result, true), "1. pressed enter\n2. FAILED: window closed\nsteps 3-50 not run");
    // The next call owns seq 3: no remaining batch step reached this mailbox.
    let (next, action) = tokio::join!(f.server.list_windows(), f.reply(3, json!({"ok":true,"data":{"windows":[]}})));
    assert_eq!(action, Action::ListWindows);
    assert_eq!(result_text(&next, false), "[]");
}

#[tokio::test]
async fn typing_preserves_unicode_and_an_earlier_confirmed_effect() {
    let f = Fixture::new().await;
    let prefix = "가".repeat(499) + "🦀";
    let input = args(json!({"text":format!("{prefix}끝")}));
    let (result, ()) = tokio::join!(f.server.type_text(input), async {
        let first = f.reply(1, json!({"ok":true,"data":{"effect":["value changed"]}})).await;
        let last = f.reply(2, json!({"ok":true,"data":{"effect":["unverified: no change","Next: inspect"]}})).await;
        assert_eq!(first, Action::TypeText { text: prefix });
        assert_eq!(last, Action::TypeText { text: "끝".into() });
    });
    assert_eq!(result_text(&result, false), "typed 501 chars\n→ value changed");
}

#[tokio::test]
async fn clipboard_replaces_appends_and_reports_truncation_in_characters() {
    let f = Fixture::new().await;
    let prefix = "🦀".repeat(500);
    let input = args(json!({"text":format!("{prefix}끝")}));
    let (set, ()) = tokio::join!(f.server.clipboard_set(input), async {
        assert_eq!(f.reply(1, json!({"ok":true})).await, Action::ClipboardSet { text: prefix, append: false });
        assert_eq!(f.reply(2, json!({"ok":true})).await, Action::ClipboardSet { text: "끝".into(), append: true });
    });
    assert_eq!(result_text(&set, false), "clipboard set (501 characters)");
    let (clear, action) = tokio::join!(f.server.clipboard_set(args(json!({"text":""}))), f.reply(3, json!({"ok":true})));
    assert_eq!(action, Action::ClipboardSet { text: String::new(), append: false });
    assert_eq!(result_text(&clear, false), "clipboard set (0 characters)");
    for (seq, data, expected) in [
        (4, json!({"text":"🦀끝","chars":3}), "🦀끝\n(first 2 of 3 characters)"),
        (5, json!({"text":"🦀끝","chars":2}), "🦀끝"),
        (6, json!({"text":""}), ""),
        (7, json!({}), "(the clipboard holds no text)"),
    ] {
        let (result, action) = tokio::join!(f.server.clipboard_get(), f.reply(seq, json!({"ok":true,"data":data})));
        assert_eq!(action, Action::ClipboardGet);
        assert_eq!(result_text(&result, false), expected);
    }
}

#[tokio::test]
async fn screenshot_consumes_only_its_own_image_and_reports_the_clipped_region() {
    let f = Fixture::new().await;
    let name = doppel_proto::shot_name(2);
    let path = f.dir.join(&name);
    std::fs::write(&path, [0xff, 0xd8, 0xff]).unwrap();
    let shot = || f.server.screenshot(args(json!({"window":"Docs","region":[-2,7,10,6],"scale":0.5,"quality":67})));
    let data = json!({"file":name,"width":4,"height":3,"source":[8,6],"region":[0,7,8,6],"asked":[-2,7,10,6]});
    let (wrong, _) = tokio::join!(shot(), f.reply(1, json!({"ok":true,"data":data})));
    assert!(result_text(&wrong, true).contains("unexpected file"));
    assert!(path.exists(), "an image for a different request must be left alone");
    let (result, action) = tokio::join!(shot(), f.reply(2, json!({"ok":true,"data":data})));
    assert_eq!(
        action,
        Action::Screenshot { window: Some("Docs".into()), region: Some([-2, 7, 10, 6]), scale: Some(0.5), quality: Some(67) }
    );
    assert!(!result.is_error.unwrap_or(false));
    let image = result.content[0].as_image().unwrap();
    assert_eq!(image.mime_type, "image/jpeg");
    assert_eq!(image.data, "/9j/");
    let label = &result.content[1].as_text().unwrap().text;
    assert!(label.contains("4x3 of the region 0,7,8,6 (screen pixels) (clamped from -2,7,10,6)"), "{label}");
    assert!(label.contains("image x * 8/4, image y * 6/3"), "{label}");
    assert!(!path.exists());
}

#[tokio::test]
async fn window_list_keeps_person_notes_out_of_the_json_block() {
    let f = Fixture::new().await;
    let windows = json!([{"title":"첫 창","x":-23},{"title":"other","minimized":true}]);
    let (result, action) =
        tokio::join!(f.server.list_windows(), f.reply(1, json!({"ok":true,"data":{"windows":windows,"person":"handed back"}})));
    assert_eq!(action, Action::ListWindows);
    assert_eq!(serde_json::from_str::<Value>(result_text(&result, false)).unwrap(), windows);
    assert_eq!(result.content[1].as_text().unwrap().text, "Note: handed back.");
    let (next, _) = tokio::join!(f.server.list_windows(), f.reply(2, json!({"ok":true,"data":{"windows":[]}})));
    assert_eq!(next.content.len(), 1);
}

#[tokio::test]
async fn an_empty_tree_search_reports_its_scope_and_limit() {
    let f = Fixture::new().await;
    let input = args(json!({"window":"Docs","depth":3,"offscreen":true,"find":"needle"}));
    let (result, action) =
        tokio::join!(f.server.ui_tree(input), f.reply(1, json!({"ok":true,"data":{"tree":"","nodes":37,"too_deep":true}})));
    assert_eq!(action, Action::UiTree { window: Some("Docs".into()), depth: Some(3), find: Some("needle".into()), offscreen: true });
    let text = result_text(&result, false);
    assert!(text.contains("\"needle\" (37 controls searched)") && text.contains("were not searched"), "{text}");
    let (tree, _) = tokio::join!(
        f.server.ui_tree(args(json!({}))),
        f.reply(2, json!({"ok":true,"data":{"tree":"Menu\n","too_deep":true,"left_out":4,"blind_menu":true}}))
    );
    let text = result_text(&tree, false);
    for expected in ["Menu\n", "arrow keys", "are not listed", "4 offscreen controls left out"] {
        assert!(text.contains(expected), "missing {expected:?} in {text:?}");
    }
}

#[tokio::test]
async fn hand_off_filters_the_reason_before_deciding_whether_to_cancel() {
    let f = Fixture::new().await;
    let conflict = f.server.hand_off(args(json!({"reason":"sign in","cancel":true}))).await;
    assert!(result_text(&conflict, true).contains("not both"));
    let (cancelled, action) = tokio::join!(
        f.server.hand_off(args(json!({"reason":"\u{200b}","cancel":true}))),
        f.reply(1, json!({"ok":true,"data":{"state":"agent"}}))
    );
    assert_eq!(action, Action::HandOff { reason: None, cancel: true, stop: false });
    assert_eq!(result_text(&cancelled, false), "request taken back: it is your turn");
}

#[tokio::test]
async fn launch_says_what_was_added_to_the_programs_args() {
    let f = Fixture::new().await;
    let added = json!({"ok":true,"data":{"pid":42,"added":["--user-data-dir=C:/s/profiles/1/msedge","--inprivate"],"profile":["C:/s/profiles/1/msedge"],"profile_made":true}});
    let again = json!({"ok":true,"data":{"pid":45,"added":["--user-data-dir=C:/s/profiles/1/msedge","--inprivate"],"profile":["C:/s/profiles/1/msedge"],"profile_made":false}});
    for (seq, data, said) in [
        (1, added, Some("with --user-data-dir=C:/s/profiles/1/msedge --inprivate added in front of its args (a profile folder of this session's own: new and empty")),
        // Edge given its own folder: only --inprivate, no folder of the session's.
        (2, json!({"ok":true,"data":{"pid":43,"added":["--inprivate"],"profile":[]}}), Some("with --inprivate added in front of its args\n")),
        (3, json!({"ok":true,"data":{"pid":44}}), None),
        // The same folder again: not said to be new.
        (4, again, Some("added in front of its args (the profile folder of this session's own that an earlier launch made: what was signed in to")),
    ] {
        let (result, action) = tokio::join!(f.server.launch(args(json!({"command":"msedge","args":["about:blank"]}))), f.reply(seq, data));
        assert!(matches!(action, Action::Launch { ref command, ref args } if command == "msedge" && args == &["about:blank"]), "sent as asked");
        let text = format!("{}\n", result_text(&result, false));
        match said {
            Some(said) => assert!(text.contains(said), "{text}"),
            None => assert!(!text.contains("added"), "{text}"),
        }
        assert!(text.starts_with(&format!("launched msedge (pid {})", 41 + seq)), "{text}");
    }
}
