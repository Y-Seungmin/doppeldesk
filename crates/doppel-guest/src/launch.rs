//! Start a program on the agent desktop. CreateProcess (std::process::Command) first, which finds names on PATH;
//! if that finds nothing, ShellExecuteEx, which also knows App Paths (msedge, ...), URLs and documents.
//! Not on the hidden desktop: the shell may hand the request to a process on the user's desktop (a running
//! browser, Explorer), and the window would open on the user's screen.

use std::io::ErrorKind;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, CreateProcessW, GetProcessId, PROCESS_INFORMATION, STARTUPINFOW};
use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Process id, or None when the shell handed the request to an already running process.
/// The child inherits this process's desktop, so on the hidden desktop it opens there.
/// allow_shell is the Sandbox (not the hidden desktop); there console programs also get a console of their own.
pub fn launch(command: &str, args: &[String], allow_shell: bool) -> Result<Option<u32>, String> {
    let started = if allow_shell { new_console(command, args) } else { std::process::Command::new(command).args(args).spawn().map(|c| c.id()) };
    match started {
        Ok(pid) => Ok(Some(pid)),
        Err(e) if e.kind() == ErrorKind::NotFound && allow_shell => shell_execute(command, args).map_err(|se| format!("{command}: {e}; shell: {se}")),
        Err(e) => Err(format!("{command}: {e}")),
    }
}

/// CreateProcess with CREATE_NEW_CONSOLE and without STARTF_USESTDHANDLES. std::process::Command always hands the
/// child this GUI process's standard handles, which are not a console: powershell and cmd then read end-of-input
/// and exit at once, even with -NoExit or /k. GUI programs ignore the flag. Same PATH search and .exe default.
fn new_console(command: &str, args: &[String]) -> std::io::Result<u32> {
    let line = std::iter::once(command).chain(args.iter().map(String::as_str)).map(quote).collect::<Vec<_>>().join(" ");
    let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
    let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(PCWSTR::null(), Some(PWSTR(line.as_mut_ptr())), None, None, false, CREATE_NEW_CONSOLE, None, PCWSTR::null(), &si, &mut pi)
            .map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(pi.dwProcessId)
}

fn shell_execute(command: &str, args: &[String]) -> windows::core::Result<Option<u32>> {
    let file = HSTRING::from(command);
    let params = HSTRING::from(args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info)?;
        if info.hProcess.is_invalid() {
            return Ok(None);
        }
        let pid = GetProcessId(info.hProcess);
        let _ = CloseHandle(info.hProcess);
        Ok(Some(pid))
    }
}

/// Quote one argument the way CommandLineToArgvW / the MSVC runtime split it back.
fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes + 1)); // the run already written, doubled, plus one
                out.push('"');
                slashes = 0;
                continue;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes)); // trailing backslashes before the closing quote
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::quote;

    #[test]
    fn quotes_like_the_msvc_runtime() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote(r"C:\Program Files\x"), r#""C:\Program Files\x""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote(r"dir with\ "), r#""dir with\ ""#);
        assert_eq!(quote(r"a b\"), r#""a b\\""#);
    }
}
