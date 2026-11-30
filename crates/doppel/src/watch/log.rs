//! What the window says of what was done: the log of the session on screen (its rows, newest first), and the words
//! for an agent's action and for how long ago something was.

use super::*;

/// One thing in the log at the right of the picture.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Event {
    /// The first row of a session, with its desktop (`desk`). `started`: the row is of when the session
    /// started; otherwise (that is not known) of when this window began to show it.
    Began { desk: String, started: bool },
    Did(LastAction),
}

/// Since when the first row of a session's log is, and whether that is the session's start: it is, as long
/// ago as the agent's server wrote who it is into the session's folder (`age`, which it does on starting the
/// session); when that cannot be told, the row is of now, when this window began to show the session.
pub(super) fn began_at(age: Option<Duration>, now: Instant) -> (bool, Instant) {
    match age.and_then(|d| now.checked_sub(d)) {
        Some(t) => (true, t),
        None => (false, now),
    }
}

/// How much of the log is kept: more than a window on any screen shows of it.
const LOG_MAX: usize = 100;

/// Put `event` at the head of the log; the oldest goes when there are more than LOG_MAX.
pub(super) fn logged(log: &mut std::collections::VecDeque<(Event, Instant)>, event: Event, now: Instant) {
    log.push_front((event, now));
    log.truncate(LOG_MAX);
}

/// The action `n` could not be done, the desktop says after it was logged: its row says so.
pub(super) fn failed(log: &mut std::collections::VecDeque<(Event, Instant)>, n: u64) {
    for (event, _) in log.iter_mut() {
        if let Event::Did(a) = event
            && a.n == n
            && !a.is_failed()
        {
            a.failed.insert(0, n);
        }
    }
}

/// A row of the log for `event`: the sign for its kind, what was done (and that it failed), and to what or
/// with what.
pub(super) fn row_of(event: &Event) -> (char, String, String) {
    const SCREEN: char = '\u{E7F4}';
    const MOUSE: char = '\u{E962}';
    const LETTERS: char = '\u{E8D2}';
    const KEYS: char = '\u{E765}';
    const PROGRAM: char = '\u{E756}';
    const WINDOW: char = '\u{E737}';
    let a = match event {
        Event::Began { desk, started } => return (SCREEN, if *started { W::RowSessionStarted } else { W::RowWatchStarted }.s().into(), desk.clone()),
        Event::Did(a) => a,
    };
    let (name, value) = a.text.split_once('\u{1f}').unwrap_or((a.text.as_str(), ""));
    let target = if name.is_empty() { a.x.zip(a.y).map(|(x, y)| format!("({x}, {y})")).unwrap_or_default() } else { format!("\"{}\"", short(name, 30)) };
    let (sign, what, detail) = match a.kind.as_str() {
        "click" => (MOUSE, W::RowClick.s(), target),
        "right_click" => (MOUSE, W::RowRightClick.s(), target),
        "double_click" => (MOUSE, W::RowDoubleClick.s(), target),
        "drag" => (MOUSE, W::RowDrag.s(), target),
        "scroll" => (MOUSE, W::RowScroll.s(), format!("{}{}", a.x.zip(a.y).map(|(x, y)| format!("({x}, {y}) ")).unwrap_or_default(), if a.text == "down" { W::Down } else { W::Up }.s())),
        "type" => (LETTERS, W::RowTyped.s(), format!("\"{}\"", short(&a.text, 40))),
        "set_value" => (LETTERS, W::RowTyped.s(), W::RowSetValue.with(&[("target", &target), ("value", &short(value, 40))])),
        "key" => (KEYS, W::RowKey.s(), a.text.clone()),
        "launch" => (PROGRAM, W::RowLaunch.s(), a.text.rsplit(['\\', '/']).next().unwrap_or(&a.text).to_string()),
        "window" => (WINDOW, W::RowWindow.s(), format!("{target} {}", window_op(value))),
        other => (MOUSE, other, target),
    };
    (sign, if a.is_failed() { W::RowFailed.with(&[("what", what)]) } else { what.to_string() }, detail)
}

/// What was done to a window, in the viewer's words.
fn window_op(op: &str) -> &str {
    match op {
        "restore" => W::OpRestore.s(),
        "minimize" => W::OpMinimize.s(),
        "maximize" => W::OpMaximize.s(),
        "front" => W::OpFront.s(),
        "close" => W::OpClose.s(),
        "move" => W::OpMove.s(),
        other => other,
    }
}

pub(super) fn ago(d: Duration) -> String {
    match d.as_secs() {
        0 => W::AgoNow.s().into(),
        s if s < 60 => W::AgoSecs.with(&[("n", &s.to_string())]),
        s => W::AgoMins.with(&[("n", &(s / 60).to_string())]),
    }
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.replace(['\r'], "").replace('\n', " ⏎ ").replace('\t', " ⇥ ");
    let cut: String = one.chars().take(n).collect();
    if cut.chars().count() < one.chars().count() { format!("{cut}…") } else { cut }
}

/// The status line's words for an action, for the person watching.
pub fn describe(a: &LastAction) -> String {
    let (name, value) = match a.text.split_once('\u{1f}') {
        Some((n, v)) => (n, v),
        None => (a.text.as_str(), ""),
    };
    let target = if name.is_empty() {
        a.x.zip(a.y).map(|(x, y)| format!("({x}, {y})")).unwrap_or_default()
    } else {
        format!("\"{}\"", short(name, 30))
    };
    match a.kind.as_str() {
        "click" => W::DescClick.with(&[("target", &target)]),
        "right_click" => W::DescRightClick.with(&[("target", &target)]),
        "double_click" => W::DescDoubleClick.with(&[("target", &target)]),
        "type" => W::DescType.with(&[("text", &short(&a.text, 40))]),
        "key" => W::DescKey.with(&[("key", &a.text)]),
        "scroll" => W::DescScroll.with(&[("way", if a.text == "down" { W::Down } else { W::Up }.s())]),
        "drag" => W::DescDrag.with(&[("target", &target)]),
        "launch" => W::DescLaunch.with(&[("program", a.text.rsplit(['\\', '/']).next().unwrap_or(&a.text))]),
        "set_value" => W::DescSetValue.with(&[("target", &target), ("value", &short(value, 40))]),
        "window" => W::DescWindow.with(&[("target", &target), ("op", window_op(value))]),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::sessions::look_order;

    fn act(kind: &str, x: Option<i32>, text: &str) -> LastAction {
        LastAction { n: 1, kind: kind.into(), x, y: x, rect: None, text: text.into(), failed: Vec::new() }
    }

    #[test]
    fn describes_actions_in_korean() {
        assert_eq!(describe(&act("click", Some(10), "")), "(10, 10) 클릭");
        assert_eq!(describe(&act("click", Some(10), "Save")), "\"Save\" 클릭");
        assert_eq!(describe(&act("type", None, "hi\nthere")), "글자 입력: \"hi ⏎ there\"");
        assert_eq!(describe(&act("key", None, "ctrl+s")), "키 누름: ctrl+s");
        assert_eq!(describe(&act("set_value", Some(1), "Field\u{1f}값")), "\"Field\" 칸에 입력: \"값\"");
        assert_eq!(describe(&act("window", None, "메모\u{1f}restore")), "\"메모\" 창 복원");
        assert_eq!(describe(&act("launch", None, r"C:\Program Files\Edge\msedge.exe")), "프로그램 실행: msedge.exe");
        assert_eq!(describe(&act("type", None, &"가".repeat(50))), format!("글자 입력: \"{}…\"", "가".repeat(40)));
    }

    #[test]
    fn an_action_that_failed_says_so_and_the_session_on_screen_is_looked_at_first() {
        let now = Instant::now();
        let mut log = std::collections::VecDeque::new();
        for n in 1..=3 {
            logged(&mut log, Event::Did(LastAction { n, ..act("launch", None, "a.exe") }), now);
        }
        failed(&mut log, 2);
        failed(&mut log, 2);
        failed(&mut log, 9); // no row of it: nothing
        assert_eq!(log.iter().map(|(e, _)| row_of(e).1).collect::<Vec<_>>(), ["실행", "실행 실패", "실행"]);
        // An action that tells of one before it that failed is not one that failed.
        logged(&mut log, Event::Did(LastAction { n: 4, failed: vec![2], ..act("key", None, "a") }), now);
        assert_eq!(row_of(&log[0].0).1, "키");
        // A scroll says where.
        let scroll = LastAction { y: Some(200), ..act("scroll", Some(100), "down") };
        assert_eq!(row_of(&Event::Did(scroll)).2, "(100, 200) 아래로");
        assert_eq!(row_of(&Event::Did(act("scroll", None, "up"))).2, "위로");

        let (a, b, c) = (PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c"));
        assert_eq!(look_order(&[&a, &b, &c], Some(&c)), [2, 0, 1]);
        assert_eq!(look_order(&[&a, &b, &c], None), [0, 1, 2]);
        assert_eq!(look_order(&[&a, &b], Some(&c)), [0, 1]);
        assert!(look_order(&[], Some(&c)).is_empty());
    }

    #[test]
    fn the_log_says_what_was_done_newest_first() {
        let row = |kind: &str, x: Option<i32>, text: &str| {
            let (_, what, detail) = row_of(&Event::Did(act(kind, x, text)));
            format!("{what} | {detail}")
        };
        assert_eq!(row("click", Some(10), ""), "클릭 | (10, 10)");
        assert_eq!(row("double_click", Some(10), "Save"), "더블클릭 | \"Save\"");
        assert_eq!(row("type", None, "hi\nthere"), "입력 | \"hi ⏎ there\"");
        assert_eq!(row("set_value", Some(1), "Field\u{1f}값"), "입력 | \"Field\" 칸에 \"값\"");
        assert_eq!(row("key", None, "ctrl+s"), "키 | ctrl+s");
        assert_eq!(row("scroll", Some(1), "down"), "스크롤 | (1, 1) 아래로");
        assert_eq!(row("launch", None, r"C:\Program Files\Edge\msedge.exe"), "실행 | msedge.exe");
        assert_eq!(row("window", None, "메모\u{1f}minimize"), "창 | \"메모\" 최소화");
        assert_eq!(row("something new", Some(3), ""), "something new | (3, 3)");
        // The first row of a session: when it started, or (that is not known) when this window began to show it.
        let began = |started| row_of(&Event::Began { desk: "숨은 데스크탑 1280×800".into(), started });
        assert_eq!((began(true).1.as_str(), began(true).2.as_str()), ("세션 시작", "숨은 데스크탑 1280×800"));
        assert_eq!(began(false).1, "보기 시작");
        let now = Instant::now() + Duration::from_secs(3600);
        assert_eq!(began_at(Some(Duration::from_secs(90)), now), (true, now - Duration::from_secs(90)));
        assert_eq!(began_at(None, now), (false, now));
        // Longer ago than this computer's clock goes back: as if not known.
        assert_eq!(began_at(Some(Duration::from_secs(u64::MAX / 4)), now), (false, now));
        // Kinds of one sort share a sign; a click and typing do not.
        assert_eq!(row_of(&Event::Did(act("click", None, ""))).0, row_of(&Event::Did(act("drag", None, ""))).0);
        assert_ne!(row_of(&Event::Did(act("click", None, ""))).0, row_of(&Event::Did(act("type", None, "a"))).0);

        // The newest is at the head, and no more than LOG_MAX are kept.
        let (mut log, now) = (std::collections::VecDeque::new(), Instant::now());
        for n in 0..LOG_MAX as u64 + 5 {
            logged(&mut log, Event::Did(LastAction { n, ..act("key", None, "a") }), now);
        }
        assert_eq!(log.len(), LOG_MAX);
        assert!(matches!(&log[0].0, Event::Did(a) if a.n == LOG_MAX as u64 + 4));
        assert!(matches!(&log[LOG_MAX - 1].0, Event::Did(a) if a.n == 5));
    }
}
