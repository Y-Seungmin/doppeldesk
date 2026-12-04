//! Start a program on the agent desktop. CreateProcess (std::process::Command) first, which finds names on PATH;
//! if that finds nothing, ShellExecuteEx, which also knows App Paths (msedge, ...), URLs and documents.
//! Not on the hidden desktop: the shell may hand the request to a process on the user's desktop (a running
//! browser, Explorer), and the window would open on the user's screen.

use std::io::ErrorKind;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, CreateProcessW, GetProcessId, PROCESS_INFORMATION, STARTUPINFOW};
use windows::Win32::Storage::FileSystem::{GetLongPathNameW, SearchPathW};
use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Process id, or None when the shell handed the request to an already running process.
/// The child inherits this process's desktop, so on the hidden desktop it opens there.
/// allow_shell is the Sandbox (not the hidden desktop); there console programs also get a console of their own.
/// On the hidden desktop the shells get theirs from conhost (`launch_hidden`), Notepad is refused, and so are
/// programs that run commands unless the user allowed them (`ALLOW_SHELL`).
pub fn launch(command: &str, args: &[String], allow_shell: bool) -> Result<Option<u32>, String> {
    if !allow_shell {
        return launch_hidden(command, args, std::env::var(ALLOW_SHELL).as_deref() == Ok("1")).map(Some);
    }
    let started = new_console(command, args);
    match started {
        Ok(pid) => Ok(Some(pid)),
        Err(e) if e.kind() == ErrorKind::NotFound && allow_shell => shell_execute(command, args).map_err(|se| format!("{command}: {e}; shell: {se}")),
        Err(e) => Err(format!("{command}: {e}")),
    }
}

/// The file name a command or path ends in, as Win32 will look for it: no folder or drive (`C:notepad.exe` is
/// notepad.exe in that drive's current folder), no quotes around it, no dots or spaces at its end (`notepad.exe.`
/// and `notepad.exe ` open notepad.exe), lower case.
fn file_name(path: &str) -> String {
    let unquoted = path.trim().trim_matches('"');
    unquoted.rsplit(['\\', '/', ':']).next().unwrap_or_default().trim_end_matches(['.', ' ']).to_ascii_lowercase()
}

/// A command's program: its file name without `.exe`. `C:\Windows\System32\NOTEPAD.EXE` is `notepad`.
fn program(command: &str) -> String {
    let name = file_name(command);
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

/// Whether an argument given to a shell is Notepad to run, and nothing else: the bare name, or a path that ends
/// in `notepad.exe`. A longer text with the word in it (`Write-Output C:\notes\notepad`) or a path to something
/// called notepad (`C:\notes\notepad`, a folder or a file to read) is not.
fn names_notepad(arg: &str) -> bool {
    let unquoted = arg.trim().trim_matches('"');
    let name = file_name(arg);
    !unquoted.contains(char::is_whitespace) && (name == "notepad.exe" || (name == "notepad" && !unquoted.contains(['\\', '/', ':'])))
}

const NO_NOTEPAD: &str = "notepad is not started on the hidden desktop: Windows 11 Notepad reopens the user's own tabs there, so what \
is typed goes into their documents, and its process stays behind after the session. To write a text file, use your own tools (this \
desktop is on the same computer, with the same files); to edit one, use an editor with a profile folder of its own (VS Code with \
--user-data-dir and --extensions-dir), or the Sandbox backend";

/// Set to `1` by the user in the MCP server's environment to let `launch` start programs that run commands
/// (`RUNS_COMMANDS`) on the hidden desktop. Its helper is started by the server, with the server's environment.
const ALLOW_SHELL: &str = "DOPPEL_ALLOW_SHELL";

/// Programs that run the commands they are given, in their arguments or typed in: Windows' shells and script
/// hosts, the console host and the terminal that start one, WSL, and bash and sh (Git's, WSL's). Judged by name, as
/// Notepad is: another program that runs what it is given (Python, Node, Explorer opening a file) is not one.
const RUNS_COMMANDS: [&str; 12] = ["cmd", "powershell", "pwsh", "powershell_ise", "conhost", "wt", "wsl", "bash", "sh", "wscript", "cscript", "mshta"];

/// Whether a command runs commands: its program is one of `RUNS_COMMANDS`, or it is a batch file, which Windows
/// runs with cmd (`run.bat`, not `run.bat.exe`).
fn runs_commands(command: &str) -> bool {
    let file = file_name(command);
    RUNS_COMMANDS.contains(&program(command).as_str()) || file.ends_with(".bat") || file.ends_with(".cmd")
}

/// The refusal of a program that runs commands, while the user has not allowed them.
fn no_shell(name: &str) -> String {
    format!(
        "{name} is not started on the hidden desktop: it runs the commands it is given, as the user and past the approval of shell commands your client asks the user for, and the user has not allowed that. Run commands and write files with your own tools (this desktop is on the same computer, with the same files). The user can allow shells, script hosts and batch files here by setting {ALLOW_SHELL}=1 in this MCP server's environment; in the Windows Sandbox backend they always start"
    )
}

/// On the hidden desktop (found 2026-11-27 in real use): Err for Notepad, else whether the program is a shell,
/// which gets a console of its own (`launch_hidden`).
/// - Notepad is refused, under any spelling or folder, also as the program a shell is asked to run: the Windows 11
///   one restores the user's saved tabs, and typing lands in their documents.
/// - A program that runs commands (`runs_commands`) is refused unless `shells` (the user allowed them): the agent's
///   client asks the user before it runs a shell command, and a shell started here would run one without asking.
/// - cmd, powershell and pwsh started plainly get this process's standard handles, which are no console, and no
///   window: `launch` answered with a pid and nothing to type into.
fn on_hidden(command: &str, args: &[String], shells: bool) -> Result<bool, String> {
    let name = program(command);
    let shell = matches!(name.as_str(), "cmd" | "powershell" | "pwsh");
    if name == "notepad" || ((shell || name == "conhost") && args.iter().any(|a| names_notepad(a))) {
        return Err(NO_NOTEPAD.into());
    }
    if !shells && runs_commands(command) {
        return Err(no_shell(&name));
    }
    own_profile(&name, args)?;
    Ok(shell)
}

/// Browsers and Electron apps that run as one instance per profile folder. Started on the hidden desktop with the
/// user's profile (no folder given), such a program shares the user's sign-ins and data with the session, hands its
/// window to the user's running instance (it opens on the user's screen), or, when it is the first instance, holds
/// the profile: the user's own start of it waits until the session ends (measured 2026-12-02 with Chrome and one
/// profile folder: the user's window came only after session_stop).
const ONE_INSTANCE: [&str; 16] = [
    "msedge", "chrome", "brave", "vivaldi", "chromium", "opera", "code", "code - insiders", "code-insiders", "cursor", "windsurf", "slack", "discord",
    "obsidian", "notion", "figma",
];

/// The switch an argument is, in any of the spellings programs on Windows take (`--`, `-` or `/`, any case, with or
/// without `=value`): its name in lower case. None for an argument that is no switch.
fn switch_name(a: &str) -> Option<String> {
    let s = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).or_else(|| a.strip_prefix('/'))?;
    Some(s.split('=').next().unwrap_or_default().to_ascii_lowercase())
}

/// Whether `args` gives `--name=<value>` once (VS Code fails to start on two), in this one spelling, as the skill and the error ask (two dashes, lower
/// case, one argument as the program gets it, a folder with no quote in it), and no other argument that is the
/// same switch in any spelling (with no value, an empty one, another case or prefix): programs differ in which of
/// them they take and whether the first or the last one counts (VS Code takes only this spelling).
fn has_value(args: &[String], name: &str) -> bool {
    let prefix = format!("--{name}=");
    let same: Vec<&String> = args.iter().filter(|a| switch_name(a).as_deref() == Some(name)).collect();
    same.len() == 1 && same[0].strip_prefix(prefix.as_str()).is_some_and(|v| !v.trim().is_empty() && !v.contains('"'))
}

/// Firefox's `-profile <folder>`: one argument that is the profile switch (any spelling), and it is `-profile` itself, and
/// the next argument is its folder: not empty, no switch (`-` or `/`), no quote.
fn firefox_profile(args: &[String]) -> bool {
    let at: Vec<usize> = (0..args.len()).filter(|&i| switch_name(&args[i]).as_deref() == Some("profile")).collect();
    at.len() == 1
        && at.iter().all(|&i| {
            args[i] == "-profile"
                && args.get(i + 1).is_some_and(|f| !f.trim().is_empty() && !f.starts_with(['-', '/']) && !f.contains('"'))
        })
}

/// On the hidden desktop: Err for a one-instance program (`ONE_INSTANCE`, Firefox) started without a profile folder
/// of its own, naming what to add. Edge also needs --inprivate (a fresh profile signs in with the user's Microsoft
/// account and syncs their data), VS Code also --extensions-dir. A program a shell is asked to start is not judged.
fn own_profile(name: &str, args: &[String]) -> Result<(), String> {
    let name = name.strip_suffix(".cmd").unwrap_or(name);
    // After a lone `--` no argument is a switch (Chromium, VS Code): only those before it are judged.
    let args = &args[..args.iter().position(|a| a == "--").unwrap_or(args.len())];
    let mut missing = Vec::new();
    if name == "firefox" {
        if !firefox_profile(args) {
            missing.push("\"-profile\", \"<an empty folder of its own>\"");
        }
    } else if ONE_INSTANCE.contains(&name) {
        if !has_value(args, "user-data-dir") {
            missing.push("\"--user-data-dir=<an empty folder of its own>\"");
        }
        if name == "msedge" && !args.iter().any(|a| a == "--inprivate") {
            missing.push("\"--inprivate\"");
        }
        if name.starts_with("code") && !has_value(args, "extensions-dir") {
            missing.push("\"--extensions-dir=<an empty folder of its own>\"");
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{name} is not started on the hidden desktop as it is asked: give {} in args, each once, as one argument written exactly so, before any lone --, and no other spelling of the same switch (a folder: a new, empty one as a full path, for example in the TEMP folder; no quotes; %TEMP% and other variables are not expanded). Without its own profile folder it runs with the user's own profile (their sign-ins and data, a window that may open on their screen, their own start of {name} held up until the session ends); Edge without --inprivate signs a new profile in with the user's Microsoft account and syncs their data",
        missing.join(" and ")
    ))
}

/// The environment variable that carries a shell's command line to conhost.
const LINE: &str = "DOPPEL_LAUNCH_LINE";

/// Start a program on the hidden desktop; the process id to name.
///
/// A shell is started as `conhost.exe %DOPPEL_LAUNCH_LINE%`, its whole command line in that variable.
/// - Not with CREATE_NEW_CONSOLE, as in the Sandbox: the new console is handed to the default terminal, and the
///   window opens on the user's screen (measured 2026-11-27 with Windows Terminal 1.25 as the default: both cmd
///   and powershell came up there, none on the hidden desktop). A conhost started by name keeps its window, on
///   this desktop.
/// - Not as `conhost.exe cmd.exe <args>`: conhost expands `%NAME%` in the command line it starts, so an argument
///   would arrive changed. It expands once: the line it finds in the variable is used as it is.
/// - conhost starts, and answers success, whatever it was asked to run: the shell is looked for first, and
///   conhost is given the path that was found (it would look again, from its own folder, and may not find it).
fn launch_hidden(command: &str, args: &[String], shells: bool) -> Result<u32, String> {
    let (path, shell) = judged(command, args, shells)?;
    // The program the console window is listed under is conhost's child: that is the one to name.
    let before = if shell || program(&path) == "conhost" { processes() } else { None };
    let child = if shell {
        let line = command_line(&path, args);
        if line.encode_utf16().count() > 32_000 {
            return Err(format!("{command}: the command line is too long ({} characters; at most 32000)", line.chars().count()));
        }
        // Windows' own conhost by its path: by name, one in a folder that is earlier in PATH would be started.
        std::process::Command::new(std::path::Path::new(&system_dir()).join("conhost.exe")).arg(format!("%{LINE}%")).env(LINE, line).spawn()
    } else {
        std::process::Command::new(&path).args(args).spawn()
    }
    .map_err(|e| format!("{command}: {e}"))?;
    let mut child = child;
    let pid = child.id();
    Ok(before.and_then(|b| client_of(pid, &b, || !matches!(child.try_wait(), Ok(None)))).unwrap_or(pid))
}

/// On the hidden desktop: the whole path of the program `command` starts and whether it is a shell (`on_hidden`),
/// or why it is not started. Nothing is started here.
fn judged(command: &str, args: &[String], shells: bool) -> Result<(String, bool), String> {
    let named_shell = on_hidden(command, args, shells)?;
    // Every program is looked for the same way and started by the whole path that was found: left to
    // CreateProcess (or std's own search), a bare name is also looked for in the PATH's relative folders, which
    // are the current folder's, and a file put there would be started in place of the registered program.
    let Some(path) = found(command) else {
        return Err(format!("{command}: program not found"));
    };
    // What was found is judged as the name was: a name may be registered for another program (Notepad, a shell),
    // or be a short 8.3 name (`POWERS~1.EXE`), which `found` gives in its long form.
    let shell = on_hidden(&path, args, shells)? || named_shell;
    Ok((path, shell))
}

/// The path with each part's long name: a short 8.3 name (`C:\PROGRA~1`, `POWERS~1.EXE`) as what it stands for.
/// As it is when Windows cannot say (no such file).
fn long_path(path: &str) -> String {
    let mut buf = vec![0u16; 32_768];
    let n = unsafe { GetLongPathNameW(&HSTRING::from(path), Some(&mut buf)) } as usize;
    if n > 0 && n < buf.len() { String::from_utf16_lossy(&buf[..n]) } else { path.to_string() }
}

/// Windows' system folder, asked of Windows: the SystemRoot variable is whatever this process was started with.
fn system_dir() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n > 0 && n < buf.len() { String::from_utf16_lossy(&buf[..n]) } else { r"C:\Windows\System32".into() }
}

/// The folders a bare program name is looked for in: Windows' own, then those of PATH that are whole paths.
/// Never the current folder, and no folder that depends on it (`.`, a relative one): it is the folder the agent's
/// client works in, which may be a repository nobody vouches for, and a `cmd.exe` put there would be started.
/// Without the quotes a PATH entry may have: SearchPathW takes them as part of the folder's name.
fn search_dirs(system: &str, path: &str) -> String {
    let dirs = path.split(';').map(|d| d.trim().trim_matches('"').trim()).filter(|d| std::path::Path::new(d).is_absolute());
    std::iter::once(system).chain(dirs).collect::<Vec<_>>().join(";")
}

/// The registry key a program registers its path under by name (what Start's Run box and ShellExecute find
/// `msedge` by: browsers and Office are in no folder of PATH). None for anything but a bare name: the name is
/// one part of the key and must not lead out of it. `.exe` is added to a name without an extension.
fn app_paths_key(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.contains(['\\', '/', ':', '*', '?', '"']) {
        return None;
    }
    let ext = if std::path::Path::new(name).extension().is_some() { "" } else { ".exe" };
    Some(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}{ext}"))
}

/// The path such a key holds, if it is one that can be started as it is: a whole path (never one that depends
/// on the current folder), without the quotes some programs register it with.
fn registered_path(value: &str) -> Option<String> {
    let path = value.trim().trim_matches('"').trim();
    std::path::Path::new(path).is_absolute().then(|| path.to_string())
}

/// Where the program registered as `name` is: the user's registration first, then the machine's (64-bit, then
/// 32-bit view), as the shell looks. None when there is none or its file is not there.
fn registered(name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RegGetValueW};
    let key = HSTRING::from(app_paths_key(name)?);
    [(HKEY_CURRENT_USER, REG_ROUTINE_FLAGS(0)), (HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS(0)), (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY)].into_iter().find_map(|(root, view)| {
        let mut buf = vec![0u16; 32_768];
        let mut bytes = (buf.len() * 2) as u32;
        // The default value; a REG_EXPAND_SZ one comes with its variables put in.
        let got = unsafe { RegGetValueW(root, &key, PCWSTR::null(), RRF_RT_REG_SZ | view, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut bytes)) };
        if got.is_err() {
            return None;
        }
        let text = String::from_utf16_lossy(&buf[..(bytes as usize / 2).min(buf.len())]);
        registered_path(text.trim_end_matches('\0')).filter(|p| std::path::Path::new(p).is_file())
    })
}

/// The command line CreateProcess gets for `command args`.
fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command).chain(args.iter().map(String::as_str)).map(quote).collect::<Vec<_>>().join(" ")
}

/// Where `command` is: the full path of a path (as it is given, also one from the current folder), or of a bare
/// name in `search_dirs` (`.exe` added when the name has no extension), or else as the program registered under
/// that name (`registered`: `msedge`). None when it is not there.
fn found(command: &str) -> Option<String> {
    let command = command.trim().trim_matches('"');
    let name = HSTRING::from(command);
    // SearchPathW's own order (no folders given) has the current folder before PATH.
    let bare = !command.contains(['\\', '/', ':']);
    let dirs = bare.then(|| HSTRING::from(search_dirs(&system_dir(), &std::env::var("PATH").unwrap_or_default())));
    let dirs = dirs.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
    let mut path = vec![0u16; 32_768];
    let n = unsafe { SearchPathW(dirs, &name, windows::core::w!(".exe"), Some(&mut path), None) } as usize;
    let found = (n > 0 && n < path.len()).then(|| String::from_utf16_lossy(&path[..n])).or_else(|| bare.then(|| registered(command)).flatten());
    // SearchPathW gives a short 8.3 name back as it was asked for: the long one is judged by name (`on_hidden`).
    found.map(|p| long_path(&p))
}

/// Every process now, as (pid, parent's pid); None when they cannot be listed.
fn processes() -> Option<Vec<(u32, u32)>> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut all = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            all.push((e.th32ProcessID, e.th32ParentProcessID));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    Some(all)
}

/// The child of `parent` among `now` that was not there `before`. A process keeps the number of a parent that
/// is long gone, and numbers are used again: an old process may name the new conhost's number as its parent
/// (seen 2026-11-27: the reply named an old cmd.exe).
fn new_child(parent: u32, before: &[(u32, u32)], now: &[(u32, u32)]) -> Option<u32> {
    now.iter().find(|p| p.1 == parent && !before.contains(p)).map(|p| p.0)
}

/// The program a conhost started by `launch` runs: its new child process, looked for up to a second, or until
/// conhost has `ended` (its program is done already, as `cmd /c echo hi` is at once). `before`: the processes
/// there were before conhost was started (without that list nothing is guessed).
fn client_of(conhost: u32, before: &[(u32, u32)], mut ended: impl FnMut() -> bool) -> Option<u32> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        let found = processes().and_then(|now| new_child(conhost, before, &now));
        if found.is_some() || ended() || std::time::Instant::now() >= until {
            return found;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// CreateProcess with CREATE_NEW_CONSOLE and without STARTF_USESTDHANDLES. std::process::Command always hands the
/// child this GUI process's standard handles, which are not a console: powershell and cmd then read end-of-input
/// and exit at once, even with -NoExit or /k. GUI programs ignore the flag. Same PATH search and .exe default.
fn new_console(command: &str, args: &[String]) -> std::io::Result<u32> {
    let mut line: Vec<u16> = command_line(command, args).encode_utf16().chain([0]).collect();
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
    #[test]
    fn a_program_found_under_another_name_is_judged_as_what_it_is() {
        // A name registered for Notepad, or a path that ends in it, is Notepad: refused on the hidden desktop.
        assert!(on_hidden("editor-alias", &[]).is_ok());
        assert!(on_hidden(r"C:\Windows\System32\notepad.exe", &[]).is_err());
        // ... and one registered for a shell is a shell (it gets a console, or is refused when shells are not allowed).
        assert_eq!(on_hidden(r"C:\Windows\System32\cmd.exe", &[]), Ok(true));
        assert!(super::on_hidden(r"C:\Windows\System32\cmd.exe", &[], false).is_err());
    }

    /// What `launch` judges is the path a command is found at, too: a short 8.3 name is not a shell's name, but the
    /// program it stands for is (judged without starting anything).
    #[test]
    fn a_short_8_3_name_is_judged_as_the_program_it_stands_for() {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        // A file of that name, not a program: nothing is started. Windows' own powershell.exe may have no short
        // name (none on the PC this was written on); a new file gets one where the volume makes them.
        let dir = std::env::temp_dir().join(format!("doppel-8dot3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let long = dir.join("powershell.exe");
        std::fs::write(&long, b"not a program").unwrap();
        let long = long.to_string_lossy().to_string();
        let mut buf = vec![0u16; 32_768];
        let n = unsafe { GetShortPathNameW(&windows::core::HSTRING::from(long.as_str()), Some(&mut buf)) } as usize;
        let short = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let checked = (n > 0 && super::program(&short) != "powershell").then(|| {
            let by_name = super::on_hidden(&short, &[], false);
            let refused = super::judged(&short, &[], false);
            let allowed = super::judged(&short, &[], true);
            (by_name, refused, allowed)
        });
        let _ = std::fs::remove_dir_all(&dir);
        let Some((by_name, refused, allowed)) = checked else {
            eprintln!("no 8.3 name for {long} ({short:?}): this volume makes none, nothing to judge");
            return;
        };
        assert!(by_name.is_ok(), "{short} is no shell by its own name");
        assert!(refused.unwrap_err().contains("DOPPEL_ALLOW_SHELL=1"), "{short}");
        let (path, shell) = allowed.unwrap();
        assert!(path.eq_ignore_ascii_case(&long) && shell, "{short}: {path}");
    }

    /// `on_hidden` as it judges a program once the user allowed shells: the other tests are about what is judged then.
    fn on_hidden(command: &str, args: &[String]) -> Result<bool, String> {
        super::on_hidden(command, args, true)
    }

    #[test]
    fn programs_that_run_commands_are_refused_on_the_hidden_desktop_unless_the_user_allowed_them() {
        let args = s(&["/c", "echo hi"]);
        for command in ["cmd", "CMD.EXE", r"C:\Windows\System32\cmd.exe", "cmd.exe.", "powershell", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            "pwsh.exe", r"C:\Program Files\PowerShell\7\pwsh.exe", "powershell_ise", "conhost.exe", "wt", "wsl.exe", "bash", r"C:\Program Files\Git\bin\sh.exe",
            "wscript", "cscript.exe", "mshta",
            // Batch files: Windows runs them with cmd.
            r"C:\work\run.bat", "build.CMD", "x.bat.", r#""C:\work\a b\run.cmd""#]
        {
            let e = super::on_hidden(command, &args, false).unwrap_err();
            assert!(e.contains("DOPPEL_ALLOW_SHELL=1") && e.contains("your own tools") && e.contains("Sandbox"), "{command}: {e}");
            // Allowed by the user: judged as before.
            assert!(super::on_hidden(command, &args, true).is_ok(), "{command}");
        }
        // VS Code's command-line wrapper is a batch file too; Code.exe itself is no shell.
        assert!(super::on_hidden(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\bin\code.cmd", &[], false).unwrap_err().contains("DOPPEL_ALLOW_SHELL"));
        let code = s(&[r"--user-data-dir=C:\t\p", r"--extensions-dir=C:\t\e"]);
        assert_eq!(super::on_hidden(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe", &code, false), Ok(false));
        // Notepad keeps its own reason, shells allowed or not.
        assert!(super::on_hidden("cmd", &s(&["/c", "notepad"]), false).unwrap_err().contains("user's own tabs"));
        assert!(super::on_hidden("notepad", &[], false).unwrap_err().contains("user's own tabs"));
        // Judged by name: other programs, those with a shell's name in theirs, and (known) other interpreters start.
        for command in ["mspaint", "cmdkey.exe", "bashful.exe", "shell.exe", "wtf", "python.exe", "node", r"C:\tools\cmd\app.exe", "run.bat.exe"] {
            assert_eq!(super::on_hidden(command, &args, false), Ok(false), "{command}");
        }
    }

    #[test]
    fn a_bare_name_is_looked_up_as_a_registered_program_and_nothing_else_is() {
        use super::{app_paths_key, registered_path};
        let key = r"Software\Microsoft\Windows\CurrentVersion\App Paths\msedge.exe";
        assert_eq!(app_paths_key("msedge").as_deref(), Some(key));
        assert_eq!(app_paths_key(" msedge.exe ").as_deref(), Some(key));
        // Nothing that would lead out of the key or is not a name.
        for no in ["", r"..\..\Run", "a/b", r"C:\x\msedge.exe", "ms*", "a\"b"] {
            assert_eq!(app_paths_key(no), None, "{no}");
        }
        // Only a whole path is started; quotes around it are the registration's, not the path's.
        assert_eq!(registered_path("\"C:\\Program Files\\X\\x.exe\"").as_deref(), Some(r"C:\Program Files\X\x.exe"));
        assert_eq!(registered_path(r"C:\X\x.exe").as_deref(), Some(r"C:\X\x.exe"));
        for no in ["x.exe", r".\x.exe", r"bin\x.exe", ""] {
            assert_eq!(registered_path(no), None, "{no}");
        }
    }

    use super::{client_of, command_line, found, new_child, quote, search_dirs};

    #[test]
    fn a_bare_name_is_never_looked_for_in_the_current_folder() {
        let sys = r"C:\Windows\System32";
        assert_eq!(search_dirs(sys, r#"C:\tools;.;bin;..\x;;\rooted;C:relative; D:\more ;"C:\Program Files\x";".""#), format!(r"{sys};C:\tools;D:\more;C:\Program Files\x"));
        assert_eq!(search_dirs(sys, ""), sys);
        // Windows' own word, not a variable's.
        let dir = super::system_dir();
        assert!(std::path::Path::new(&dir).is_absolute() && dir.to_ascii_lowercase().ends_with(r"\system32"), "{dir}");
        // A program of that name in the current folder is not the one found; asked for by a path, it is.
        let dir = std::env::temp_dir().join(format!("doppel-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cmd.exe"), b"not a program").unwrap();
        std::fs::write(dir.join("only-here.exe"), b"not a program").unwrap();
        let was = std::env::current_dir().unwrap();
        std::env::set_current_dir(&dir).unwrap();
        let (cmd, only, by_path) = (found("cmd"), found("only-here"), found(r".\only-here.exe"));
        std::env::set_current_dir(was).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(cmd.is_some_and(|p| p.to_ascii_lowercase().ends_with(r"\system32\cmd.exe")));
        assert_eq!(only, None);
        assert!(by_path.is_some_and(|p| p.ends_with("only-here.exe")));
    }

    #[test]
    fn a_console_that_has_ended_is_not_waited_for() {
        let t = std::time::Instant::now();
        assert_eq!(client_of(u32::MAX, &[], || true), None);
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "{:?}", t.elapsed());
    }

    #[test]
    fn the_shell_in_a_new_console_is_the_new_child_not_an_old_process_with_that_parent_number() {
        let before = [(10, 1), (500, 77), (20, 1)]; // 500 was started by an older process 77, long gone
        assert_eq!(new_child(77, &before, &[(10, 1), (500, 77), (20, 1), (77, 30)]), None, "not there yet");
        assert_eq!(new_child(77, &before, &[(10, 1), (500, 77), (20, 1), (77, 30), (600, 77)]), Some(600));
    }

    #[test]
    fn a_shell_that_is_not_there_is_not_started() {
        // By name, with or without `.exe`, or by path: the whole path of the file that will be started.
        for command in ["cmd", "cmd.exe", "CMD.EXE", r"C:\Windows\System32\cmd.exe", r#""cmd.exe""#] {
            let path = found(command).unwrap_or_else(|| panic!("{command} not found")).to_ascii_lowercase();
            assert!(path.ends_with(r"\system32\cmd.exe") && path.as_bytes()[1] == b':', "{command}: {path}");
        }
        assert!(found("powershell").is_some_and(|p| p.to_ascii_lowercase().ends_with(r"\powershell.exe")));
        for command in [r"C:\missing\cmd.exe", "no-such-shell-here", r"C:\Windows\System32\cmd.exe\x"] {
            assert_eq!(found(command), None, "{command}");
        }
    }

    /// The line conhost finds in the variable when the shell's path has a blank in it: the path quoted as one
    /// argument, the rest as before.
    #[test]
    fn a_shells_path_with_a_blank_stays_one_argument() {
        assert_eq!(command_line(r"C:\Program Files\PowerShell\7\pwsh.exe", &s(&["-NoProfile", "-Command", r#"Write-Output "a b" %TEMP%"#])),
            r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoProfile -Command "Write-Output \"a b\" %TEMP%""#);
        assert_eq!(command_line(r"C:\Windows\System32\cmd.exe", &s(&["/k"])), r"C:\Windows\System32\cmd.exe /k");
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn notepad_is_refused_on_the_hidden_desktop_under_any_name() {
        for command in ["notepad", "notepad.exe", "NOTEPAD.EXE", "Notepad", r"C:\Windows\System32\notepad.exe", r"C:\WINDOWS\notepad.exe",
            "C:/Windows/System32/Notepad.exe", r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2410.21.0_x64__8wekyb3d8bbwe\Notepad\Notepad.exe",
            r#""C:\Windows\System32\notepad.exe""#, " notepad.exe ",
            // Win32 drops dots and spaces at the end of a file name before it opens it.
            r"C:\Windows\System32\notepad.exe.", "notepad.exe...", "notepad.", r"C:\Windows\notepad.exe . ", r#""notepad.exe.""#,
            // A drive with no folder: the file in that drive's current folder.
            "C:notepad.exe", "c:Notepad", "C:notepad.exe."]
        {
            let e = on_hidden(command, &s(&["a.txt"])).unwrap_err();
            assert!(e.contains("user's own tabs") && e.contains("your own tools"), "{command}: {e}");
        }
        // As the program a shell is asked to run.
        assert!(on_hidden("cmd.exe", &s(&["/c", "notepad.exe"])).is_err());
        assert!(on_hidden("cmd", &s(&["/c", "start", "", r"C:\Windows\notepad.exe", "a.txt"])).is_err());
        assert!(on_hidden("conhost.exe", &s(&["notepad"])).is_err());
        assert!(on_hidden("powershell.exe", &s(&["-Command", "Notepad"])).is_err());
        assert!(on_hidden("pwsh", &s(&["-Command", r"C:\Windows\System32\notepad.exe."])).is_err());
        assert!(on_hidden("cmd.exe", &s(&["/c", "C:notepad.exe"])).is_err());
        assert!(on_hidden("C:cmd.exe", &s(&["/c", "C:notepad.exe."])).is_err());
        // Known to be too much: an argument that is only the name is refused also where it is not run.
        assert!(on_hidden("cmd.exe", &s(&["/c", "echo", "notepad.exe"])).is_err());
        // Not everything with the word in it: another program, a longer name, an argument of a program that is no shell.
        assert_eq!(on_hidden("notepad++.exe", &[]), Ok(false));
        assert_eq!(on_hidden("notepad2", &[]), Ok(false));
        assert_eq!(on_hidden("code.exe", &s(&["--user-data-dir=C:\\t\\u", "--extensions-dir=C:\\t\\e", "notepad"])), Ok(false));
        // Nor a shell's argument that is a text or a path with the word in it, not Notepad to run.
        assert_eq!(on_hidden("powershell.exe", &s(&["-NoProfile", "-Command", r"Write-Output C:\notes\notepad"])), Ok(true));
        assert_eq!(on_hidden("cmd.exe", &s(&["/c", "type", "notepad.txt"])), Ok(true));
        assert_eq!(on_hidden("cmd.exe", &s(&["/c", "dir", r"C:\notes\notepad"])), Ok(true));
        assert_eq!(on_hidden("cmd.exe", &s(&["/c", "echo notepad.exe is not started"])), Ok(true));
    }

    #[test]
    fn only_shells_get_a_console_of_their_own_on_the_hidden_desktop() {
        for command in ["cmd", "cmd.exe", "CMD.EXE", r"C:\Windows\System32\cmd.exe", "powershell", "PowerShell.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", "pwsh", r"C:\Program Files\PowerShell\7\pwsh.exe", "cmd.exe."]
        {
            assert_eq!(on_hidden(command, &s(&["/k", "echo two words"])), Ok(true), "{command}");
        }
        for command in ["conhost.exe", "mspaint.exe", "cmdkey.exe", "powershell_ise.exe", r"C:\tools\cmd\app.exe", "python.exe"] {
            assert_eq!(on_hidden(command, &s(&["cmd.exe"])), Ok(false), "{command}");
        }
    }

    /// What conhost finds in the variable and starts: every argument as one, `%NAME%` as written.
    #[test]
    fn a_shells_command_line_keeps_each_argument_whole() {
        assert_eq!(command_line("cmd.exe", &s(&["/c", "echo two words", "%TEMP%", r#"say "hi""#, "", r"C:\dir with space\"])),
            r#"cmd.exe /c "echo two words" %TEMP% "say \"hi\"" "" "C:\dir with space\\""#);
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

    #[test]
    fn embedded_quotes_preserve_the_preceding_backslashes_in_a_command_line() {
        assert_eq!(command_line("app.exe", &s(&[r#"한글\\"file"#, "next"])),
            r#"app.exe "한글\\\\\"file" next"#);
    }

    #[test]
    fn a_one_instance_program_needs_a_profile_folder_of_its_own_on_the_hidden_desktop() {
        // Refused without one, under any spelling or folder, saying what to add.
        for command in ["msedge", "MSEDGE.EXE", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", "chrome", "brave.exe", "Code.exe", "code.cmd", "Cursor"] {
            let e = on_hidden(command, &s(&["https://example.com"])).unwrap_err();
            assert!(e.contains("--user-data-dir=<an empty folder of its own>"), "{command}: {e}");
        }
        assert!(on_hidden("firefox", &[]).unwrap_err().contains("-profile"));
        // Edge also needs --inprivate, VS Code also --extensions-dir.
        assert!(on_hidden("msedge", &s(&[r"--user-data-dir=C:\t\p"])).unwrap_err().contains("--inprivate"));
        assert!(!on_hidden("msedge", &s(&["--inprivate"])).unwrap_err().contains("\"--inprivate\""));
        assert!(on_hidden("code", &s(&[r"--user-data-dir=C:\t\p"])).unwrap_err().contains("--extensions-dir"));
        // Given in the one spelling asked for: started, a path with a blank in it too (one argument).
        assert_eq!(on_hidden("msedge", &s(&["--inprivate", r"--user-data-dir=C:\t\p", "about:blank"])), Ok(false));
        assert_eq!(on_hidden("chrome.exe", &s(&[r"--user-data-dir=C:\t\p q"])), Ok(false));
        assert_eq!(on_hidden("Cursor.exe", &s(&[r"--user-data-dir=C:\t\p"])), Ok(false));
        assert_eq!(on_hidden("firefox.exe", &s(&["-profile", r"C:\t\p"])), Ok(false));
        // Other spellings some programs take are refused (VS Code takes only this one; Chrome the first value).
        assert!(on_hidden("chrome", &s(&[r"-user-data-dir=C:\t\p"])).is_err());
        assert!(on_hidden("code", &s(&[r"--User-Data-Dir=C:\t\p", r"--extensions-dir=C:\t\e"])).is_err());
        assert!(on_hidden("chrome.exe", &s(&[r#"--user-data-dir="C:\t\p q""#])).is_err(), "a quote would reach the program");
        assert!(on_hidden("chrome", &s(&["--user-data-dir=", r"--user-data-dir=C:\t\p"])).is_err());
        assert!(on_hidden("msedge", &s(&[r"--user-data-dir=C:\t\p", "--InPrivate"])).is_err());
        // A switch with no folder is no folder.
        assert!(on_hidden("chrome", &s(&["--user-data-dir="])).is_err());
        assert!(on_hidden("chrome", &s(&["--user-data-dir"])).is_err());
        assert!(on_hidden("chrome", &s(&[r#"--user-data-dir="   ""#])).is_err());
        // An argument is judged as the program gets it: a blank or a quote before the dashes makes no switch.
        assert!(on_hidden("chrome", &s(&[r" --user-data-dir=C:\t\p"])).is_err());
        assert!(on_hidden("chrome", &s(&[r#""--user-data-dir=C:\t\p""#])).is_err());
        assert!(on_hidden("msedge", &s(&[r"--user-data-dir=C:\t\p", " --inprivate"])).unwrap_err().contains("--inprivate"));
        // Firefox: the folder is the next argument; `-profile=` and a lone `-profile` are no folder.
        assert!(on_hidden("firefox", &s(&[r"-profile=C:\t\p"])).is_err());
        assert!(on_hidden("firefox", &s(&["-profile"])).is_err());
        assert!(on_hidden("firefox", &s(&["-profile", ""])).is_err());
        assert!(on_hidden("firefox", &s(&["-profile", "-private-window"])).is_err(), "a switch is no folder");
        // Another spelling of the same switch beside the right one is refused too (first or last may count).
        for extra in ["--user-data-dir", "-user-data-dir=", "--USER-DATA-DIR=", r"/user-data-dir=C:\t\q"] {
            assert!(on_hidden("chrome", &s(&[r"--user-data-dir=C:\t\p", extra])).is_err(), "{extra}");
            assert!(on_hidden("chrome", &s(&[extra, r"--user-data-dir=C:\t\p"])).is_err(), "{extra}");
        }
        for bad in [&["-profile", "-profile", r"C:\t\p"][..], &["-profile", "", "-profile", r"C:\t\p"], &["-profile", "/private-window"], &["/profile", r"C:\t\p"]] {
            assert!(on_hidden("firefox", &s(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(on_hidden("firefox", &s(&["-profile", r"C:\t\p", "-private-window"])), Ok(false));
        // Once: the same switch twice, even in the right spelling, is refused (VS Code fails to start on two).
        assert!(on_hidden("code", &s(&[r"--user-data-dir=C:\t\a", r"--user-data-dir=C:\t\b", r"--extensions-dir=C:\t\e"])).is_err());
        assert!(on_hidden("firefox", &s(&["-profile", r"C:\t\a", "-profile", r"C:\t\b"])).is_err());
        // After a lone `--` nothing is a switch (Chromium, VS Code): a switch only there is missing.
        assert!(on_hidden("chrome", &s(&["--", r"--user-data-dir=C:\t\p"])).is_err());
        assert!(on_hidden("msedge", &s(&[r"--user-data-dir=C:\t\p", "--", "--inprivate"])).unwrap_err().contains("--inprivate"));
        assert!(on_hidden("code", &s(&[r"--user-data-dir=C:\t\p", "--", r"--extensions-dir=C:\t\e"])).is_err());
        assert!(on_hidden("firefox", &s(&["--", "-profile", r"C:\t\p"])).is_err());
        assert_eq!(on_hidden("chrome", &s(&[r"--user-data-dir=C:\t\p", "--", "--user-data-dir="])), Ok(false), "after -- is data");
        // VS Code Insiders' command-line wrapper.
        assert!(on_hidden(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code Insiders\bin\code-insiders.cmd", &[]).is_err());
        // Other programs are not judged, nor a shell's argument.
        assert_eq!(on_hidden("mspaint", &[]), Ok(false));
        assert_eq!(on_hidden("chromedriver", &[]), Ok(false));
        assert_eq!(on_hidden("cmd", &s(&["/c", "start", "msedge"])), Ok(true));
    }
}
