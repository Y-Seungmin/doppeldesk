//! `doppel tray`: an icon in the taskbar's notification area for the person beside the agents. Its colour says
//! whether an agent is using its desktop (the agent's colour while it acts, a light teal when it has gone quiet, grey with
//! no session); a click opens the window viewer (`doppel watch`), the menu lists the sessions with when each last
//! acted, and a new session can pop up a notice. Sessions are found the way the viewers find them (the mailbox
//! folders); a session's last action is when its server last wrote `inbox.json`. Sessions belong to the agents'
//! MCP servers, so the tray never stops one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject};
use windows::Win32::System::Console::FreeConsole;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, EnumWindows, FindWindowW,
    GetClassNameW, GetMessageW, GetWindowThreadProcessId, HICON, ICONINFO, IsIconic, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SW_RESTORE, SetForegroundWindow, SetTimer, ShowWindowAsync, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_DRAWITEM, WM_MEASUREITEM, WM_TIMER, WNDCLASSW,
};
use windows::core::{PCWSTR, w};

use crate::text::{Lang, W};
use crate::skill::Installed;
use crate::tray_menu::Item;
#[cfg(test)]
use crate::watch_agent::agent_style;
use crate::watch_agent::style_among;

const CALLBACK: u32 = WM_APP + 1;
/// The icon chosen with the keyboard (NIN_SELECT | NINF_KEY).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const ICON_ID: u32 = 1;
/// A session counts as working while its last action is this recent.
const BUSY: Duration = Duration::from_secs(15);
/// A guest whose beat (`guest-alive.json`) is older than this has gone.
const GUEST_GONE: Duration = Duration::from_secs(10);
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("doppeldesk");
pub(crate) const OWN_KEY: PCWSTR = w!("Software\\doppeldesk");
const NOTIFY_VALUE: PCWSTR = w!("TrayNotify");
const GREY: (u8, u8, u8) = (140, 140, 140);
/// The dot of a session that is quiet, whichever agent's: of the teal of Pel's mark, lighter, so that it is not
/// taken for the pin beside it (the agent's colour made lighter was close to the skin beside it; 2026-11-29).
const QUIET: (f32, f32, f32) = (120.0, 240.0, 225.0);

const CMD_WATCH: usize = 1;
const CMD_NOTIFY: usize = 2;
const CMD_AUTOSTART: usize = 3;
const CMD_QUIT: usize = 4;
const CMD_LANG_WINDOWS: usize = 5;
const CMD_LANG_EN: usize = 6;
const CMD_LANG_KO: usize = 7;
const CMD_SKILL: usize = 8;
const CMD_SESSION: usize = 100;

/// One running session as the tray shows it.
#[derive(Clone, Debug, PartialEq)]
struct Session {
    dir: PathBuf,
    backend: &'static str,
    agent: String,
    colour: (u8, u8, u8),
    /// Milliseconds since its server last asked the guest for something, if it has since the session started.
    idle: Option<u64>,
    /// Its server has written the agent's name (`agent.txt`): a new session is announced only then.
    named: bool,
    /// When its guest wrote ready.json: a session stopped and started again in the same folder between two scans
    /// is a new session.
    ready: SystemTime,
    /// Whose turn it is when not the agent's: it asked for the person, or a person is in control at a viewer.
    hold: Option<doppel_proto::Hold>,
}

impl Session {
    /// What the agent asked the person for, while it waits and nobody has taken control yet.
    fn asks(&self) -> Option<&str> {
        self.hold.as_ref().filter(|h| !h.person).map(|h| h.reason.as_deref().unwrap_or_default())
    }
}

impl Session {
    fn key(&self) -> (PathBuf, SystemTime) {
        (self.dir.clone(), self.ready)
    }
}

struct State {
    local: PathBuf,
    sessions: Vec<Session>,
    /// Sessions (folder, start) already announced or there when the tray started, so each is announced once.
    known: Vec<(PathBuf, SystemTime)>,
    /// Sessions whose request for the person was already announced; one that stops asking and asks again is
    /// announced again.
    asking: Vec<(PathBuf, SystemTime)>,
    look: Option<((u8, u8, u8), bool)>,
    icon: Option<HICON>,
    tip: String,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

pub fn run() -> Result<(), String> {
    unsafe {
        // One tray per user session. Started by Windows at sign-in it has a console of its own: let it go.
        let mutex = CreateMutexW(None, true, w!("Local\\doppeldesk-tray")).map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return Ok(());
        }
        let _ = FreeConsole();
        // The menu is laid out at the DPI of the screen it opens on (`tray_menu`), not scaled up blurred.
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?).join("doppeldesk");
        let mut st = State { local, sessions: Vec::new(), known: Vec::new(), asking: Vec::new(), look: None, icon: None, tip: String::new() };
        st.sessions = scan(&st.local);
        st.known = st.sessions.iter().map(Session::key).collect();
        STATE.with_borrow_mut(|s| *s = Some(st));

        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("DoppeldeskTray");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        // A plain window that is never shown: the notification area and the menu need one.
        let hwnd = CreateWindowExW(Default::default(), class, w!("doppeldesk"), Default::default(), 0, 0, 0, 0, None, None, Some(instance.into()), None)
            .map_err(|e| e.to_string())?;
        add_icon(hwnd);
        SetTimer(Some(hwnd), 1, 1000, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = CloseHandle(mutex);
    }
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // Explorer restarted: the notification area is new and empty.
        static TASKBAR_CREATED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let created = *TASKBAR_CREATED.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated")));
        if msg == created && created != 0 {
            STATE.with_borrow_mut(|s| {
                if let Some(s) = s.as_mut() {
                    s.look = None;
                    s.tip.clear();
                }
            });
            add_icon(hwnd);
            return LRESULT(0);
        }
        match msg {
            WM_TIMER => {
                tick(hwnd);
                LRESULT(0)
            }
            CALLBACK => {
                match (lp.0 as u32) & 0xffff {
                    NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => open_watch(),
                    // With NOTIFYICON_VERSION_4 wParam holds where to open it: the icon, also when chosen with the
                    // keyboard (the pointer may be anywhere then).
                    WM_CONTEXTMENU => menu(hwnd, POINT { x: (wp.0 & 0xffff) as i16 as i32, y: ((wp.0 >> 16) & 0xffff) as i16 as i32 }),
                    _ => {}
                }
                LRESULT(0)
            }
            // The menu's items are drawn by doppeldesk (`tray_menu`): it is told so as their owner. SAFETY: `lp` is
            // that message's own LPARAM, as Windows sent it to this window procedure.
            WM_MEASUREITEM if crate::tray_menu::measure(lp) => LRESULT(1),
            WM_DRAWITEM if crate::tray_menu::draw(lp) => LRESULT(1),
            WM_DESTROY => {
                remove_icon(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_ID, ..Default::default() }
}

fn add_icon(hwnd: HWND) {
    let mut nid = base_data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = CALLBACK;
    STATE.with_borrow_mut(|s| {
        if let Some(s) = s.as_mut() {
            let (colour, strong) = look(&s.sessions);
            let icon = make_icon(colour, strong);
            nid.hIcon = icon.unwrap_or_default();
            let tip = tip(&s.sessions);
            fill(&mut nid.szTip, &tip);
            if let Some(old) = std::mem::replace(&mut s.icon, icon) {
                unsafe { let _ = DestroyIcon(old); }
            }
            s.look = Some((colour, strong));
            s.tip = tip;
        }
    });
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            // Not added (the notification area is not up yet): forget the look, so the next tick tries again.
            STATE.with_borrow_mut(|s| {
                if let Some(s) = s.as_mut() {
                    s.look = None;
                }
            });
            return;
        }
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
}

fn remove_icon(hwnd: HWND) {
    let nid = base_data(hwnd);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Look at the sessions again; change the icon or tip only when they would look different, and announce new ones.
fn tick(hwnd: HWND) {
    let mut notice: Option<(String, String)> = None;
    let mut call = false;
    let mut announced: Vec<(PathBuf, SystemTime)> = Vec::new();
    let mut called: Vec<(PathBuf, SystemTime)> = Vec::new();
    let mut nid = base_data(hwnd);
    STATE.with_borrow_mut(|s| {
        let Some(s) = s.as_mut() else { return };
        s.sessions = scan(&s.local);
        let fresh: Vec<&Session> = s.sessions.iter().filter(|x| x.named && !s.known.contains(&x.key())).collect();
        if !fresh.is_empty() && notify_on() {
            notice = Some(announce(&fresh));
            announced = fresh.iter().map(|x| x.key()).collect();
        }
        // An agent asking for the person is announced whatever the setting for new sessions: it is a request, and
        // it comes before the news.
        let calls: Vec<&Session> = s.sessions.iter().filter(|x| x.asks().is_some() && !s.asking.contains(&x.key())).collect();
        // One balloon per scan. The news the call pushes out is not lost: those sessions stay unknown and are
        // announced by the next scan.
        let wait: Vec<(PathBuf, SystemTime)> = if held_back(notice.is_some(), !calls.is_empty()) { std::mem::take(&mut announced) } else { Vec::new() };
        if !calls.is_empty() {
            notice = Some(call_notice(&calls));
            call = true;
            called = calls.iter().map(|x| x.key()).collect();
        }
        s.asking = s.sessions.iter().filter(|x| x.asks().is_some()).map(|x| x.key()).collect();
        // Keep a session's key while its folder still holds the same start, even if its guest paused a while; a
        // session started again in the same folder has a new start. One without a name yet is announced once it has one.
        let mut known: Vec<(PathBuf, SystemTime)> = s.known.iter().filter(|(d, t)| modified(&d.join(doppel_proto::READY_NAME)) == Some(*t)).cloned().collect();
        for x in s.sessions.iter().filter(|x| x.named) {
            if !known.contains(&x.key()) && !wait.contains(&x.key()) {
                known.push(x.key());
            }
        }
        s.known = known;
        let (colour, strong) = look(&s.sessions);
        if s.look != Some((colour, strong)) {
            let icon = make_icon(colour, strong);
            nid.uFlags |= NIF_ICON;
            nid.hIcon = icon.unwrap_or_default();
            if let Some(old) = std::mem::replace(&mut s.icon, icon) {
                // The shell copies the icon on NIM_MODIFY; the old one is freed after that, below.
                let old_icon = old;
                notice_free(old_icon);
            }
            s.look = Some((colour, strong));
        }
        let tip = tip(&s.sessions);
        if tip != s.tip {
            nid.uFlags |= NIF_TIP | NIF_SHOWTIP;
            fill(&mut nid.szTip, &tip);
            s.tip = tip;
        }
    });
    if let Some((title, body)) = notice {
        nid.uFlags |= NIF_INFO;
        fill(&mut nid.szInfoTitle, &title);
        fill(&mut nid.szInfo, &body);
        nid.dwInfoFlags = notice_flags(call);
    }
    // Fails when the icon was never added (the notification area was not up yet): add it now.
    if nid.uFlags.0 != 0 && unsafe { !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() } {
        add_icon(hwnd);
        // The notice went nowhere: announce those sessions again on the next tick.
        STATE.with_borrow_mut(|s| {
            if let Some(s) = s.as_mut() {
                s.known.retain(|d| !announced.contains(d));
                s.asking.retain(|d| !called.contains(d));
            }
        });
    }
    FREE.with_borrow_mut(|f| {
        for icon in f.drain(..) {
            unsafe { let _ = DestroyIcon(icon); }
        }
    });
}

thread_local! {
    static FREE: std::cell::RefCell<Vec<HICON>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn notice_free(icon: HICON) {
    FREE.with_borrow_mut(|f| f.push(icon));
}

/// The notice for sessions that just started: one names its agent, several are counted.
fn announce(fresh: &[&Session]) -> (String, String) {
    match fresh {
        [one] => (W::TrayOpened.with(&[("agent", &short_units(&one.agent, NAME_UNITS))]), W::TrayClickToOpenAfter.with(&[("what", one.backend)])),
        _ => (W::TrayOpenedMany.with(&[("n", &fresh.len().to_string())]), W::TrayClickToOpen.s().into()),
    }
}

/// Whether the news of new sessions waits for the next scan: when a call for the person takes this scan's balloon.
fn held_back(news: bool, call: bool) -> bool {
    news && call
}

/// News of a new session keeps out of the way in quiet time (Do Not Disturb, the first hour after setup). A call
/// does not: the agent stands still until the person comes, and a balloon the shell drops in quiet time leaves
/// no trace in the notification centre (first live test, 2026-11-26).
fn notice_flags(call: bool) -> windows::Win32::UI::Shell::NOTIFY_ICON_INFOTIP_FLAGS {
    if call { NIIF_INFO } else { NIIF_INFO | NIIF_RESPECT_QUIET_TIME }
}

/// The notice for agents that just started asking for the person.
fn call_notice(calls: &[&Session]) -> (String, String) {
    match calls {
        [one] => (W::TrayCalls.with(&[("agent", &short_units(&one.agent, NAME_UNITS))]), call_body(W::TrayClickToOpenAfter.s(), one.asks().unwrap_or_default())),
        _ => (W::TrayCallsMany.with(&[("n", &calls.len().to_string())]), W::TrayClickToOpen.s().into()),
    }
}

/// The text of a call's notice (`after`: the words with `{what}` in them): what the agent asks, cut so that the
/// whole fits the balloon's 255 UTF-16 units (NOTIFYICONDATAW szInfo) with the words after it whole.
fn call_body(after: &str, reason: &str) -> String {
    let room = 255 - crate::text::fill(after, &[("what", "")]).encode_utf16().count();
    crate::text::fill(after, &[("what", &short_units(reason, room))])
}

/// `text` cut to `n` characters, with an ellipsis when something was cut.
fn short(text: &str, n: usize) -> String {
    if text.chars().count() <= n { text.to_string() } else { format!("{}…", text.chars().take(n).collect::<String>()) }
}

/// How much of an agent's name a notice's title keeps (UTF-16 units, as the title's field counts them): with the
/// longest words around it, the title fits its 63.
pub(crate) const NAME_UNITS: usize = 20;

/// `text` in at most `n` UTF-16 units, whole characters only: cut, with an ellipsis, when it is longer.
fn short_units(text: &str, n: usize) -> String {
    if text.encode_utf16().count() <= n {
        return text.to_string();
    }
    let mut used = 0;
    let kept: String = text.chars().take_while(|c| { used += c.len_utf16(); used < n }).collect();
    format!("{kept}…")
}

/// The items of the tray's menu (`tray_menu`): the sessions first, each a line that opens it in the viewer, then
/// the commands. `skill`: whether the agent skill is in the Claude Code skills folder (None: no such folder known).
fn menu_items(sessions: &[Session], skill: Option<Installed>) -> Vec<Item> {
    let checked = |id, text: &str, on: bool| Item::cmd(id, None, text).checked(on);
    let off = |text: &str| Item::cmd(0, None, text).off();
    let mut items = vec![Item::Heading(W::TraySessions.s().into())];
    if sessions.is_empty() {
        items.push(off(W::TrayNoSessions.s()));
    }
    for (i, s) in sessions.iter().enumerate() {
        let (sub, when) = session_parts(s);
        items.push(Item::Session { id: CMD_SESSION + i, dot: dot(s), name: s.agent.clone(), sub, when });
    }
    items.push(Item::Line);
    items.push(Item::cmd(CMD_WATCH, Some(crate::tray_menu::EYE), W::TrayOpenViewer.s()));
    items.push(checked(CMD_NOTIFY, W::TrayNotify.s(), notify_on()));
    items.push(if autostart_fits() { checked(CMD_AUTOSTART, W::TrayAutostart.s(), autostart_on()) } else { off(W::TrayAutostartTooLong.s()) });
    // Installed only when chosen here, into Claude Code's folder only (~/.claude/skills, wherever a link the person
    // made on that path leads), and only where none is there (the user's
    // decision, 2026-11-30): another version's line says how to put this one's there. Nothing to do when it is there
    // as this version has it.
    let (value, can) = match skill {
        Some(Installed::No) => (W::TraySkillNo, true),
        Some(Installed::Same) => (W::TraySkillSame, false),
        Some(Installed::Differs) => (W::TraySkillDiffers, true),
        None => (W::TraySkillNo, false),
    };
    items.push(Item::Cmd { id: CMD_SKILL, icon: Some(crate::tray_menu::DOWNLOAD), text: W::TraySkill.s().into(), check: false, value: value.s().into(), more: Vec::new(), on: can });
    // The language of the tray and of viewers opened from now on: the same as Windows, or one chosen. The value
    // shown is the language in use.
    let chosen = crate::text::chosen();
    let more = [(CMD_LANG_WINDOWS, W::TrayLanguageWindows, chosen.is_none()), (CMD_LANG_EN, W::TrayEnglish, chosen == Some(Lang::En)), (CMD_LANG_KO, W::TrayKorean, chosen == Some(Lang::Ko))]
        .into_iter()
        .map(|(id, text, on)| checked(id, text.s(), on))
        .collect();
    let value = if crate::text::lang() == Lang::Ko { W::TrayKorean } else { W::TrayEnglish }.s().into();
    items.push(Item::Cmd { id: 0, icon: None, text: W::TrayLanguage.s().into(), check: false, value, more, on: true });
    items.push(Item::Line);
    items.push(Item::cmd(CMD_QUIT, None, W::TrayQuit.s()));
    items
}

fn menu(hwnd: HWND, pt: POINT) {
    let sessions = STATE.with_borrow(|s| s.as_ref().map(|s| s.sessions.clone()).unwrap_or_default());
    unsafe {
        let skill = crate::skill::default_dir().ok().map(|d| crate::skill::installed(&d));
        let cmd = crate::tray_menu::show(hwnd, pt, &menu_items(&sessions, skill)).unwrap_or(0);
        match cmd {
            // A session's line opens the viewer, as "Open the viewer" does (it follows the sessions by itself).
            CMD_WATCH | CMD_SESSION.. => open_watch(),
            CMD_NOTIFY => set_notify(!notify_on()),
            CMD_AUTOSTART => set_autostart(!autostart_on()),
            CMD_SKILL => install_skill(hwnd),
            // The sessions' lines and the tooltip in the new language now, not at the next scan.
            CMD_LANG_WINDOWS | CMD_LANG_EN | CMD_LANG_KO => {
                crate::text::choose([None, Some(Lang::En), Some(Lang::Ko)][cmd - CMD_LANG_WINDOWS]);
                tick(hwnd);
            }
            CMD_QUIT => {
                close_viewers(w!("DoppeldeskWatch"));
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

/// Put the agent skill in Claude Code's skills folder when none is there, and say in a notice how it went.
fn install_skill(hwnd: HWND) {
    let (title, body, error) = match crate::skill::default_dir() {
        Ok(dir) => skill_chosen(crate::skill::installed(&dir), &dir),
        Err(e) => (W::TraySkillFailed.s().to_string(), e, true),
    };
    let mut nid = base_data(hwnd);
    nid.uFlags = NIF_INFO;
    fill(&mut nid.szInfoTitle, &title);
    fill(&mut nid.szInfo, &body);
    nid.dwInfoFlags = if error { NIIF_ERROR } else { NIIF_INFO };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// What choosing the skill's line does in DIR (`state`: what is there): the skill is installed where none is there
/// (`skill::install_new`); one that is there, of another version too, is left as it is, and the notice says how to
/// put this version's there (`doppel skill install`, which writes over it). The notice: title, text, an error.
fn skill_chosen(state: Installed, dir: &Path) -> (String, String, bool) {
    let file = crate::skill::target(dir);
    if state != Installed::No && file.is_dir() {
        // A folder of that name: `doppel skill install` cannot write there either.
        return (W::TraySkillBlocked.s().to_string(), with_path(&file.display().to_string(), |p| W::TraySkillFolder.with(&[("path", p)])), false);
    }
    if state != Installed::No {
        return (W::TraySkillThere.s().to_string(), W::TraySkillHow.s().to_string(), false);
    }
    match crate::skill::install_new(dir) {
        Ok(file) => (W::TraySkillDone.s().to_string(), with_path(&file.parent().unwrap_or(dir).display().to_string(), |p| W::TraySkillWhere.with(&[("path", p)])), false),
        // The cause is at the end, after the path: kept, the path cut at its start when it does not all fit.
        Err(e) => (W::TraySkillFailed.s().to_string(), with_path(&e, |t| t.to_string()), true),
    }
}

/// A notice's text (`words` with a path put in) with `path` in it, all of its words kept in the 255 UTF-16 units of the
/// notice's text field (`fill` cuts at the end): a path too long is cut at its start, with an ellipsis, so its end
/// (the file's name) stays.
fn with_path(path: &str, words: impl Fn(&str) -> String) -> String {
    let whole = words(path);
    let over = whole.encode_utf16().count().saturating_sub(255);
    if over == 0 {
        return whole;
    }
    // Whole characters left out from the start, enough for the rest and the ellipsis.
    let (mut units, mut bytes) = (0, 0);
    for c in path.chars() {
        if units > over {
            break;
        }
        units += c.len_utf16();
        bytes += c.len_utf8();
    }
    words(&format!("…{}", &path[bytes..]))
}

/// Start the tray as a process of its own, with no console (one that finds a tray running quits at once).
pub(crate) fn start() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("tray").creation_flags(CREATE_NO_WINDOW).spawn();
    }
}

thread_local! {
    /// The viewer this tray started last, and when (`open_watch`); `close_viewers` ends it while it has no window yet.
    static STARTED: std::cell::RefCell<Option<(Instant, std::process::Child)>> = const { std::cell::RefCell::new(None) };
}

/// Quit closes what doppeldesk shows on this desktop: every viewer window (`class`), the tray's and any started apart
/// (`doppel watch` in a terminal), each as by its own button (a control is handed back). Posted, not waited for: a
/// viewer that does not answer does not keep the tray from ending. Agents' sessions are not touched; a viewer of
/// another person's session or desktop is not found here.
fn close_viewers(class: PCWSTR) {
    // All of them listed first (EnumWindows), then each told: one that closed while the list was made does not end
    // the list there.
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        let (class, found) = unsafe { &mut *(lp.0 as *mut (String, Vec<HWND>)) };
        let mut name = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut name) } as usize;
        if String::from_utf16_lossy(&name[..n]) == *class {
            found.push(h);
        }
        true.into()
    }
    let mut look = (unsafe { class.to_string() }.unwrap_or_default(), Vec::new());
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut look as *mut (String, Vec<HWND>) as isize)) };
    for &h in &look.1 {
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    // The viewer this tray started and that has no window yet would show one after the tray ended: ended now (with no
    // window, nothing was in control to hand back).
    STARTED.with_borrow_mut(|s| {
        if let Some((_, child)) = s.as_mut() {
            let has_window = look.1.iter().any(|&h| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                pid == child.id()
            });
            if !has_window && matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
        }
    });
}

/// Bring the window viewer forward, or start one; not a second while the one just started has no window yet.
pub(crate) fn open_watch() {
    unsafe {
        if let Ok(h) = FindWindowW(w!("DoppeldeskWatch"), PCWSTR::null()) {
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE); // a hung viewer must not hang the tray
            }
            let _ = SetForegroundWindow(h);
            return;
        }
    }
    let starting = STARTED.with_borrow_mut(|s| {
        s.as_mut().is_some_and(|(t, child)| t.elapsed() < Duration::from_secs(5) && matches!(child.try_wait(), Ok(None)))
    });
    if starting {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000; // the viewer makes its own window; no console beside it
        if let Ok(child) = std::process::Command::new(exe).arg("watch").creation_flags(CREATE_NO_WINDOW).spawn() {
            STARTED.set(Some((Instant::now(), child)));
        }
    }
}

/// Whether the session of folder `dir` (`name`: as `view::session_dirs` names it) runs: its helper reported ready
/// and still beats, and its MCP server still runs (a hidden desktop's folder is named by it, a Sandbox's mailbox has
/// `server.pid`). The tray lists these; the viewer takes only these on screen (`sessions::comes_on`) and tells them
/// apart as agents (`State::running`).
pub(crate) fn running(name: &str, dir: &Path) -> bool {
    let hidden = name.strip_prefix("hidden desktop ").and_then(|p| p.parse::<u32>().ok());
    // A Sandbox's server.pid sits beside its mailbox, where the Sandbox cannot write.
    let server = hidden.or_else(|| read_small(&dir.parent()?.join(doppel_proto::SERVER_PID_NAME)).trim().parse().ok());
    let beat = crate::view::beat_modified(dir).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    dir.join(doppel_proto::READY_NAME).exists() && server.is_some_and(|pid| crate::hidden::process_alive(pid) && is_doppel(pid)) && beat.is_some_and(|age| age < GUEST_GONE)
}

/// The running sessions (`running`).
fn scan(local: &Path) -> Vec<Session> {
    let mut out = Vec::new();
    for (name, dir) in crate::view::session_dirs(local) {
        let Some(ready) = modified(&dir.join(doppel_proto::READY_NAME)) else { continue };
        if !running(&name, &dir) {
            continue;
        }
        let client = read_small(&dir.join(doppel_proto::AGENT_NAME));
        let named = !client.trim().is_empty();
        // The name and colour are given below, once every session's agent is known.
        let (agent, colour) = (client, (0, 0, 0));
        // When the agent last acted, from what the inbox holds (`acted_ms`), not from when the file was written:
        // the host writes it again when a request was answered, to leave nothing of the request there.
        let inbox = dir.join(doppel_proto::INBOX_NAME);
        let written = modified(&inbox).and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
        let idle = doppel_proto::read_capped(&inbox, doppel_proto::SMALL_MAX)
            .ok()
            .and_then(|raw| acted_ms(&raw, written))
            .map(|t| doppel_proto::now_ms().saturating_sub(t));
        let backend = if name == "sandbox" { W::Sandbox.s() } else { W::HiddenDesktop.s() };
        let hold = crate::view::read_alive(&dir).and_then(|a| a.hold);
        out.push(Session { dir, backend, agent, colour, idle, named, ready, hold });
    }
    // Each agent's name and colour among those running: two agents are told apart.
    let clients: Vec<String> = out.iter().map(|s| s.agent.clone()).collect();
    for s in &mut out {
        (s.agent, s.colour) = style_among(&s.agent, &clients);
    }
    out
}

/// Whether process `pid` runs a doppel*.exe (the MCP server; a replaced install runs as doppel.old.exe).
fn is_doppel(pid: u32) -> bool {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        let path = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
        let file = path.rsplit('\\').next().unwrap_or(&path);
        ok && file.starts_with("doppel") && file.ends_with(".exe")
    }
}

/// When the request in the inbox file was sent (unix ms), from what the file holds. A request in flight (it names
/// an action) was sent when the file was written (`written_ms`); an answered one is left with the time it had been
/// sent at (`doppel_proto::answered_inbox`). None: no request yet (the file made at the start has number 0), or
/// not a file of ours.
fn acted_ms(raw: &[u8], written_ms: Option<u64>) -> Option<u64> {
    let text = String::from_utf8_lossy(raw);
    let v: serde_json::Value = serde_json::from_str(text.trim_matches(|c: char| c == '\0' || c.is_whitespace())).ok()?;
    v.get("seq").and_then(|s| s.as_u64()).filter(|s| *s > 0)?;
    if v.get("action").is_some() { written_ms } else { v.get("sent_ms").and_then(|t| t.as_u64()) }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The start of a small text file (a name, a pid): a Sandbox guest can write the mailbox, so never all of it.
pub(crate) fn read_small(path: &Path) -> String {
    use std::io::Read;
    let mut raw = Vec::new();
    let _ = std::fs::File::open(path).and_then(|f| f.take(256).read_to_end(&mut raw));
    String::from_utf8_lossy(&raw).into_owned()
}

/// The icon's colour and whether it is strong: the colour of the agent that acted last, strong while one works.
fn look(sessions: &[Session]) -> ((u8, u8, u8), bool) {
    // An agent waiting for the person comes first: its colour, strong for as long as it waits.
    if let Some(s) = sessions.iter().find(|s| s.asks().is_some()) {
        return (s.colour, true);
    }
    match sessions.iter().min_by_key(|s| s.idle.unwrap_or(u64::MAX)) {
        None => (GREY, false),
        Some(s) => (s.colour, s.idle.is_some_and(|i| i < BUSY.as_millis() as u64)),
    }
}

/// "방금", "40초 전", "3분 전", "2시간 전".
fn ago(secs: u64) -> String {
    match secs {
        0..5 => W::AgoNow.s().into(),
        5..60 => W::AgoSecs.with(&[("n", &secs.to_string())]),
        60..3600 => W::AgoMins.with(&[("n", &(secs / 60).to_string())]),
        _ => W::AgoHours.with(&[("n", &(secs / 3600).to_string())]),
    }
}

/// A session's line in the menu under its agent's name: what it is doing, and when it last acted (empty before
/// its first action).
fn session_parts(s: &Session) -> (String, String) {
    let when = s.idle.map(|i| ago(i / 1000)).unwrap_or_default();
    let sub = match (&s.hold, s.idle) {
        (Some(h), _) if h.person => W::SessionByPerson.s().into(),
        (Some(h), _) => W::SessionWaits.with(&[("reason", &short(h.reason.as_deref().unwrap_or_default(), 40))]),
        (None, Some(i)) if i < BUSY.as_millis() as u64 => W::SessionBusy.with(&[("backend", s.backend)]),
        (None, Some(_)) => W::SessionQuiet.with(&[("backend", s.backend)]),
        (None, None) => W::SessionNoActions.with(&[("backend", s.backend)]),
    };
    (sub, when)
}

/// A session's dot in the menu: its agent's colour while it works or waits for the person, else grey (as the
/// mock-up has it: a bright dot by a quiet session read as the busy one).
fn dot(s: &Session) -> (u8, u8, u8) {
    if s.asks().is_some() || s.idle.is_some_and(|i| i < BUSY.as_millis() as u64) { s.colour } else { GREY }
}

fn tip(sessions: &[Session]) -> String {
    let busy = sessions.iter().filter(|s| s.idle.is_some_and(|i| i < BUSY.as_millis() as u64)).count();
    let calls = sessions.iter().filter(|s| s.asks().is_some()).count();
    if calls > 0 {
        return W::TipCalls.with(&[("n", &sessions.len().to_string()), ("calls", &calls.to_string())]);
    }
    match (sessions.len(), busy) {
        (0, _) => W::TipNone.s().into(),
        (n, 0) => W::TipQuiet.with(&[("n", &n.to_string())]),
        (n, b) => W::TipBusy.with(&[("n", &n.to_string()), ("b", &b.to_string())]),
    }
}

/// Copy `text` into a fixed UTF-16 field, cut to fit with its terminating zero.
fn fill<const N: usize>(field: &mut [u16; N], text: &str) {
    let mut n = 0;
    for (i, u) in text.encode_utf16().take(N - 1).enumerate() {
        field[i] = u;
        n = i + 1;
    }
    // Do not leave half of a surrogate pair at the end.
    if n > 0 && (0xD800..0xDC00).contains(&field[n - 1]) {
        n -= 1;
    }
    field[n..].fill(0);
}

/// doppeldesk's pictures of Pel, kept in the program at the sizes of `KEPT`, one after the other: square,
/// premultiplied BGRA rows, top first. The tray's mark (her eye and pin) and the window's icon (her face).
const MARK: &[u8] = include_bytes!("../assets/pel-mark.bgra");
const FACE: &[u8] = include_bytes!("../assets/pel-face.bgra");
const KEPT: [usize; 7] = [16, 20, 24, 32, 40, 48, 64];

/// One of those pictures at `size`: the smallest kept one that is not smaller (the largest, for a size beyond
/// them), each pixel the one of it that lies there.
fn kept(set: &[u8], size: usize) -> Vec<u32> {
    let n = KEPT.iter().position(|&s| s >= size).unwrap_or(KEPT.len() - 1);
    let (from, side) = (KEPT[..n].iter().map(|s| s * s * 4).sum::<usize>(), KEPT[n]);
    let at = |x: usize, y: usize| {
        let i = from + ((y * side / size) * side + x * side / size) * 4;
        set.get(i..i + 4).map_or(0, |p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
    };
    (0..size * size).map(|i| at(i % size, i / size)).collect()
}

/// The tray's icon: Pel's mark, and at its lower right a dot that says how the sessions are, in a dark ring:
/// in an agent's colour while it works, in `QUIET` when it is quiet, an empty grey ring with no session
/// (`GREY`), so the state shows in the shape as well as the colour. The dot's edges are smoothed from 4 x 4
/// samples per pixel. Premultiplied BGRA rows, top first.
fn icon_pixels(size: usize, (r, g, b): (u8, u8, u8), strong: bool) -> Vec<u32> {
    const SUB: usize = 4;
    const DARK: (f32, f32, f32) = (20.0, 20.0, 24.0);
    let f = size as f32 / 16.0;
    let hollow = (r, g, b) == GREY;
    let ink = if strong || hollow { (r as f32, g as f32, b as f32) } else { QUIET };
    let mut px = kept(MARK, size);
    for y in 0..size {
        for x in 0..size {
            // Of the samples of this pixel: how many are in the dot's colour, how many in the ring's.
            let (mut dot, mut ring) = (0.0f32, 0.0f32);
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let cx = (x as f32 + (sx as f32 + 0.5) / SUB as f32) / f - 12.2;
                    let cy = (y as f32 + (sy as f32 + 0.5) / SUB as f32) / f - 12.2;
                    let d = (cx * cx + cy * cy).sqrt();
                    // (The empty ring is dark inside, as round it.)
                    if d <= 2.4 && !(hollow && d <= 1.3) {
                        dot += 1.0;
                    } else if d <= 3.4 {
                        ring += 1.0;
                    }
                }
            }
            let (dot, ring) = (dot / (SUB * SUB) as f32, ring / (SUB * SUB) as f32);
            if dot + ring > 0.0 {
                let under = px[y * size + x];
                let left = 1.0 - dot - ring;
                let part = |shift: u32, of: f32, dark: f32| (((under >> shift) & 0xff) as f32 * left + of * dot + dark * ring).round().min(255.0) as u32;
                px[y * size + x] = part(24, 255.0, 255.0) << 24 | part(16, ink.0, DARK.0) << 16 | part(8, ink.1, DARK.1) << 8 | part(0, ink.2, DARK.2);
            }
        }
    }
    px
}

fn make_icon(colour: (u8, u8, u8), strong: bool) -> Option<HICON> {
    // The small icon's size at the DPI of the screen the taskbar's notification area is on (this process is
    // per-monitor aware: GetSystemMetrics would give the size at the system's DPI).
    let size = unsafe {
        let dpi = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).map_or_else(|_| windows::Win32::UI::HiDpi::GetDpiForSystem(), |t| windows::Win32::UI::HiDpi::GetDpiForWindow(t));
        windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, dpi.max(96))
    }
    .clamp(16, 64) as usize;
    icon_of(&icon_pixels(size, colour, strong), size)
}

/// Pel's face as an icon `size` pixels a side: the icon of doppeldesk's windows.
pub fn face_icon(size: i32) -> Option<HICON> {
    let size = size.clamp(16, 64) as usize;
    icon_of(&kept(FACE, size), size)
}

fn icon_of(px: &[u32], size: usize) -> Option<HICON> {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let colour_bmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let mask = vec![0u8; size.div_ceil(16) * 2 * size];
        let mask_bmp = CreateBitmap(size as i32, size as i32, 1, 1, Some(mask.as_ptr() as *const _));
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask_bmp, hbmColor: colour_bmp, ..Default::default() };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(colour_bmp.into());
        let _ = DeleteObject(mask_bmp.into());
        icon
    }
}

// --- settings in the registry (HKCU) ---

/// The command Windows runs at sign-in: this exe, quoted, with `tray`.
fn run_command(exe: &Path) -> String {
    format!("\"{}\" tray", exe.display())
}

pub(crate) fn read_value(key: PCWSTR, value: PCWSTR) -> Option<Vec<u8>> {
    unsafe {
        let mut h = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key, None, KEY_READ, &mut h).is_err() {
            return None;
        }
        let mut buf = vec![0u8; 2048];
        let mut len = buf.len() as u32;
        let ok = RegQueryValueExW(h, value, None, None, Some(buf.as_mut_ptr()), Some(&mut len)).is_ok();
        let _ = RegCloseKey(h);
        ok.then(|| {
            buf.truncate(len as usize);
            buf
        })
    }
}

pub(crate) fn write_value(key: PCWSTR, value: PCWSTR, kind: windows::Win32::System::Registry::REG_VALUE_TYPE, data: Option<&[u8]>) {
    unsafe {
        let mut h = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, key, None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut h, None).is_err() {
            return;
        }
        let _ = match data {
            Some(d) => RegSetValueExW(h, value, None, kind, Some(d)),
            None => RegDeleteValueW(h, value),
        };
        let _ = RegCloseKey(h);
    }
}

fn notify_on() -> bool {
    read_value(OWN_KEY, NOTIFY_VALUE).is_none_or(|d| d.first().copied().unwrap_or(1) != 0)
}

fn set_notify(on: bool) {
    write_value(OWN_KEY, NOTIFY_VALUE, REG_DWORD, Some(&(on as u32).to_le_bytes()));
}

/// Windows runs a Run entry only up to 260 characters.
const RUN_MAX: usize = 260;

fn autostart_fits() -> bool {
    std::env::current_exe().is_ok_and(|exe| run_command(&exe).encode_utf16().count() <= RUN_MAX)
}

/// On when the Run entry starts this very exe.
fn autostart_on() -> bool {
    let Some(raw) = read_value(RUN_KEY, RUN_VALUE) else { return false };
    let wide: Vec<u16> = (0..raw.len() / 2).map(|i| u16::from_le_bytes([raw[2 * i], raw[2 * i + 1]])).take_while(|&u| u != 0).collect();
    std::env::current_exe().is_ok_and(|exe| String::from_utf16_lossy(&wide).eq_ignore_ascii_case(&run_command(&exe)))
}

fn set_autostart(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    if on && !autostart_fits() {
        return;
    }
    let bytes: Vec<u8> = run_command(&exe).encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    write_value(RUN_KEY, RUN_VALUE, REG_SZ, on.then_some(bytes.as_slice()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `idle` in seconds.
    fn session(agent: &str, idle: Option<u64>) -> Session {
        let (agent, colour) = agent_style(agent);
        Session { dir: PathBuf::from(&agent), backend: "숨은 데스크탑", agent, colour, idle: idle.map(|s| s * 1000), named: true, ready: SystemTime::UNIX_EPOCH, hold: None }
    }

    #[test]
    fn quit_closes_every_window_of_the_viewers_class_and_no_other() {
        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PM_REMOVE, PeekMessageW};
        unsafe extern "system" fn plain(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // Classes of this test's own: the real viewer's class (DoppeldeskWatch) is never asked for here, so a viewer
        // open on this PC is not closed by the test.
        let class = |name: &str| format!("{name}{}\0", std::process::id()).encode_utf16().collect::<Vec<u16>>();
        let (viewers, other) = (class("DoppeldeskWatchTest"), class("DoppeldeskOtherTest"));
        unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            for c in [&viewers, &other] {
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain), hInstance: instance.into(), lpszClassName: PCWSTR(c.as_ptr()), ..Default::default() });
            }
            let make = |c: &Vec<u16>| CreateWindowExW(Default::default(), PCWSTR(c.as_ptr()), PCWSTR::null(), Default::default(), 0, 0, 0, 0, None, None, Some(instance.into()), None).unwrap();
            let (a, b, c) = (make(&viewers), make(&viewers), make(&other));
            close_viewers(PCWSTR(viewers.as_ptr()));
            // Posted: each closes when its message comes (here, this thread's own queue).
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            assert!(!IsWindow(Some(a)).as_bool() && !IsWindow(Some(b)).as_bool(), "every window of that class closed");
            assert!(IsWindow(Some(c)).as_bool(), "a window of another class left");
            let _ = DestroyWindow(c);
        }
        // A viewer the tray started that has no window yet is ended (it would show one after the tray).
        let child = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        STARTED.set(Some((Instant::now(), child)));
        close_viewers(PCWSTR(viewers.as_ptr()));
        let ended = STARTED.with_borrow_mut(|s| s.as_mut().map(|(_, c)| c.wait().map(|e| !e.success())));
        assert!(matches!(ended, Some(Ok(true))), "{ended:?}");
        STARTED.set(None);
    }

    #[test]
    fn a_session_that_asks_for_the_person_shows_and_is_announced() {
        let mut a = session("codex-mcp-client", Some(600));
        a.hold = Some(doppel_proto::Hold { person: false, reason: Some("메일 계정에 로그인해 줘".into()), since_ms: 0 });
        assert_eq!(session_parts(&a), ("사람을 기다림: 메일 계정에 로그인해 줘".to_string(), "10분 전".to_string()));
        assert_eq!(dot(&a), a.colour, "a session that waits for the person has its agent's colour");
        assert_eq!(call_notice(&[&a]), ("Codex가 부름".to_string(), "메일 계정에 로그인해 줘 · 눌러서 보기 창 열기".to_string()));
        let busy = session("claude-code", Some(1));
        assert_eq!(look(&[busy.clone(), a.clone()]), (a.colour, true), "the one that waits for the person wins the icon");
        assert_eq!(tip(&[busy.clone(), a.clone()]), "doppeldesk · 세션 2개, 사람을 기다리는 세션 1개");
        assert_eq!(call_notice(&[&a, &a]).0, "에이전트 2개가 부름");
        assert_eq!(notice_flags(true), NIIF_INFO, "a call is shown in quiet time too");
        // When the agent last acted: a request in flight counts from when the file was written, an answered one
        // from when it had been sent (the file was written again at the answer), the first file of a session not.
        let request = doppel_proto::encode_inbox(&doppel_proto::Request { seq: 3, expires_ms: 0, action: doppel_proto::Action::ListWindows }).unwrap();
        assert_eq!(acted_ms(&request, Some(5_000)), Some(5_000));
        assert_eq!(acted_ms(&doppel_proto::answered_inbox(3, 4_000), Some(25_000)), Some(4_000));
        assert_eq!(acted_ms(&doppel_proto::answered_inbox(0, 4_000), Some(25_000)), None);
        assert_eq!(acted_ms(&[b' '; 4096], Some(25_000)), None);
        assert_eq!(acted_ms(b"not json", Some(25_000)), None);
        assert_eq!(notice_flags(false), NIIF_INFO | NIIF_RESPECT_QUIET_TIME);
        // A call in the same scan as news of a new session: the news waits, it is not dropped.
        assert!(held_back(true, true));
        assert!(!held_back(true, false) && !held_back(false, true) && !held_back(false, false));
        // A person in control: no call any more, and the line says who drives.
        a.hold = Some(doppel_proto::Hold { person: true, reason: None, since_ms: 0 });
        assert_eq!(session_parts(&a).0, "사람이 조작 중 (에이전트는 멈춤)");
        assert!(a.asks().is_none());
        assert_eq!(dot(&a), GREY, "in the person's hands, quiet: no agent at work, none waiting");
        assert_eq!(short("abcdef", 3), "abc…");
    }

    #[test]
    fn lines_and_tip() {
        assert_eq!(ago(3), "방금");
        assert_eq!(ago(42), "42초 전");
        assert_eq!(ago(185), "3분 전");
        assert_eq!(ago(7300), "2시간 전");
        let busy = session("claude-code", Some(2));
        assert_eq!(session_parts(&busy), ("작업 중 · 숨은 데스크탑".to_string(), "방금".to_string()));
        assert_eq!(dot(&busy), busy.colour);
        let quiet = session("codex-mcp-client", Some(600));
        assert_eq!(session_parts(&quiet), ("조용함 · 숨은 데스크탑".to_string(), "10분 전".to_string()));
        assert_eq!(dot(&quiet), GREY);
        let new = session("", None);
        assert_eq!(session_parts(&new), ("아직 동작 없음 · 숨은 데스크탑".to_string(), String::new()));
        assert_eq!(dot(&new), GREY);
        // The menu: the sessions under their heading, each a line that opens it; then the commands.
        let items = menu_items(&[busy.clone(), quiet], Some(Installed::No));
        assert_eq!(items[0], Item::Heading("세션".into()));
        assert!(matches!(&items[1], Item::Session { id, name, .. } if *id == CMD_SESSION && name == "Claude Code"));
        assert!(matches!(&items[2], Item::Session { id, .. } if *id == CMD_SESSION + 1));
        assert!(matches!(&items[4], Item::Cmd { id, .. } if *id == CMD_WATCH));
        assert!(matches!(items.last(), Some(Item::Cmd { id, .. }) if *id == CMD_QUIT));
        // The skill: chosen only when there is something to install, and its state on the right.
        let skill = |state| menu_items(&[], state).into_iter().find_map(|i| match i { Item::Cmd { id: CMD_SKILL, value, on, .. } => Some((value, on)), _ => None }).unwrap();
        assert_eq!(skill(Some(Installed::No)), ("안 깔림".to_string(), true));
        assert_eq!(skill(Some(Installed::Same)), ("깔림".to_string(), false));
        assert_eq!(skill(Some(Installed::Differs)), ("이 버전 것과 다름".to_string(), true));
        assert_eq!(skill(None), ("안 깔림".to_string(), false));
        // Chosen: installed where none is there; another version's is left as it is, and the notice says how.
        let dir = std::env::temp_dir().join(format!("doppel-tray-skill-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (title, _, error) = skill_chosen(crate::skill::installed(&dir), &dir);
        assert!(title == W::TraySkillDone.s() && !error);
        assert_eq!(crate::skill::installed(&dir), Installed::Same);
        let file = dir.join("doppeldesk").join("SKILL.md");
        std::fs::write(&file, "older").unwrap();
        let (title, body, error) = skill_chosen(crate::skill::installed(&dir), &dir);
        assert!(title == W::TraySkillThere.s() && body.contains("doppel skill install") && !error);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "older");
        // A folder of that name: the notice does not send the person to `doppel skill install`, which cannot write
        // there either; the folder is left as it is.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let (title, body, error) = skill_chosen(crate::skill::installed(&dir), &dir);
        // (The path's end: a long temp folder's path is cut at its start.)
        assert!(title == W::TraySkillBlocked.s() && body.contains("doppeldesk\\SKILL.md") && !body.contains("doppel skill install 을") && !error, "{body}");
        assert!(file.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
        // A long path is cut at its start: the notice keeps all of its words and the file's name, in 255 units.
        for long in [format!("C:\\{}\\doppeldesk\\SKILL.md", "a".repeat(300)), format!("C:\\{}\\doppeldesk\\SKILL.md", "😀".repeat(150))] {
            let text = with_path(&long, |p| W::TraySkillFolder.with(&[("path", p)]));
            let end = W::TraySkillFolder.with(&[("path", "")]);
            assert!(text.encode_utf16().count() <= 255, "{}", text.encode_utf16().count());
            assert!(text.contains("…") && text.contains("\\doppeldesk\\SKILL.md") && text.ends_with(end.trim_start()), "{text}");
        }
        assert_eq!(with_path("C:\\x", |p| W::TraySkillFolder.with(&[("path", p)])), W::TraySkillFolder.with(&[("path", "C:\\x")]), "a short one as it is");
        // A failure's cause stays at the end of a long path.
        let failed = with_path(&format!("C:\\{}\\SKILL.md: Access is denied. (os error 5)", "a".repeat(300)), |t| t.to_string());
        assert!(failed.encode_utf16().count() <= 255 && failed.starts_with('…') && failed.ends_with("Access is denied. (os error 5)"), "{failed}");
        let empty = menu_items(&[], None);
        assert!(matches!(&empty[1], Item::Cmd { on: false, text, .. } if text == "돌고 있는 세션 없음"));
        assert_eq!(tip(&[]), "doppeldesk · 돌고 있는 세션 없음");
        assert_eq!(tip(&[session("codex-mcp-client", Some(2)), session("claude-code", Some(900))]), "doppeldesk · 세션 2개, 작업 중 1개");
        assert_eq!(tip(&[session("codex-mcp-client", None)]), "doppeldesk · 세션 1개, 모두 조용함");
    }

    #[test]
    fn icon_follows_the_latest_agent() {
        assert_eq!(look(&[]), (GREY, false));
        let (codex, claude) = (session("codex-mcp-client", Some(300)), session("claude-code", Some(3)));
        assert_eq!(look(&[codex.clone(), claude.clone()]), (claude.colour, true));
        assert_eq!(look(std::slice::from_ref(&codex)), (codex.colour, false));
        // Within one second: the one that acted later wins, not the first listed.
        let (mut a, mut b) = (session("codex-mcp-client", None), session("claude-code", None));
        (a.idle, b.idle) = (Some(1800), Some(1200));
        assert_eq!(look(&[a, b.clone()]), (b.colour, true));
    }

    #[test]
    fn notices() {
        let (a, b) = (session("codex-mcp-client", None), session("claude-code", None));
        assert_eq!(announce(&[&a]).0, "Codex가 자기 데스크탑을 열었음");
        assert_eq!(announce(&[&a, &b]).0, "에이전트 2개가 자기 데스크탑을 열었음");
    }

    #[test]
    fn icon_pixels_have_clear_corners_and_a_solid_front() {
        let mark = kept(MARK, 16);
        let px = icon_pixels(16, (217, 119, 87), true);
        assert_eq!(px[2 * 16 + 2], mark[2 * 16 + 2]); // away from the dot: the mark as it is
        assert_eq!(px[12 * 16 + 12], 0xff00_0000 | 217 << 16 | 119 << 8 | 87); // the dot, in the agent's colour
        let dark = 0xff00_0000 | 20 << 16 | 20 << 8 | 24;
        assert_eq!(icon_pixels(32, (217, 119, 87), true)[24 * 32 + 30], dark); // its dark ring
        let faint = icon_pixels(16, (217, 119, 87), false);
        assert_eq!(faint[12 * 16 + 12], 0xff00_0000 | 120 << 16 | 240 << 8 | 225); // quiet: a light teal, whichever agent's
        let hollow = icon_pixels(32, GREY, false);
        assert_eq!(hollow[24 * 32 + 24], dark); // no session: the dot is a ring, dark inside
        assert_eq!(hollow[24 * 32 + 28], 0xff00_0000 | 140 << 16 | 140 << 8 | 140);
        // The pictures are kept at seven sizes; another size is made of the next larger one, or the largest.
        assert_eq!((MARK.len(), FACE.len()), (41024, 41024));
        assert_eq!(kept(FACE, 20).len(), 400);
        assert_eq!(kept(FACE, 22)[0], kept(FACE, 24)[0]);
        let (large, largest) = (kept(FACE, 96), kept(FACE, 64));
        assert_eq!(large.len(), 96 * 96);
        assert_eq!((large[48 * 96 + 48], large[48 * 96 + 48] >> 24), (largest[32 * 64 + 32], 0xff)); // of the largest
        assert_eq!(icon_pixels(32, (1, 2, 3), true).len(), 32 * 32);
    }

    #[test]
    fn fixed_fields_are_cut_and_terminated() {
        let mut f = [7u16; 8];
        fill(&mut f, "가나다");
        assert_eq!(&f[..4], &[0xAC00, 0xB098, 0xB2E4, 0]);
        let mut short = [7u16; 4];
        fill(&mut short, "abcdef");
        assert_eq!(short, [b'a' as u16, b'b' as u16, b'c' as u16, 0]);
        let mut pair = [7u16; 3];
        fill(&mut pair, "a😀"); // the emoji's two halves do not fit: no half is left
        assert_eq!(pair, [b'a' as u16, 0, 0]);
    }

    #[test]
    fn a_calls_notice_fits_the_balloon_with_its_last_words_whole() {
        for l in [Lang::En, Lang::Ko] {
            let after = W::TrayClickToOpenAfter.in_lang(l);
            let (tail, room) = (after.split("{what}").nth(1).unwrap(), 255 - crate::text::fill(after, &[("what", "")]).encode_utf16().count());
            let units = |s: &str| s.encode_utf16().count();
            // Longer than the balloon in either language: cut, the words after it whole.
            let long = "\u{1F600}".repeat(130);
            let body = call_body(after, &long);
            assert!(units(&body) <= 255 && body.ends_with(tail) && body != crate::text::fill(after, &[("what", &long)]), "{l:?}: {} units", units(&body));
            // As long as there is room for: whole. One unit more: cut to make room for the ellipsis.
            let just = "a".repeat(room);
            assert_eq!(call_body(after, &just), crate::text::fill(after, &[("what", &just)]), "{l:?}");
            let over = "a".repeat(room + 1);
            assert_eq!(call_body(after, &over), crate::text::fill(after, &[("what", &format!("{}…", "a".repeat(room - 1)))]), "{l:?}");
            assert_eq!(units(&call_body(after, &over)), 255);
            assert_eq!(call_body(after, "sign in for me"), crate::text::fill(after, &[("what", "sign in for me")]));
        }
    }

    #[test]
    fn an_agents_name_is_cut_by_units_and_whole_characters() {
        assert_eq!(short_units("Claude Code", NAME_UNITS), "Claude Code");
        let wide = "\u{1F600}".repeat(24);
        let cut = short_units(&wide, NAME_UNITS);
        assert_eq!(cut, format!("{}…", "\u{1F600}".repeat(9))); // 18 units and the ellipsis: within the 20
        assert_eq!(short_units(&"a".repeat(NAME_UNITS), NAME_UNITS), "a".repeat(NAME_UNITS));
        assert!(W::TrayOpened.in_lang(Lang::En).replace("{agent}", &cut).encode_utf16().count() <= 63);
    }

    #[test]
    fn run_command_quotes_the_path() {
        assert_eq!(run_command(Path::new(r"C:\Users\A B\doppel.exe")), "\"C:\\Users\\A B\\doppel.exe\" tray");
    }
}

/// Two sessions to show in the menu by hand: Claude Code working, Codex quiet for 24 minutes.
#[cfg(test)]
fn sample_sessions() -> [Session; 2] {
    let (mut busy, mut quiet) = (agent_style("claude-code"), agent_style("codex-mcp-client"));
    let session = |(agent, colour): &mut (String, (u8, u8, u8)), idle| Session { dir: PathBuf::from(&*agent), backend: W::HiddenDesktop.s(), agent: std::mem::take(agent), colour: *colour, idle, named: true, ready: SystemTime::UNIX_EPOCH, hold: None };
    [session(&mut busy, Some(1_000)), session(&mut quiet, Some(24 * 60_000))]
}

/// `cargo test menu_live -- --ignored` opens the real menu (with `sample_sessions`) near the lower right corner of
/// the screen it runs on, owned by a window of its own, and prints what was chosen: for a person, or an agent on a
/// desktop of its own, to look at and work it (DOPPEL_TEST_LANG=en for English). It changes nothing.
#[cfg(test)]
#[test]
#[ignore]
fn menu_live() {
    use windows::Win32::UI::WindowsAndMessaging::{SM_CXSCREEN, SM_CYSCREEN};
    unsafe extern "system" fn owner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            // SAFETY: `lp` is that message's own LPARAM, as Windows sent it to this window procedure.
            WM_MEASUREITEM if unsafe { crate::tray_menu::measure(lp) } => LRESULT(1),
            WM_DRAWITEM if unsafe { crate::tray_menu::draw(lp) } => LRESULT(1),
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW { lpfnWndProc: Some(owner), hInstance: instance.into(), lpszClassName: w!("DoppeldeskMenuTest"), ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(Default::default(), w!("DoppeldeskMenuTest"), w!("doppeldesk menu test"), Default::default(), 0, 0, 0, 0, None, None, Some(instance.into()), None).unwrap();
        // The primary screen's size in its own pixels (the process is per-monitor aware).
        let at = POINT { x: windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(SM_CXSCREEN) - 60, y: windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(SM_CYSCREEN) - 60 };
        println!("chosen: {:?}", crate::tray_menu::show(hwnd, at, &menu_items(&sample_sessions(), Some(Installed::Differs))));
        let _ = DestroyWindow(hwnd);
    }
}

/// `DOPPEL_MENU_PICTURES=<folder> cargo test menu_preview -- --ignored` draws the menu with two sessions, the
/// first lit, the same with its language line lit, and its language menu, at 100 % and 150 %, as BMP files for a
/// person to look at (no window, nothing on a screen; DOPPEL_TEST_LANG=en for English).
#[cfg(test)]
#[test]
#[ignore]
fn menu_preview() {
    let Some(folder) = std::env::var_os("DOPPEL_MENU_PICTURES").map(PathBuf::from) else { return };
    let items = menu_items(&sample_sessions(), Some(Installed::Differs));
    let lang = if crate::text::lang() == Lang::Ko { "ko" } else { "en" };
    let more = items.iter().find_map(|i| match i { Item::Cmd { more, .. } if !more.is_empty() => Some(more.clone()), _ => None }).unwrap();
    let language = items.iter().position(|i| matches!(i, Item::Cmd { more, .. } if !more.is_empty()));
    for (k, size) in [(1.0, "100"), (1.5, "150")] {
        for (name, what, hot) in [("menu", &items, Some(1)), ("menu-language-lit", &items, language), ("language", &more, Some(0))] {
            let (w, h, px) = crate::tray_menu::picture(what, hot, k).unwrap();
            // A BMP: its header, then the rows bottom first.
            let mut out = Vec::new();
            let data = w * h * 4;
            out.extend(b"BM");
            for v in [54 + data, 0, 54, 40, w, 0u32.wrapping_sub(h)] {
                out.extend(v.to_le_bytes());
            }
            out.extend(1u16.to_le_bytes());
            out.extend(32u16.to_le_bytes());
            for v in [0u32, data, 2835, 2835, 0, 0] {
                out.extend(v.to_le_bytes());
            }
            out.extend(&px);
            std::fs::write(folder.join(format!("{name}-{lang}-{size}.bmp")), out).unwrap();
        }
    }
}

/// `DOPPEL_ICON_SHEET=<file> cargo test icon_sheet -- --ignored` writes the icon in every look, raw BGRA rows, for a
/// person to look at.
#[cfg(test)]
#[test]
#[ignore]
fn icon_sheet() {
    let Some(path) = std::env::var_os("DOPPEL_ICON_SHEET") else { return };
    let mut out = Vec::new();
    for size in [16usize, 20, 24, 32] {
        for (colour, strong) in [(GREY, false), ((217, 119, 87), true), ((217, 119, 87), false), ((127, 119, 221), true)] {
            out.extend(icon_pixels(size, colour, strong).iter().flat_map(|p| p.to_le_bytes()));
        }
    }
    std::fs::write(path, out).unwrap();
}
