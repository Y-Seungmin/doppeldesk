//! The words of `doppel watch` and the tray, in English and Korean, all here. Each is a key with both languages
//! on one line, so neither can be missing; a `{name}` in one is a value put in (`W::with`) and is in the other
//! too (checked below).
//!
//! The language: the person's choice in the registry (HKCU\Software\doppeldesk, `Language`: "en" or "ko"), else
//! the language Windows shows its own words in (Korean when that is Korean), else English. It is read once per
//! process: the tray reads it again when the person chooses in its menu; a viewer already open keeps its own.

use crate::tray::{OWN_KEY, write_value};
use std::sync::atomic::{AtomicU8, Ordering};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Ko,
}

macro_rules! words {
    ($($key:ident: $en:literal, $ko:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum W {
            $($key,)*
        }

        impl W {
            #[cfg(test)]
            const ALL: &'static [W] = &[$(W::$key,)*];

            pub fn in_lang(self, l: Lang) -> &'static str {
                match (self, l) {
                    $((W::$key, Lang::En) => $en, (W::$key, Lang::Ko) => $ko,)*
                }
            }
        }
    };
}

words! {
    // The tray: its notices, menu and tooltip.
    TrayOpened: "{agent} opened its desktop", "{agent}가 자기 데스크탑을 열었음";
    TrayOpenedMany: "{n} agents opened their desktops", "에이전트 {n}개가 자기 데스크탑을 열었음";
    TrayClickToOpen: "Click to open the viewer", "눌러서 보기 창 열기";
    TrayClickToOpenAfter: "{what} · Click to open the viewer", "{what} · 눌러서 보기 창 열기";
    TrayCalls: "{agent} needs you", "{agent}가 부름";
    TrayCallsMany: "{n} agents need you", "에이전트 {n}개가 부름";
    TrayNoSessions: "No sessions running", "돌고 있는 세션 없음";
    TrayOpenViewer: "Open the viewer", "보기 창 열기";
    TrayNotify: "Notify me of new sessions", "새 세션 알림";
    TrayAutostart: "Start with Windows", "Windows 시작할 때 켜기";
    TrayAutostartTooLong: "Start with Windows (the install path is too long)", "Windows 시작할 때 켜기 (설치 경로가 너무 김)";
    TrayLanguage: "Language", "언어";
    TrayLanguageWindows: "Use Windows language", "Windows 언어 따라가기";
    TrayEnglish: "English", "English";
    TrayKorean: "한국어", "한국어";
    TrayQuit: "Quit", "끝내기";
    TraySkill: "Install the Claude Code skill (optional)", "Claude Code용 스킬 설치 (선택)";
    TraySkillNo: "Not installed", "안 깔림";
    TraySkillSame: "Installed", "깔림";
    TraySkillDiffers: "Not this version's", "이 버전 것과 다름";
    TraySkillDone: "Claude Code skill installed", "Claude Code용 스킬을 설치했음";
    TraySkillWhere: "In {path}", "{path}에 넣었음";
    TraySkillFailed: "Couldn't install the Claude Code skill", "Claude Code용 스킬을 설치하지 못했음";
    TraySkillThere: "A Claude Code skill is there already", "Claude Code용 스킬이 이미 있음";
    TraySkillBlocked: "Something else is where the Claude Code skill goes", "Claude Code용 스킬 자리에 다른 것이 있음";
    TraySkillFolder: "{path} is a folder, so neither the tray nor doppel skill install can put the skill there. Move it, then choose this again.", "{path} 자리에 폴더가 있어서 트레이도 doppel skill install도 스킬을 넣지 못함. 그 폴더를 옮긴 뒤 다시 고르면 됨.";
    TraySkillHow: "The tray leaves it as it is. To put this version's in its place, run doppel skill install (the one there is kept beside it, as SKILL.md.bak).", "트레이는 그대로 둠. 이 버전 것으로 바꾸려면 doppel skill install 을 실행(있던 것은 옆에 SKILL.md.bak으로 남겨 둠).";
    TraySessions: "Sessions", "세션";
    SessionByPerson: "You're in control (agent paused)", "사람이 조작 중 (에이전트는 멈춤)";
    SessionWaits: "Waiting for you: {reason}", "사람을 기다림: {reason}";
    SessionBusy: "Working · {backend}", "작업 중 · {backend}";
    SessionQuiet: "Idle · {backend}", "조용함 · {backend}";
    SessionNoActions: "No actions yet · {backend}", "아직 동작 없음 · {backend}";
    TipCalls: "doppeldesk · sessions: {n}, waiting for you: {calls}", "doppeldesk · 세션 {n}개, 사람을 기다리는 세션 {calls}개";
    TipNone: "doppeldesk · No sessions running", "doppeldesk · 돌고 있는 세션 없음";
    TipQuiet: "doppeldesk · sessions: {n}, all idle", "doppeldesk · 세션 {n}개, 모두 조용함";
    TipBusy: "doppeldesk · sessions: {n}, working: {b}", "doppeldesk · 세션 {n}개, 작업 중 {b}개";

    // Both.
    HiddenDesktop: "Hidden desktop", "숨은 데스크탑";
    AgoNow: "just now", "방금";
    AgoSecs: "{n} sec ago", "{n}초 전";
    AgoMins: "{n} min ago", "{n}분 전";
    AgoHours: "{n} hr ago", "{n}시간 전";
    NoActionsYet: "No actions yet", "아직 동작 없음";

    // The viewer (`doppel watch`).
    WindowTitle: "doppeldesk - Agent screen", "doppeldesk - 에이전트 화면";
    Agent: "Agent", "에이전트";
    Sandbox: "Sandbox", "샌드박스";
    NoteAuto: "Auto uses your Windows wallpaper. It's also used if a picture you chose is deleted.", "자동 = Windows 바탕화면. 고른 그림이 지워지면 자동으로 돌아감.";
    NotePel: "Pel is doppeldesk's own backdrop.", "펠 = doppeldesk 기본 바탕.";
    NoteBuiltin: "A built-in Windows wallpaper (C:\\Windows\\Web\\Wallpaper).", "Windows 기본 배경 (C:\\Windows\\Web\\Wallpaper).";
    NoteFile: "Remembers the file's path. If the file is removed, Auto is used.", "고른 파일 경로를 기억함. 파일이 없어지면 자동으로 돌아감.";
    NoteColour: "Click the colour again to choose a different one.", "색을 한 번 더 누르면 다른 색을 고를 수 있음.";
    NoteNone: "Shows the agent desktop's actual background (a plain colour).", "에이전트 데스크탑의 실제 바탕(단색)을 그대로 보여 줌.";
    FilterPictures: "Pictures", "그림";
    FilterAll: "All files", "모든 파일";
    RowSessionStarted: "Session started", "세션 시작";
    RowWatchStarted: "Started watching", "보기 시작";
    RowClick: "Click", "클릭";
    RowRightClick: "Right-click", "오른쪽 클릭";
    RowDoubleClick: "Double-click", "더블클릭";
    RowDrag: "Drag", "끌기";
    RowScroll: "Scroll", "스크롤";
    Down: "down", "아래로";
    Up: "up", "위로";
    RowTyped: "Type", "입력";
    RowSetValue: "{target}", "{target} 칸";
    RowKey: "Key", "키";
    RowLaunch: "Launch", "실행";
    RowWindow: "Window", "창";
    RowFailed: "{what} failed", "{what} 실패";
    OpRestore: "restored", "복원";
    OpMinimize: "minimized", "최소화";
    OpMaximize: "maximized", "최대화";
    OpFront: "brought to front", "앞으로";
    OpClose: "closed", "닫기";
    OpMove: "moved", "옮기기";
    DescClick: "Clicked {target}", "{target} 클릭";
    DescRightClick: "Right-clicked {target}", "{target} 오른쪽 클릭";
    DescDoubleClick: "Double-clicked {target}", "{target} 더블클릭";
    DescType: "Typed", "글자 입력";
    DescKey: "Pressed {key}", "키 누름: {key}";
    DescScroll: "Scrolled {way}", "스크롤 {way}";
    DescDrag: "Dragged to {target}", "{target}까지 끌기";
    DescLaunch: "Launched {program}", "프로그램 실행: {program}";
    DescSetValue: "Set {target}", "{target} 칸에 입력";
    DescWindow: "Window {target} {op}", "{target} 창 {op}";
    ProblemGaveUp: "The agent screen was too busy and your input timed out.", "에이전트 화면이 바빠서 입력이 제때 실행되지 못함, 실행된 것 없음";
    ProblemEarlierSession: "That input was for an earlier session and didn't go through.", "이전 세션에 보낸 입력이라 실행되지 않음";
    ProblemOtherViewer: "Another viewer has control, so your input didn't go through.", "다른 보기 창이 조작 중이라 실행되지 않음";
    ProblemControlEnded: "Control had ended, so nothing went through · Ctrl+] to take it again", "조작이 끝나 있어서 실행된 것 없음 · Ctrl+]로 다시 잡기";
    ProblemNotReleased: "This window is still releasing control. Try again in 5 s.", "이 창의 조작이 아직 안 풀림, 5초 안에 풀리니 그 뒤에 다시 잡기";
    ProblemStopping: "The agent is ending the session, so you can't take control.", "에이전트가 세션을 끝내는 중이라 조작을 잡지 못함";
    ProblemNotInControl: "Take control first to send input · Ctrl+]", "조작 중인 창의 입력만 실행됨 · Ctrl+]로 먼저 잡기";
    ProblemExpired: "The agent screen was too busy and your input didn't go through.", "에이전트 화면이 바빠서 입력이 실행되지 못함";
    ProblemOldHelper: "This session is from an older version. Restart it to take control.", "예전 버전에서 시작한 세션임, 다시 시작해야 조작 가능";
    ProblemNotGiven: "The agent screen didn't hand over control.", "에이전트 화면이 이 창에 조작을 주지 않음";
    ProblemNoAnswer: "Some input wasn't acknowledged.", "입력에 답이 없음";
    ProblemTooBig: "That input is too large to send.", "너무 큰 입력이라 보내지 않음";
    ProblemMayNotHave: "Some of your input may not have gone through. Check the screen.", "입력 일부가 실행되지 않았을 수 있음, 화면을 확인하기";
    NoScreenToControl: "There's no agent screen to control yet", "조작할 에이전트 화면이 아직 없음";
    BackToWatching: "The session changed or ended, so you're back to watching.", "조작하던 세션이 바뀌거나 끝나서 보기로 돌아옴";
    Working: "Working", "작업 중";
    Idle: "Idle", "대기 중";
    Lost: "Disconnected", "끊김";
    LostSaid: "Last frame · no response from the agent desktop", "마지막 화면 · 게스트 응답 없음";
    TakingOver: "Taking over", "넘겨받는 중";
    TakingOverSaid: "Waiting for the agent screen to respond", "에이전트 화면의 답을 기다림";
    InControl: "In control", "조작 중";
    InControlSaid: "Clicks, scrolling and keys go to the agent screen · agent paused", "클릭·휠·키가 에이전트 화면으로 감 · 에이전트는 멈춰 있음";
    Asking: "Needs you", "부름";
    AskingSaid: "{reason} · Ctrl+] to take control", "{reason} · Ctrl+]로 조작 시작";
    NoReason: "(no reason given)", "(이유 없음)";
    OtherWindowInControl: "Another window has control", "다른 창에서 조작 중";
    AgentPaused: "The agent is paused", "에이전트는 멈춰 있음";
    Reconnected: "Reconnected", "다시 붙음";
    FailedSaid: "Failed · {what}", "실패 · {what}";
    NothingDoneYet: "No actions yet", "아직 한 일 없음";
    LastSession: "Last session: {who} · ended {ago}", "마지막 세션: {who} · {ago} 끝남";
    FootOneAgo: "1 action · last {ago}", "1번 동작 · 마지막 {ago}";
    FootManyAgo: "{n} actions · last {ago}", "{n}번 동작 · 마지막 {ago}";
    FootOne: "1 action", "1번 동작";
    FootMany: "{n} actions", "{n}번 동작";
    LostBold: "Connection lost", "화면이 끊김.";
    LostText: "No response from the agent desktop · reconnecting…", "게스트가 응답 없음 · 다시 붙는 중…";
    ControlBar: "Clicks, scrolling and keys in this window go to the agent screen", "이 창의 클릭·휠·키가 에이전트 화면으로 감";
    BackLink: "Back to watching", "보기로 돌아가기";
    HintGiveBack: "Ctrl+] hand back", "Ctrl+] 돌려주기";
    HintTake: "Ctrl+] take control", "Ctrl+] 조작";
    TileAuto: "Auto", "자동";
    TilePel: "Pel", "펠";
    TileFile: "Choose a file", "파일에서\n고르기";
    TilePlain: "Plain", "단색";
    TileAsIs: "Agent screen\nas is", "에이전트\n화면 그대로";
    Follow: "Follow", "따라가기";
    All: "All", "전체";
    Control: "Control", "조작";
    SheetTitle: "View settings", "보기 설정";
    AutoCamera: "Auto camera", "자동 카메라";
    AutoCameraSaid: "Zooms in and follows where the agent acts. When off, zoom with the wheel.", "동작하는 곳으로 확대해 따라감. 꺼도 휠로 직접 확대 가능";
    Backdrop: "Backdrop", "바탕";
    BackdropSaid: "Your wallpaper is only drawn in this window. It never appears in the agent's screenshots.", "내 바탕화면은 이 창에서만 그려지고 에이전트 스크린샷엔 안 들어감";
    ToastOpened: " opened its desktop", "가 자기 데스크탑을 열었음";
    Done: "Done", "다 했음";
    AgentAsks: "The agent needs you", "에이전트가 부름";
    LogTitle: "Action log", "동작 기록";
    EmptyTitle: "The agent's screen appears here", "에이전트 화면이 여기에 뜸";
    EmptySaid: "When an agent below starts a session, it appears here right away.", "아래 에이전트가 doppeldesk 세션을 열면 바로 보이고, 동작마다 포인터가 따라 움직임.";
    ConnectedAgents: "Connected agents", "연결된 에이전트";
    Registered: "doppeldesk is registered", "doppeldesk 등록됨";
    NotRegistered: "doppeldesk isn't registered", "doppeldesk 등록 안 됨";
    SayThis: "To start, tell an agent something like this", "에이전트한테 이렇게 말하면 시작됨";
    ExamplePrompt: "Use doppeldesk to open Edge and find tomorrow's weather", "doppeldesk로 Edge 열어서 내일 날씨 찾아 줘";
    Composing: "composing {text}", "조합 중 {text}";
}

impl W {
    /// In the language of this process.
    pub fn s(self) -> &'static str {
        self.in_lang(lang())
    }

    /// With its `{name}`s filled in.
    pub fn with(self, args: &[(&str, &str)]) -> String {
        fill(self.s(), args)
    }
}

/// `template` with each `{name}` that is in `args` replaced by its value. One pass: what a value holds (a window
/// title with "{n}" in it) is not looked at again.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let named = after.find('}').and_then(|close| args.iter().find(|(n, _)| *n == &after[..close]).map(|(_, v)| (*v, close)));
        match named {
            Some((value, close)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

const LANGUAGE_VALUE: PCWSTR = w!("Language");
/// 0 while not read yet, else 1 + the language.
static NOW: AtomicU8 = AtomicU8::new(0);

/// The language of this process (in tests, Korean: what they compare against does not hang on this PC; English
/// only for a picture taken by hand with DOPPEL_TEST_LANG=en, such as `tray::menu_preview`).
pub fn lang() -> Lang {
    if cfg!(test) {
        return if std::env::var_os("DOPPEL_TEST_LANG").is_some_and(|v| v == "en") { Lang::En } else { Lang::Ko };
    }
    match NOW.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Ko,
        _ => {
            let l = chosen().unwrap_or_else(windows_lang);
            NOW.store(if l == Lang::Ko { 2 } else { 1 }, Ordering::Relaxed);
            l
        }
    }
}

/// What the person chose in the tray; None: the same as Windows. Only a REG_SZ is a choice: a value of another
/// kind, or a longer one, is not (RRF_NOEXPAND: without it a REG_EXPAND_SZ would come back expanded, as a REG_SZ).
pub fn chosen() -> Option<Lang> {
    let mut buf = [0u16; 8];
    let mut len = (buf.len() * 2) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, OWN_KEY, LANGUAGE_VALUE, RRF_RT_REG_SZ | RRF_NOEXPAND, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) }.ok().ok()?;
    let wide: Vec<u16> = buf.iter().copied().take_while(|u| *u != 0).collect();
    match String::from_utf16_lossy(&wide).as_str() {
        "en" => Some(Lang::En),
        "ko" => Some(Lang::Ko),
        _ => None,
    }
}

/// Keep the person's choice (None: follow Windows, the value is removed), and use it from now on in this process.
pub fn choose(l: Option<Lang>) {
    let word = match l {
        Some(Lang::En) => Some("en"),
        Some(Lang::Ko) => Some("ko"),
        None => None,
    };
    let wide = word.map(|s| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    write_value(OWN_KEY, LANGUAGE_VALUE, REG_SZ, wide.as_deref());
    NOW.store(0, Ordering::Relaxed);
}

/// Korean when Windows shows its own words in Korean, else English.
fn windows_lang() -> Lang {
    const LANG_KOREAN: u16 = 0x12;
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    if id & 0x3ff == LANG_KOREAN { Lang::Ko } else { Lang::En }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<&str> {
        let mut out: Vec<&str> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n)).collect();
        out.sort();
        out
    }

    #[test]
    fn every_key_has_both_languages_with_the_same_names_to_fill() {
        assert!(W::ALL.len() > 100);
        for &k in W::ALL {
            let (en, ko) = (k.in_lang(Lang::En), k.in_lang(Lang::Ko));
            assert!(!en.trim().is_empty() && !ko.trim().is_empty(), "{k:?} is empty in one language");
            assert_eq!(names(en), names(ko), "{k:?}: {en:?} and {ko:?} fill in different names");
        }
    }

    /// The names a call's list gives: the `("name", ..)` tuples right inside it, not tuples in a value. `rest`:
    /// what follows `.with(&[` on the line.
    fn given_names(rest: &str) -> Vec<&str> {
        let (mut depth, mut quoted, mut escaped, mut out) = (0, false, false, Vec::new());
        for (j, ch) in rest.char_indices() {
            if quoted {
                (quoted, escaped) = (escaped || ch != '"', !escaped && ch == '\\');
                continue;
            }
            match ch {
                '"' => quoted = true,
                '(' | '[' | '{' => {
                    if depth == 0 && ch == '(' {
                        out.extend(rest[j + 1..].strip_prefix('"').and_then(|r| r.split_once("\",")).map(|(n, _)| n));
                    }
                    depth += 1;
                }
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
        }
        out
    }

    /// Each `W::Key.with(&[("name", ..), ..])` in `src` checked: it gives every `{name}` of its key (of both keys
    /// where an `if` picks one); a call is on one line. How many keys were checked, or what is wrong.
    fn check_calls(src: &str) -> Result<usize, String> {
        let mut seen = 0;
        for line in src.lines().filter(|l| l.contains(".with(&[")) {
            let parts: Vec<&str> = line.split(".with(&[").collect();
            for i in 1..parts.len() {
                let rest = parts[i..].join(".with(&[");
                let given = given_names(&rest);
                let head = parts[i - 1].rsplit("])").next().unwrap_or_default().trim_end();
                // The receiver of this .with, just before it: `W::Key`, or `(if .. { W::A } else { W::B })`.
                let receiver = if head.ends_with(')') {
                    let (mut depth, mut start) = (0, 0);
                    for (j, ch) in head.char_indices().rev() {
                        depth += match ch { ')' => 1, '(' => -1, _ => 0 };
                        if depth == 0 {
                            start = j;
                            break;
                        }
                    }
                    // Only a bracketed if/else: brackets right after a name are a call, whose result is no key.
                    let called = head[..start].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                    if called || !head[start..].starts_with("(if ") { "" } else { &head[start..] }
                } else {
                    &head[head.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == '_')).map_or(0, |j| j + 1)..]
                };
                let keys: Vec<&str> = receiver.split("W::").skip(1).filter_map(|p| p.split(|c: char| !c.is_ascii_alphanumeric()).next()).collect();
                // Each branch of a bracketed if/else is a key itself.
                let key_alone = |b: &str| b.trim().strip_prefix("W::").is_some_and(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric()));
                let branches_are_keys = receiver.split('{').skip(1).all(|b| key_alone(b.split('}').next().unwrap_or_default()));
                // A call whose receiver is not a key written there could not be checked: write it so.
                if keys.is_empty() || !branches_are_keys {
                    return Err(format!("a call of words whose receiver is not W::Key on its line: {line}"));
                }
                for key in keys {
                    let k = *W::ALL.iter().find(|k| format!("{k:?}") == key).ok_or_else(|| format!("no key {key}: {line}"))?;
                    if let Some(n) = names(k.in_lang(Lang::En)).into_iter().find(|n| !given.contains(n)) {
                        return Err(format!("{key} fills in {{{n}}}, not given: {line}"));
                    }
                    seen += 1;
                }
            }
        }
        Ok(seen)
    }

    #[test]
    fn every_call_gives_the_names_its_words_fill_in() {
        let mut seen = 0;
        for src in [include_str!("tray.rs"), include_str!("watch.rs"), include_str!("watch/log.rs"), include_str!("watch/paint.rs"), include_str!("watch_look.rs")] {
            seen += check_calls(src).unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(seen > 30, "only {seen} calls found");
        // Only the names at the top of the list are given: one in a value (a tuple there) is not.
        assert!(check_calls(r#"W::DescClick.with(&[("wrong", &format!("{:?}", ("target", "Save")))])"#).is_err());
        assert!(check_calls(r#"W::DescClick.with(&[("target", &W::FailedSaid.with(&[("what", "x")]))])"#) == Ok(2));
        assert!(check_calls(r#"W::FailedSaid.with(&[("x", &W::FailedSaid.with(&[("what", "y")]))])"#).is_err());
        // A bracketed if/else whose every branch is a key is checked; one with a branch that is not, is not.
        assert_eq!(check_calls(r#"(if a { W::FailedSaid } else { W::Done }).with(&[("what", "x")])"#), Ok(2));
        assert!(check_calls(r#"let w = W::DescClick; (if false { W::Done } else { w }).with(&[])"#).is_err());
        // What a call returns is no key written there, though a key is among its arguments.
        assert!(check_calls(r#"let pick = |_: W| W::DescClick; pick(W::Done).with(&[])"#).is_err());
    }

    #[test]
    fn fill_puts_in_each_name_once_and_leaves_the_rest() {
        assert_eq!(fill("{agent} · {n} s", &[("agent", "Claude"), ("n", "4")]), "Claude · 4 s");
        // A value is not looked at again, and a name that is not given stays as it is.
        assert_eq!(fill("{a} {b}", &[("a", "{b}"), ("b", "x")]), "{b} x");
        assert_eq!(fill("{a} {c} {", &[("a", "1")]), "1 {c} {");
        assert_eq!(fill("한 {n}개", &[("n", "3")]), "한 3개");
    }

    #[test]
    fn the_tray_notices_fit_what_windows_shows() {
        // A balloon's title holds 63 UTF-16 units and the tooltip 127 (NOTIFYICONDATAW); with an agent name as the
        // tray cuts it (`tray::NAME_UNITS`, and its ellipsis) and counts of two digits, nothing is cut.
        let agent = format!("{}…", "a".repeat(crate::tray::NAME_UNITS));
        let units = |s: String| s.encode_utf16().count();
        for l in [Lang::En, Lang::Ko] {
            for k in [W::TrayOpened, W::TrayCalls, W::TrayOpenedMany, W::TrayCallsMany] {
                assert!(units(fill(k.in_lang(l), &[("agent", &agent), ("n", "12")])) <= 63, "{k:?} {l:?}");
            }
            for k in [W::TipCalls, W::TipNone, W::TipQuiet, W::TipBusy] {
                assert!(units(fill(k.in_lang(l), &[("n", "12"), ("calls", "12"), ("b", "12")])) <= 127, "{k:?} {l:?}");
            }
        }
    }
}
