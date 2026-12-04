use super::*;

#[tokio::test]
async fn wait_requires_one_condition_even_when_idle_is_false() {
    let server = Doppel::default();
    for invalid in [
        json!({}), json!({"idle": false}), json!({"title":"a", "title_gone":"b"}),
        json!({"control":"ok", "idle":true}), json!({"title_gone":"a", "control":"b"}),
    ] {
        let error = server.do_wait_for(args(invalid.clone()).0).await.unwrap_err();
        assert!(error.contains("exactly one"), "{invalid}: {error}");
    }
    for condition in [json!({"title":"a"}), json!({"title_gone":"b"}), json!({"control":"c"})] {
        let mut single = condition;
        single["idle"] = json!(false);
        let error = server.do_wait_for(args(single.clone()).0).await.unwrap_err();
        assert!(error.contains("call session_start"), "{single}: {error}");
    }
}

#[tokio::test]
async fn idle_wait_sends_clamped_times_and_reports_the_guests_elapsed_time() {
    let f = Fixture::new().await;
    for (seq, options, quiet, limit) in [
        (1, json!({"idle":true}), 500, 10_000),
        (2, json!({"idle":true,"quiet_ms":0,"timeout_ms":1}), 100, 100),
        (3, json!({"idle":true,"quiet_ms":12_000,"timeout_ms":90_000}), 10_000, 60_000),
        (4, json!({"idle":true,"quiet_ms":730,"timeout_ms":1520}), 730, 1520),
    ] {
        let (result, action) = tokio::join!(
            f.server.wait_for(args(options)),
            f.reply(seq, json!({"ok":true,"data":{"waited_ms":1230}})),
        );
        assert!(matches!(action, Action::WaitIdle { quiet_ms, timeout_ms } if (quiet_ms, timeout_ms) == (quiet, limit)));
        let text = result_text(&result, false);
        assert!(text.contains(&format!("{quiet} ms")) && text.contains("waited 1.2 s"), "{text}");
    }
}

#[tokio::test]
async fn a_title_wait_waits_for_the_windows_first_picture_and_says_when_there_is_none() {
    let f = Fixture::new().await;
    let windows = json!({"ok":true,"data":{"windows":[{"title":"other"},{"title":"Docs - Edge"}]}});
    // Drawn; still one colour when the guest's wait ran out; the window gone meanwhile (no answer to judge by).
    for (seq, data, note) in [(1, json!({"painted":true,"waited_ms":120}), false), (3, json!({"painted":false,"waited_ms":3000}), true), (5, json!({"waited_ms":0}), false)] {
        let guest = async {
            assert!(matches!(f.reply(seq, windows.clone()).await, Action::ListWindows));
            let action = f.reply(seq + 1, json!({"ok":true,"data":data})).await;
            // The whole title, so the guest finds that window; at most 3 s, well inside the 10 s the caller gave.
            assert!(matches!(action, Action::WaitPainted { ref window, timeout_ms: 3000 } if window == "Docs - Edge"), "{action:?}");
        };
        let (result, ()) = tokio::join!(f.server.wait_for(args(json!({"title":"docs"}))), guest);
        let text = result_text(&result, false);
        assert!(text.starts_with("window \"Docs - Edge\" after "), "{text}");
        assert_eq!(text.contains("had still not drawn itself 3.0 s later"), note, "{text}");
    }
}

#[tokio::test]
async fn control_wait_retries_a_missing_or_busy_window_and_stops_on_other_errors() {
    let f = Fixture::new().await;
    let options = json!({"control":"applyButton","window":"Settings","timeout_ms":5000});
    let found = "@7.2 Button Apply [10,20,30,40]";
    let guest = async {
        for (seq, reply) in [
            (1, json!({"ok":false,"error":"no window title contains Settings"})),
            (2, json!({"ok":false,"error":"Settings does not answer UI Automation"})),
            (3, json!({"ok":true,"data":{"tree":""}})),
            (4, json!({"ok":true,"data":{"tree":found}})),
        ] {
            let action = f.reply(seq, reply).await;
            assert!(matches!(action, Action::UiTree { window: Some(w), find: Some(s), .. } if w == "Settings" && s == "applyButton"));
        }
    };
    let (result, ()) = tokio::join!(f.server.wait_for(args(options.clone())), guest);
    assert!(result_text(&result, false).ends_with(found));

    let why = "the person has control of the agent desktop";
    let (result, _) = tokio::join!(f.server.wait_for(args(options)), f.reply(5, json!({"ok":false,"error":why})));
    assert_eq!(result_text(&result, true), why);
}

#[tokio::test]
async fn batch_does_not_send_its_next_step_after_the_session_changes() {
    let f = Fixture::new().await;
    let steps = args(json!({"steps":[{"tool":"key","keys":"enter"},{"tool":"type_text","text":"old session"}]}));
    // If the second step is sent, let it finish at once and leave evidence that it consumed this reply.
    let next_reply = f.dir.join(response_name(2));
    std::fs::write(&next_reply, br#"{"seq":2,"ok":true}"#).unwrap();
    let change_session = async {
        let _session = f.server.session.lock().await;
        f.server.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    };
    // The first step takes the lock; the generation change queues behind it before the guest answers.
    let (result, (), first) = tokio::join!(biased;
        f.server.batch(steps), change_session, f.reply(1, json!({"ok":true})),
    );
    assert!(matches!(first, Action::Key { keys } if keys == "enter"));
    let text = result_text(&result, true);
    assert!(text.contains("2. FAILED") && text.contains("stopped or restarted"), "{text}");
    assert!(next_reply.exists(), "no input was sent for the new generation");
}

#[tokio::test]
async fn a_closed_sandbox_never_asks_the_reused_mailbox_whether_to_stop() {
    let f = Fixture::new().await;
    let reply = f.dir.join(response_name(1));
    std::fs::write(&reply, br#"{"seq":1,"ok":true,"data":{"state":"person"}}"#).unwrap();
    let mut guard = f.server.session.lock().await;
    assert_eq!(may_stop(guard.as_mut().unwrap()).await, Ok(()));
    assert!(reply.exists());
    assert_eq!(std::fs::read(f.dir.join(INBOX_NAME)).unwrap(), doppel_proto::empty_inbox());
}
