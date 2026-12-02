//! Text on the agent desktop's clipboard. In Windows Sandbox that clipboard is the sandbox's own (doppeldesk turns
//! sharing off); on the hidden desktop it is the user's, which is why the host only allows it there on opt-in.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
use windows::core::{PCWSTR, w};

const CF_UNICODETEXT: u32 = 13;
/// What get returns at most; a screenful of text is far below it.
pub const MAX_GET_CHARS: usize = 100_000;

/// The window the clipboard is opened with to be set. Emptied while opened with no window, the clipboard has no
/// owner, and SetClipboardData may then fail (EmptyClipboard's documentation): the text that was there would be gone
/// and none put in. Message-only, made and destroyed on this thread around one set; what was set stays on the
/// clipboard after it is gone (it is no delayed rendering).
struct Owner(HWND);

impl Owner {
    fn new() -> Result<Self, String> {
        let made = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
        };
        made.map(Owner).map_err(|e| format!("could not make a window to set the clipboard with: {e}"))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Another program may hold the clipboard for a moment; try for about half a second.
fn open(owner: Option<HWND>) -> Result<(), String> {
    for _ in 0..25 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Err("the clipboard is busy (another program has it open)".into())
}

/// The clipboard's text, or None when it holds no text.
pub fn get() -> Result<Option<String>, String> {
    open(None)?;
    let text = unsafe {
        match GetClipboardData(CF_UNICODETEXT) {
            Ok(h) if !h.is_invalid() => {
                let mem = HGLOBAL(h.0);
                let p = GlobalLock(mem) as *const u16;
                if p.is_null() {
                    None
                } else {
                    // Stop at the terminator or the end of the block, whichever comes first: another program put it there.
                    let cap = GlobalSize(mem) / 2;
                    let len = (0..cap).take_while(|&i| *p.add(i) != 0).count();
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                    let _ = GlobalUnlock(mem);
                    Some(s)
                }
            }
            _ => None,
        }
    };
    let _ = unsafe { CloseClipboard() };
    Ok(text)
}

/// Replace the clipboard with `text`; with `append`, add to the text already there (for text sent in pieces).
pub fn set(text: &str, append: bool) -> Result<(), String> {
    let full = if append { get()?.unwrap_or_default() + text } else { text.to_string() };
    let wide: Vec<u16> = full.encode_utf16().chain([0]).collect();
    let owner = Owner::new()?;
    open(Some(owner.0))?;
    let result = unsafe {
        (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| e.to_string())?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).map_err(|e| e.to_string())?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(Some(mem));
                return Err("GlobalLock failed".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(mem);
            // On success the clipboard owns the memory; on failure it is still ours to free.
            if let Err(e) = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))) {
                let _ = GlobalFree(Some(mem));
                return Err(e.to_string());
            }
            Ok(())
        })()
    };
    let _ = unsafe { CloseClipboard() };
    drop(owner);
    result
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::StationsAndDesktops::{
        CreateDesktopW, CreateWindowStationW, DESKTOP_CONTROL_FLAGS, GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation,
        SetThreadDesktop, UOI_NAME,
    };
    use windows::core::HSTRING;

    const NAME: &str = "clipboard::tests::set_and_get_on_a_clipboard_of_its_own";
    const CHILD: &str = "DOPPEL_CLIPBOARD_TEST_CHILD";
    const GENERIC_ALL: u32 = 0x1000_0000;

    /// Set, add to and read the clipboard of another window station than the person's (each window station has a
    /// clipboard of its own), in a child run of this test: the person's clipboard is never touched.
    #[test]
    fn set_and_get_on_a_clipboard_of_its_own() {
        if std::env::var_os(CHILD).is_some() {
            return child();
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && said.contains("clipboard of its own: ok"), "{said}");
    }

    fn child() {
        // Unnamed: a named window station is refused to a normal user. This one is the logon session's own
        // (Service-0x...$), not the person's WinSta0, and may have been made before (it lasts while anything holds
        // it): nothing is assumed of what is on it.
        let station = unsafe {
            let station = CreateWindowStationW(None, 0, GENERIC_ALL, None).expect("a window station for the test");
            SetProcessWindowStation(station).expect("the test's window station");
            let desktop = CreateDesktopW(&HSTRING::from("doppel-clipboard-test"), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL, None)
                .expect("a desktop in it");
            SetThreadDesktop(desktop).expect("this thread on it");
            let (mut name, mut len) = ([0u16; 256], 0u32);
            GetUserObjectInformationW(
                HANDLE(GetProcessWindowStation().unwrap().0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                std::mem::size_of_val(&name) as u32,
                Some(&mut len),
            )
            .expect("its name");
            String::from_utf16_lossy(&name[..(len as usize / 2).saturating_sub(1)])
        };
        assert!(!station.is_empty() && !station.eq_ignore_ascii_case("WinSta0"), "{station}");
        super::set("한글 and ", false).unwrap();
        super::set("more", true).unwrap();
        assert_eq!(super::get(), Ok(Some("한글 and more".into())));
        super::set("new", false).unwrap();
        assert_eq!(super::get(), Ok(Some("new".into())));
        // Left empty.
        let owner = super::Owner::new().unwrap();
        super::open(Some(owner.0)).unwrap();
        let _ = unsafe { super::EmptyClipboard() };
        let _ = unsafe { super::CloseClipboard() };
        assert_eq!(super::get(), Ok(None));
        println!("clipboard of its own: ok ({station})");
    }
}
