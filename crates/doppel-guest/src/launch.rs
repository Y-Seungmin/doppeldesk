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
    if !allow_shell {
        let (program, args) = on_hidden(command, args)?;
        let wrapped = program != command;
        let before = if wrapped { processes() } else { Vec::new() };
        let child = std::process::Command::new(&program).args(&args).spawn().map_err(|e| format!("{command}: {e}"))?;
        // In a console of its own the program asked for is conhost's child: that is the process the console
        // window is listed under, and the one to name.
        let pid = if wrapped { client_of(child.id(), &before).unwrap_or(child.id()) } else { child.id() };
        return Ok(Some(pid));
    }
    let started = if allow_shell { new_console(command, args) } else { std::process::Command::new(command).args(args).spawn().map(|c| c.id()) };
    match started {
        Ok(pid) => Ok(Some(pid)),
        Err(e) if e.kind() == ErrorKind::NotFound && allow_shell => shell_execute(command, args).map_err(|se| format!("{command}: {e}; shell: {se}")),
        Err(e) => Err(format!("{command}: {e}")),
    }
}

/// A command's file name without its folder and `.exe`, in lower case: `C:\Windows\System32\NOTEPAD.EXE` is `notepad`.
fn program(command: &str) -> String {
    let name = command.trim().trim_matches('"').rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

const NO_NOTEPAD: &str = "notepad is not started on the hidden desktop: Windows 11 Notepad reopens the user's own tabs there, so what \
is typed goes into their documents, and its process stays behind after the session. To write a text file, launch powershell.exe with \
args [\"-NoProfile\", \"-Command\", \"Set-Content -Encoding UTF8 -Path <file> -Value @('line 1','line 2')\"]; to edit one, use an editor \
with a profile folder of its own (VS Code with --user-data-dir and --extensions-dir), or the Sandbox backend";

/// What is really started on the hidden desktop for `command args` (found 2026-11-27 in real use).
/// - Notepad is refused, under any spelling or folder, also as the program a shell is asked to run: the Windows 11
///   one restores the user's saved tabs, and typing lands in their documents.
/// - cmd, powershell and pwsh are started as `conhost.exe <command> <args>`: started plainly they get this
///   process's standard handles, which are no console, and no window of their own (cmd exits at once, or the
///   console goes to the default terminal). conhost gives them a console window on this desktop.
fn on_hidden(command: &str, args: &[String]) -> Result<(String, Vec<String>), String> {
    let name = program(command);
    let shell = matches!(name.as_str(), "cmd" | "powershell" | "pwsh");
    if name == "notepad" || ((shell || name == "conhost") && args.iter().any(|a| program(a) == "notepad")) {
        return Err(NO_NOTEPAD.into());
    }
    if shell {
        return Ok(("conhost.exe".into(), std::iter::once(command.to_string()).chain(args.iter().cloned()).collect()));
    }
    Ok((command.to_string(), args.to_vec()))
}

/// Every process now: (pid, parent's pid).
fn processes() -> Vec<(u32, u32)> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut all = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            all.push((e.th32ProcessID, e.th32ParentProcessID));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    all
}

/// The child of `parent` among `now` that was not there `before`. A process keeps the number of a parent that
/// is long gone, and numbers are used again: an old process may name the new conhost's number as its parent
/// (seen 2026-11-27: the reply named an old cmd.exe).
fn new_child(parent: u32, before: &[(u32, u32)], now: &[(u32, u32)]) -> Option<u32> {
    now.iter().find(|p| p.1 == parent && !before.contains(p)).map(|p| p.0)
}

/// The program a conhost started by `launch` runs: its new child process, looked for up to a second.
fn client_of(conhost: u32, before: &[(u32, u32)]) -> Option<u32> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        let found = new_child(conhost, before, &processes());
        if found.is_some() || std::time::Instant::now() >= until {
            return found;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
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
    use super::{new_child, on_hidden, quote};

    #[test]
    fn the_shell_in_a_new_console_is_the_new_child_not_an_old_process_with_that_parent_number() {
        let before = [(10, 1), (500, 77), (20, 1)]; // 500 was started by an older process 77, long gone
        assert_eq!(new_child(77, &before, &[(10, 1), (500, 77), (20, 1), (77, 30)]), None, "not there yet");
        assert_eq!(new_child(77, &before, &[(10, 1), (500, 77), (20, 1), (77, 30), (600, 77)]), Some(600));
        assert_eq!(new_child(77, &[], &[(600, 77)]), Some(600));
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn notepad_is_refused_on_the_hidden_desktop_under_any_name() {
        for command in ["notepad", "notepad.exe", "NOTEPAD.EXE", "Notepad", r"C:\Windows\System32\notepad.exe", r"C:\WINDOWS\notepad.exe",
            "C:/Windows/System32/Notepad.exe", r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2410.21.0_x64__8wekyb3d8bbwe\Notepad\Notepad.exe",
            r#""C:\Windows\System32\notepad.exe""#, " notepad.exe "]
        {
            let e = on_hidden(command, &s(&["a.txt"])).unwrap_err();
            assert!(e.contains("user's own tabs") && e.contains("Set-Content"), "{command}: {e}");
        }
        // As the program a shell is asked to run.
        assert!(on_hidden("cmd.exe", &s(&["/c", "notepad.exe"])).is_err());
        assert!(on_hidden("cmd", &s(&["/c", "start", "", r"C:\Windows\notepad.exe", "a.txt"])).is_err());
        assert!(on_hidden("conhost.exe", &s(&["notepad"])).is_err());
        assert!(on_hidden("powershell.exe", &s(&["-Command", "Notepad"])).is_err());
        // Not everything with the word in it: another program, a file to open, a longer name.
        assert!(on_hidden("notepad++.exe", &[]).is_ok() && on_hidden("notepad2", &[]).is_ok());
        assert!(on_hidden("code.exe", &s(&["notepad"])).is_ok());
        assert!(on_hidden("cmd.exe", &s(&["/c", "type", "notepad.txt"])).is_ok());
    }

    #[test]
    fn shells_get_a_console_of_their_own_on_the_hidden_desktop() {
        let args = s(&["/k", "echo two words", r#"say "hi""#, r"C:\dir with space\", "", "한글 & <tab>\t"]);
        for command in ["cmd", "cmd.exe", "CMD.EXE", r"C:\Windows\System32\cmd.exe", "powershell", "PowerShell.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", "pwsh", r"C:\Program Files\PowerShell\7\pwsh.exe"]
        {
            let (program, wrapped) = on_hidden(command, &args).unwrap();
            assert_eq!(program, "conhost.exe", "{command}");
            // The command as it was given, then every argument as it was given: nothing joined, split or quoted here.
            assert_eq!(wrapped[0], command);
            assert_eq!(wrapped[1..], args[..], "{command}");
        }
        assert_eq!(on_hidden("powershell.exe", &[]).unwrap(), ("conhost.exe".to_string(), s(&["powershell.exe"])));
        // Already in conhost: not wrapped again. Other programs: as given.
        assert_eq!(on_hidden("conhost.exe", &s(&["cmd.exe", "/k"])).unwrap(), ("conhost.exe".to_string(), s(&["cmd.exe", "/k"])));
        assert_eq!(on_hidden(r"C:\Windows\System32\conhost.exe", &s(&["pwsh"])).unwrap().0, r"C:\Windows\System32\conhost.exe");
        for command in ["msedge.exe", "cmdkey.exe", "powershell_ise.exe", r"C:\tools\cmd\app.exe", "python.exe"] {
            assert_eq!(on_hidden(command, &args).unwrap(), (command.to_string(), args.clone()), "{command}");
        }
    }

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
