//! Start a program on the agent desktop. CreateProcess (std::process::Command) first, which finds names on PATH;
//! if that finds nothing, ShellExecuteEx, which also knows App Paths (msedge, ...), URLs and documents.
//! Not on the hidden desktop: the shell may hand the request to a process on the user's desktop (a running
//! browser, Explorer), and the window would open on the user's screen.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, CreateProcessW, GetProcessId, PROCESS_INFORMATION, STARTUPINFOW};
use windows::Win32::Storage::FileSystem::SearchPathW;
use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Process id, or None when the shell handed the request to an already running process, and the arguments added
/// (`own_profile`) with the folders made for them.
/// The child inherits this process's desktop, so on the hidden desktop it opens there.
/// allow_shell is the Sandbox (not the hidden desktop); there console programs also get a console of their own.
/// On the hidden desktop the shells get theirs from conhost (`launch_hidden`), Notepad is refused, and so are
/// programs that run commands unless the user allowed them (`ALLOW_SHELL`); browsers and Electron apps get a
/// profile folder of the session's own in `profiles` unless they are given one (`own_profile`).
pub fn launch(command: &str, args: &[String], allow_shell: bool, profiles: &Path) -> Result<(Option<u32>, Added), String> {
    if !allow_shell {
        return launch_hidden(command, args, std::env::var(ALLOW_SHELL).as_deref() == Ok("1"), profiles).map(|(pid, added)| (Some(pid), added));
    }
    let started = new_console(command, args);
    match started.map(|pid| (Some(pid), Added::default())) {
        Ok(started) => Ok(started),
        Err(e) if e.kind() == ErrorKind::NotFound && allow_shell => {
            shell_execute(command, args).map(|pid| (pid, Added::default())).map_err(|se| format!("{command}: {e}; shell: {se}"))
        }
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
desktop is on the same computer, with the same files); to edit one, use an editor such as VS Code (it gets a profile folder of the \
session's own), or the Sandbox backend";

/// Set to `1` by the user in the MCP server's environment to let `launch` start programs that run commands
/// (`RUNS_COMMANDS`) on the hidden desktop. Its helper is started by the server, with the server's environment.
const ALLOW_SHELL: &str = "DOPPEL_ALLOW_SHELL";

/// Programs that run the commands they are given, in their arguments or typed in: Windows' shells and script
/// hosts, the console host and the terminal that start one (also by their own file names: Windows Terminal's
/// WindowsTerminal.exe and OpenConsole.exe), WSL, and bash and sh (Git's, with git-bash.exe, and WSL's). Judged by
/// name, as Notepad is: another program that runs what it is given (Python, Node, Explorer opening a file) is not one.
const RUNS_COMMANDS: [&str; 15] = [
    "cmd", "powershell", "pwsh", "powershell_ise", "conhost", "wt", "windowsterminal", "openconsole", "wsl", "bash", "git-bash", "sh", "wscript", "cscript", "mshta",
];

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

/// What `own_profile` added to a program's arguments (in front of them), and the folders made for it.
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub args: Vec<String>,
    pub folders: Vec<PathBuf>,
    /// The profile folder among `folders` (`--user-data-dir`, Firefox's `-profile`), the one signed in to: not VS
    /// Code's extensions folder.
    pub profile: Option<PathBuf>,
    /// `profile` was made by this launch (`launch_hidden`), not by an earlier one of the session.
    pub made: bool,
}

/// How a program is started on the hidden desktop (`on_hidden`).
#[derive(Debug, PartialEq)]
struct Start {
    /// It is a shell: it gets a console of its own (`launch_hidden`).
    shell: bool,
    /// Its arguments, what `own_profile` added in front.
    args: Vec<String>,
    added: Added,
}

/// On the hidden desktop (found 2026-11-27 in real use): Err for Notepad, else how the program is started: whether
/// it is a shell, which gets a console of its own (`launch_hidden`), and its arguments (`own_profile`).
/// - Notepad is refused, under any spelling or folder, also as the program a shell is asked to run: the Windows 11
///   one restores the user's saved tabs, and typing lands in their documents.
/// - A program that runs commands (`runs_commands`) is refused unless `shells` (the user allowed them): the agent's
///   client asks the user before it runs a shell command, and a shell started here would run one without asking.
/// - cmd, powershell and pwsh started plainly get this process's standard handles, which are no console, and no
///   window: `launch` answered with a pid and nothing to type into.
fn on_hidden(command: &str, args: &[String], shells: bool, profiles: &Path) -> Result<Start, String> {
    let name = program(command);
    let shell = matches!(name.as_str(), "cmd" | "powershell" | "pwsh");
    if name == "notepad" || ((shell || name == "conhost") && args.iter().any(|a| names_notepad(a))) {
        return Err(NO_NOTEPAD.into());
    }
    if !shells && runs_commands(command) {
        return Err(no_shell(&name));
    }
    let added = own_profile(&name, args, profiles)?;
    Ok(Start { shell, args: added.args.iter().chain(args).cloned().collect(), added })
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
/// without `=value`, with blanks around it: Chromium trims them before it reads a switch, base/command_line.cc): its
/// name in lower case. None for an argument that is no switch.
fn switch_name(a: &str) -> Option<String> {
    let a = a.trim();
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

/// On the hidden desktop a one-instance program (`ONE_INSTANCE`, Firefox) runs with a profile folder of its own:
/// the one given in `args`, or else one of this session's in `profiles` (named after the program; the session's
/// folder, with it, is removed when the session ends), added in front of the arguments. Edge also gets --inprivate
/// when it is not given (a fresh profile signs in with the user's Microsoft account and syncs their data), VS Code
/// also an --extensions-dir. Err when the switch is given, but not as `has_value` and `firefox_profile` take it
/// (another spelling, twice, empty, a quote): programs differ in which of those they take. A program a shell is
/// asked to start is not judged.
fn own_profile(name: &str, args: &[String], profiles: &Path) -> Result<Added, String> {
    let name = name.strip_suffix(".cmd").unwrap_or(name);
    // After a lone `--` no argument is a switch (Chromium, VS Code): only those before it are judged. Chromium trims
    // blanks first, so ` -- ` is one too.
    let before = &args[..args.iter().position(|a| a.trim() == "--").unwrap_or(args.len())];
    let given = |args: &[String], switch: &str| args.iter().any(|a| switch_name(a).as_deref() == Some(switch));
    let (mut added, mut wrong) = (Added::default(), Vec::new());
    if name == "firefox" {
        // With -osint the whole line must be `-osint [flags] -url <url>`, else Firefox ends at once (exit 127, Mozilla's
        // EnsureCommandlineSafe): no -profile can go with it, and the pid would say it started.
        if given(args, "osint") {
            return Err(format!("{name} is not started on the hidden desktop as it is asked: -osint (how Windows hands {name} a link) allows no other argument, and here {name} needs one, -profile with a folder of its own, so it would end at once. Give the address alone instead ([\"<url>\"])."));
        }
        // Firefox takes no lone `--` (Mozilla's CheckArg reads every argument): a profile switch anywhere is given, and judged.
        if !given(args, "profile") {
            let folder = profiles.join(name);
            added.args.extend(["-profile".to_string(), folder.display().to_string()]);
            added.profile = Some(folder.clone());
            added.folders.push(folder);
        } else if !firefox_profile(args) {
            wrong.push("\"-profile\", \"<folder>\"".to_string());
        }
    } else if ONE_INSTANCE.contains(&name) {
        let switches: &[(&str, &str)] = if name.starts_with("code") { &[("user-data-dir", ""), ("extensions-dir", " extensions")] } else { &[("user-data-dir", "")] };
        // Named after the program without blanks: VS Code Insiders' wrapper (code-insiders.cmd) and its program
        // (Code - Insiders.exe) get one folder.
        let key: String = name.split_whitespace().collect();
        for (switch, suffix) in switches {
            if !given(before, switch) {
                let folder = profiles.join(format!("{key}{suffix}"));
                added.args.push(format!("--{switch}={}", folder.display()));
                if suffix.is_empty() {
                    added.profile = Some(folder.clone());
                }
                added.folders.push(folder);
            } else if !has_value(before, switch) {
                wrong.push(format!("\"--{switch}=<folder>\""));
            }
        }
        if name == "msedge" && !before.iter().any(|a| a == "--inprivate") {
            added.args.push("--inprivate".into());
        }
    }
    if wrong.is_empty() {
        return Ok(added);
    }
    // Firefox's switch and its folder are two arguments, and Firefox has no lone `--`.
    let how = if name == "firefox" { "as these two arguments" } else { "as one argument before any lone --" };
    Err(format!(
        "{name} is not started on the hidden desktop as it is asked: {} is given in a spelling, more than once, empty or with a quote, and programs differ in which of those they take. Leave it out to have a profile folder of this session's own (new and empty, removed when the session ends), or give it once, written exactly so, {how} (a new, empty folder as a full path; no quotes; %TEMP% and other variables are not expanded). Without a profile folder of its own {name} would run with the user's own profile (their sign-ins and data, a window that may open on their screen, their own start of {name} held up until the session ends)",
        wrong.join(" and ")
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
fn launch_hidden(command: &str, args: &[String], shells: bool, profiles: &Path) -> Result<(u32, Added), String> {
    let (path, Start { shell, args, mut added }) = judged(command, args, shells, profiles)?;
    added.made = added.profile.as_ref().is_some_and(|p| !p.exists());
    for folder in &added.folders {
        std::fs::create_dir_all(folder).map_err(|e| format!("{command}: could not make its profile folder {}: {e}", folder.display()))?;
    }
    let args = &args[..];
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
    Ok((before.and_then(|b| client_of(pid, &b, || !matches!(child.try_wait(), Ok(None)))).unwrap_or(pid), added))
}

/// On the hidden desktop: the whole path of the program `command` starts and how (`on_hidden`), or why it is not
/// started. Nothing is started or made here.
fn judged(command: &str, args: &[String], shells: bool, profiles: &Path) -> Result<(String, Start), String> {
    judged_as(command, args, shells, profiles, found)
}

/// `judged`, with what finds the program (`found`; a test gives where a name is registered).
fn judged_as(command: &str, args: &[String], shells: bool, profiles: &Path, found: impl Fn(&str) -> Option<String>) -> Result<(String, Start), String> {
    // The name first: a name that is refused is refused also when nothing of that name is found.
    on_hidden(command, args, shells, profiles)?;
    // Every program is looked for the same way and started by the whole path that was found: left to
    // CreateProcess (or std's own search), a bare name is also looked for in the PATH's relative folders, which
    // are the current folder's, and a file put there would be started in place of the registered program.
    let Some(path) = found(command) else {
        return Err(format!("{command}: program not found"));
    };
    // What was found is judged as the name was: a name may be registered for another program (Notepad, a shell).
    // It is judged first, so a profile folder is named after the program that runs, whichever name App Paths has
    // it under; then the name, with what that added (nothing is added twice).
    let by_path = on_hidden(&path, args, shells, profiles)?;
    let mut start = on_hidden(command, &by_path.args, shells, profiles)?;
    start.shell |= by_path.shell;
    start.added.args.extend(by_path.added.args);
    start.added.folders.extend(by_path.added.folders);
    start.added.profile = start.added.profile.take().or(by_path.added.profile);
    Ok((path, start))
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
    (n > 0 && n < path.len()).then(|| String::from_utf16_lossy(&path[..n])).or_else(|| bare.then(|| registered(command)).flatten())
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
        assert!(on_hidden_as(r"C:\Windows\System32\cmd.exe", &[], false).is_err());
    }

    /// What `launch` judges is also the program a name is found as (App Paths may register any name for any program).
    #[test]
    fn the_program_a_name_is_found_as_is_judged_too() {
        fn j(name: &str, shells: bool, found: impl Fn(&str) -> Option<String>) -> Result<(String, bool), String> {
            super::judged_as(name, &[], shells, std::path::Path::new(HOME), found).map(|(path, start)| (path, start.shell))
        }
        let (cmd, notepad) = (r"C:\Windows\System32\cmd.exe", r"C:\Windows\System32\notepad.exe");
        let as_ = |path: &'static str| move |_: &str| Some(path.to_string());
        // A name that is no shell, registered for cmd: refused while shells are not allowed, a shell once they are.
        assert!(j("term", false, as_(cmd)).unwrap_err().contains("DOPPEL_ALLOW_SHELL=1"));
        assert_eq!(j("term", true, as_(cmd)), Ok((cmd.to_string(), true)));
        // ... registered for Notepad: refused.
        assert!(j("editor-alias", true, as_(notepad)).unwrap_err().contains("notepad is not started"));
        // A name refused by itself is refused before anything is looked for; nothing found is said so.
        assert!(j("cmd", false, |_: &str| None).unwrap_err().contains("DOPPEL_ALLOW_SHELL=1"));
        assert_eq!(j("nothing-here", true, |_: &str| None), Err("nothing-here: program not found".to_string()));
    }

    /// The session's folder for profiles in these tests (nothing is made there: judging makes nothing).
    const HOME: &str = r"C:\s\hidden\profiles";

    /// `on_hidden` as it judges a program once the user allowed shells: the other tests are about what is judged then.
    /// Whether it is a shell; what it adds is in `on_hidden_adds`.
    fn on_hidden(command: &str, args: &[String]) -> Result<bool, String> {
        super::on_hidden(command, args, true, std::path::Path::new(HOME)).map(|s| s.shell)
    }

    /// `on_hidden` with `shells` as given: whether it is a shell.
    fn on_hidden_as(command: &str, args: &[String], shells: bool) -> Result<bool, String> {
        super::on_hidden(command, args, shells, std::path::Path::new(HOME)).map(|s| s.shell)
    }

    /// The arguments `on_hidden` adds in front for a program (none: as it was asked).
    fn on_hidden_adds(command: &str, args: &[String]) -> Result<Vec<String>, String> {
        super::on_hidden(command, args, true, std::path::Path::new(HOME)).map(|s| {
            assert_eq!(s.args, s.added.args.iter().chain(args).cloned().collect::<Vec<_>>(), "added in front, the rest as given");
            s.added.args
        })
    }

    #[test]
    fn programs_that_run_commands_are_refused_on_the_hidden_desktop_unless_the_user_allowed_them() {
        let args = s(&["/c", "echo hi"]);
        for command in ["cmd", "CMD.EXE", r"C:\Windows\System32\cmd.exe", "cmd.exe.", "powershell", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            "pwsh.exe", r"C:\Program Files\PowerShell\7\pwsh.exe", "powershell_ise", "conhost.exe", "wt", "wsl.exe", "bash", r"C:\Program Files\Git\bin\sh.exe",
            "wscript", "cscript.exe", "mshta",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.21.0.0_x64\WindowsTerminal.exe", "OpenConsole.exe", r"C:\Program Files\Git\git-bash.exe",
            // Batch files: Windows runs them with cmd.
            r"C:\work\run.bat", "build.CMD", "x.bat.", r#""C:\work\a b\run.cmd""#]
        {
            let e = on_hidden_as(command, &args, false).unwrap_err();
            assert!(e.contains("DOPPEL_ALLOW_SHELL=1") && e.contains("your own tools") && e.contains("Sandbox"), "{command}: {e}");
            // Allowed by the user: judged as before.
            assert!(on_hidden_as(command, &args, true).is_ok(), "{command}");
        }
        // VS Code's command-line wrapper is a batch file too; Code.exe itself is no shell.
        assert!(on_hidden_as(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\bin\code.cmd", &[], false).unwrap_err().contains("DOPPEL_ALLOW_SHELL"));
        let code = s(&[r"--user-data-dir=C:\t\p", r"--extensions-dir=C:\t\e"]);
        assert_eq!(on_hidden_as(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe", &code, false), Ok(false));
        // Notepad keeps its own reason, shells allowed or not.
        assert!(on_hidden_as("cmd", &s(&["/c", "notepad"]), false).unwrap_err().contains("user's own tabs"));
        assert!(on_hidden_as("notepad", &[], false).unwrap_err().contains("user's own tabs"));
        // Judged by name: other programs, those with a shell's name in theirs, and (known) other interpreters start.
        for command in ["mspaint", "cmdkey.exe", "bashful.exe", "shell.exe", "wtf", "python.exe", "node", r"C:\tools\cmd\app.exe", "run.bat.exe"] {
            assert_eq!(on_hidden_as(command, &args, false), Ok(false), "{command}");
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
    fn a_one_instance_program_gets_a_profile_folder_of_the_sessions_own_on_the_hidden_desktop() {
        let home = |name: &str| format!(r"{HOME}\{name}");
        // Without one, under any spelling or folder: a folder of the session's, named after the program, in front.
        for (command, name) in [("msedge", "msedge"), ("MSEDGE.EXE", "msedge"), (r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", "msedge"),
            ("chrome", "chrome"), ("brave.exe", "brave"), ("Cursor", "cursor")]
        {
            let added = on_hidden_adds(command, &s(&["https://example.com"])).unwrap();
            assert_eq!(added[0], format!("--user-data-dir={}", home(name)), "{command}");
        }
        // Edge also gets --inprivate, VS Code also an --extensions-dir; Firefox -profile and its folder.
        assert_eq!(on_hidden_adds("msedge", &s(&["about:blank"])), Ok(vec![format!("--user-data-dir={}", home("msedge")), "--inprivate".into()]));
        assert_eq!(on_hidden_adds("Code.exe", &s(&["a.txt"])), Ok(vec![format!("--user-data-dir={}", home("code")), format!("--extensions-dir={}", home("code extensions"))]));
        assert_eq!(on_hidden_adds("firefox", &[]), Ok(vec!["-profile".into(), home("firefox")]));
        let made = super::on_hidden("code", &[], true, std::path::Path::new(HOME)).unwrap().added;
        assert_eq!(made.folders, [home("code"), home("code extensions")].map(std::path::PathBuf::from), "the folders to make before it starts");
        assert_eq!(made.profile, Some(std::path::PathBuf::from(home("code"))), "the one signed in to");
        // Its own profile folder given: the extensions folder is no profile.
        let given = super::on_hidden("code", &s(&[r"--user-data-dir=C:\t\p"]), true, std::path::Path::new(HOME)).unwrap().added;
        assert_eq!((given.folders.len(), given.profile), (1, None));
        // What is given in the one spelling taken is kept, and only what is missing is added.
        assert_eq!(on_hidden_adds("msedge", &s(&["--inprivate", r"--user-data-dir=C:\t\p", "about:blank"])), Ok(vec![]));
        assert_eq!(on_hidden_adds("msedge", &s(&[r"--user-data-dir=C:\t\p"])), Ok(s(&["--inprivate"])));
        assert_eq!(on_hidden_adds("msedge", &s(&["--inprivate"])), Ok(vec![format!("--user-data-dir={}", home("msedge"))]));
        assert_eq!(on_hidden_adds("code", &s(&[r"--user-data-dir=C:\t\p"])), Ok(vec![format!("--extensions-dir={}", home("code extensions"))]));
        assert_eq!(on_hidden_adds("chrome.exe", &s(&[r"--user-data-dir=C:\t\p q"])), Ok(vec![]));
        assert_eq!(on_hidden_adds("Cursor.exe", &s(&[r"--user-data-dir=C:\t\p"])), Ok(vec![]));
        assert_eq!(on_hidden_adds("firefox.exe", &s(&["-profile", r"C:\t\p", "-private-window"])), Ok(vec![]));
        assert_eq!(on_hidden_adds("firefox", &s(&["--", "-profile", r"C:\t\p"])), Ok(vec![]));
        // --inprivate in another spelling or after a blank: the one Edge is sure to take is added.
        assert_eq!(on_hidden_adds("msedge", &s(&[r"--user-data-dir=C:\t\p", "--InPrivate"])), Ok(s(&["--inprivate"])));
        assert_eq!(on_hidden_adds("msedge", &s(&[r"--user-data-dir=C:\t\p", " --inprivate"])), Ok(s(&["--inprivate"])));
        // After a lone `--` nothing is a switch (Chromium, VS Code): what is only there is added in front.
        assert_eq!(on_hidden_adds("chrome", &s(&["--", r"--user-data-dir=C:\t\p"])), Ok(vec![format!("--user-data-dir={}", home("chrome"))]));
        assert_eq!(on_hidden_adds("msedge", &s(&[r"--user-data-dir=C:\t\p", "--", "--inprivate"])), Ok(s(&["--inprivate"])));
        assert_eq!(on_hidden_adds("chrome", &s(&[r"--user-data-dir=C:\t\p", "--", "--user-data-dir="])), Ok(vec![]), "after -- is data");
        // A quote before the dashes makes no switch (the program gets it in the argument); blanks around it do:
        // Chromium trims them before it reads a switch, so one given so is in another spelling (refused), and ` -- `
        // is a lone `--`.
        assert!(on_hidden("chrome", &s(&[r" --user-data-dir=C:\t\p"])).is_err());
        assert_eq!(on_hidden_adds("chrome", &s(&[" -- ", r"--user-data-dir=C:\t\p"])), Ok(vec![format!("--user-data-dir={}", home("chrome"))]));
        assert_eq!(on_hidden_adds("chrome", &s(&[r#""--user-data-dir=C:\t\p""#])).map(|a| a.len()), Ok(1));
        // Given in a spelling programs differ on, empty or with a quote: refused, saying to leave it out or give it so.
        for args in [&[r"-user-data-dir=C:\t\p"][..], &[r"--User-Data-Dir=C:\t\p"], &[r#"--user-data-dir="C:\t\p q""#], &["--user-data-dir="], &["--user-data-dir"],
            &[r#"--user-data-dir="   ""#]]
        {
            let e = on_hidden("chrome", &s(args)).unwrap_err();
            assert!(e.contains("\"--user-data-dir=<folder>\"") && e.contains("Leave it out"), "{args:?}: {e}");
        }
        assert!(on_hidden("code", &s(&[r"--User-Data-Dir=C:\t\p", r"--extensions-dir=C:\t\e"])).unwrap_err().contains("--user-data-dir"));
        assert!(on_hidden("code", &s(&[r"--user-data-dir=C:\t\p", "--extensions-dir"])).unwrap_err().contains("--extensions-dir"));
        // Another spelling of the same switch beside the right one, or the right one twice (first or last may count;
        // VS Code fails to start on two).
        for extra in ["--user-data-dir", "-user-data-dir=", "--USER-DATA-DIR=", r"/user-data-dir=C:\t\q", r"--user-data-dir=C:\t\b"] {
            assert!(on_hidden("chrome", &s(&[r"--user-data-dir=C:\t\p", extra])).is_err(), "{extra}");
            assert!(on_hidden("chrome", &s(&[extra, r"--user-data-dir=C:\t\p"])).is_err(), "{extra}");
        }
        // Firefox: the folder is the next argument; `-profile=` and a lone `-profile` are no folder. A lone `--` ends
        // nothing for it (Mozilla's CheckArg reads every argument): a profile after it is one, and a second one is two.
        for bad in [&[r"-profile=C:\t\p"][..], &["-profile"], &["-profile", ""], &["-profile", "-private-window"], &["-profile", "-profile", r"C:\t\p"],
            &["-profile", "", "-profile", r"C:\t\p"], &["-profile", "/private-window"], &["/profile", r"C:\t\p"], &["-profile", r"C:\t\a", "-profile", r"C:\t\b"],
            &["-profile", r"C:\t\a", "--", "-profile", r"C:\t\b"]]
        {
            let e = on_hidden("firefox", &s(bad)).unwrap_err();
            assert!(e.contains("\"-profile\", \"<folder>\"") && e.contains("as these two arguments") && !e.contains("lone --"), "{bad:?}: {e}");
        }
        assert!(on_hidden("chrome", &s(&["--user-data-dir="])).unwrap_err().contains("as one argument before any lone --"));
        // Windows' form for a link (-osint -url <url>) takes no -profile: Firefox would end at once, so it is refused,
        // also with a -profile given.
        for osint in [&["-osint", "-url", "https://example.com"][..], &["-profile", r"C:\t\p", "-osint", "-url", "https://example.com"], &["/OSINT", "-url", "x"]] {
            assert!(on_hidden("firefox", &s(osint)).unwrap_err().contains("Give the address alone"), "{osint:?}");
        }
        assert_eq!(on_hidden_adds("firefox", &s(&["https://example.com"])), Ok(vec!["-profile".into(), home("firefox")]));
        // VS Code Insiders' command-line wrapper.
        let insiders = on_hidden_adds(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code Insiders\bin\code-insiders.cmd", &[]).unwrap();
        assert_eq!(insiders[0], format!("--user-data-dir={}", home("code-insiders")));
        // ... and its program: the same folder.
        let program = on_hidden_adds(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code Insiders\Code - Insiders.exe", &[]).unwrap();
        assert_eq!(program[..2], insiders[..2]);
        // Other programs are not judged, nor a shell's argument.
        assert_eq!(on_hidden_adds("mspaint", &[]), Ok(vec![]));
        assert_eq!(on_hidden_adds("chromedriver", &[]), Ok(vec![]));
        assert_eq!(on_hidden_adds("cmd", &s(&["/c", "start", "msedge"])), Ok(vec![]));
    }

    /// The name and the path found for it are both judged: what the name got is not added a second time.
    #[test]
    fn a_profile_folder_is_added_once_for_a_name_and_the_program_found_for_it() {
        // Edge comes with Windows 10 and 11, registered under App Paths; a Windows without it has nothing to judge.
        if super::found("msedge").is_none() {
            eprintln!("no msedge here: nothing to judge");
            return;
        }
        let (path, start) = super::judged("msedge", &s(&["about:blank"]), true, std::path::Path::new(HOME)).unwrap();
        assert!(path.to_ascii_lowercase().ends_with(r"\msedge.exe"), "{path}");
        let folder = format!(r"--user-data-dir={HOME}\msedge");
        assert_eq!(start.args, s(&[&folder, "--inprivate", "about:blank"]));
        assert_eq!(start.added.args, s(&[&folder, "--inprivate"]));
        assert_eq!(start.added.folders.len(), 1);
    }
}
