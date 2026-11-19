//! Text on the agent desktop's clipboard. In Windows Sandbox that clipboard is the sandbox's own (doppeldesk turns
//! sharing off); on the hidden desktop it is the user's, which is why the host only allows it there on opt-in.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};

const CF_UNICODETEXT: u32 = 13;
/// What get returns at most; a screenful of text is far below it.
pub const MAX_GET_CHARS: usize = 100_000;

/// Another program may hold the clipboard for a moment; try for about half a second.
fn open() -> Result<(), String> {
    for _ in 0..25 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Err("the clipboard is busy (another program has it open)".into())
}

/// The clipboard's text, or None when it holds no text.
pub fn get() -> Result<Option<String>, String> {
    open()?;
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
    open()?;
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
    result
}
