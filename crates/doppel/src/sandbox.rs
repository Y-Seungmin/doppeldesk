//! Windows Sandbox backend (Pro / Enterprise / Education). Writes a .wsb that maps two folders and starts
//! the guest at logon (this exe, copied as `doppel-guest.exe`), then talks to it through the mailbox described in
//! `doppel-proto`.
//! Only one Windows Sandbox can run on a PC at a time. doppeldesk ends only the one it started: its processes as they
//! were when it was ready, each by its pid and the time it was made (`Owned`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use doppel_proto::READY_NAME;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, FILETIME, GetLastError, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{
    CreateMutexW,
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

use crate::mailbox::Mailbox;

const SANDBOX_PROCESSES: [&str; 4] =
    ["WindowsSandboxRemoteSession.exe", "WindowsSandboxServer.exe", "WindowsSandbox.exe", "WindowsSandboxClient.exe"];
const SANDBOX_VM: &str = "vmmemWindowsSandbox";
const BOOT_TIMEOUT: Duration = Duration::from_secs(240);

pub struct Options {
    pub network: bool,
    pub memory_mb: u32,
}

pub struct Sandbox {
    pub mailbox: Mailbox,
    pub boot: Duration,
    /// Its processes already told to end: a retried session_stop only checks again.
    pub killed: bool,
    /// Its processes as they were when it was ready: only these are ended, and only while each is still the same
    /// process.
    pub owned: Vec<Owned>,
}

/// A process of the Windows Sandbox this session started: its pid, the time it was made (a pid is given again to
/// another process once this one ended; the time tells them apart), and whether it is ended at the stop (the virtual
/// machine is only waited for, as before).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owned {
    pub pid: u32,
    pub created: u64,
    pub end: bool,
}

fn exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join("WindowsSandbox.exe")
}

pub fn available() -> bool {
    exe().exists()
}

/// True if any Windows Sandbox (ours or the user's) is running; Err when that could not be checked.
pub fn running() -> Result<bool, String> {
    any_running(&SANDBOX_PROCESSES)
}

/// The Sandbox's virtual machine, which can outlive its windows (seen once after session_stop, 2026-11-06). It keeps
/// the mapped tools folder open, so a new start would fail on copying the helper with "file in use".
fn vm_left_over() -> Result<bool, String> {
    any_running(&[SANDBOX_VM])
}

fn any_running(names: &[&str]) -> Result<bool, String> {
    let out = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().map_err(|e| format!("tasklist: {e}"))?;
    if !out.status.success() {
        return Err(format!("tasklist failed ({})", out.status));
    }
    Ok(listed(&String::from_utf8_lossy(&out.stdout), names))
}

/// Whether tasklist CSV output has a row whose image name is one of `names`.
fn listed(csv: &str, names: &[&str]) -> bool {
    let list = csv.to_ascii_lowercase();
    names.iter().any(|p| list.contains(&format!("\"{}\"", p.to_ascii_lowercase())))
}

/// The rows of tasklist CSV output whose image name is one of `names`: (image name as in `names`, pid).
fn rows_of(csv: &str, names: &[&'static str]) -> Vec<(&'static str, u32)> {
    csv.lines()
        .filter_map(|line| {
            let mut fields = line.trim().trim_matches('"').split("\",\"");
            let (image, pid) = (fields.next()?, fields.next()?.parse().ok()?);
            names.iter().find(|n| n.eq_ignore_ascii_case(image)).map(|n| (*n, pid))
        })
        .collect()
}

/// When the process of `h` was made (its FILETIME as one number); None when that cannot be asked.
fn created_of(h: HANDLE) -> Option<u64> {
    let (mut created, mut x, mut y, mut z) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(h, &mut created, &mut x, &mut y, &mut z) }.ok()?;
    Some((created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64)
}

/// When process `pid` was made, while it runs; None when it ended (also while a handle still holds it), is gone, or
/// cannot be asked.
fn created(pid: u32) -> Option<u64> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }.ok()?;
    let running = unsafe { WaitForSingleObject(h, 0) } == WAIT_TIMEOUT;
    let t = created_of(h).filter(|_| running);
    let _ = unsafe { CloseHandle(h) };
    t
}

/// The Windows Sandbox processes running now, each with the time it was made; one that cannot be asked is left out
/// (what is not confirmed is never ended). Only one Sandbox runs on a PC, and `start` begins only when none runs:
/// taken while the one it started runs, these are that one's.
fn owned_now() -> Result<Vec<Owned>, String> {
    let out = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().map_err(|e| format!("tasklist: {e}"))?;
    if !out.status.success() {
        return Err(format!("tasklist failed ({})", out.status));
    }
    let names: Vec<&'static str> = SANDBOX_PROCESSES.iter().copied().chain([SANDBOX_VM]).collect();
    Ok(rows_of(&String::from_utf8_lossy(&out.stdout), &names)
        .into_iter()
        .filter_map(|(name, pid)| created(pid).map(|created| Owned { pid, created, end: name != SANDBOX_VM }))
        .collect())
}

/// Whether `o` is still the same process (its pid, made at the same time).
fn still_there(o: &Owned) -> bool {
    created(o.pid) == Some(o.created)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn wsb(tools: &Path, mailbox: &Path, o: &Options) -> String {
    let (t, m) = (xml_escape(&tools.to_string_lossy()), xml_escape(&mailbox.to_string_lossy()));
    let net = if o.network { "Default" } else { "Disable" };
    format!(
        r"<Configuration>
  <Networking>{net}</Networking>
  <MemoryInMB>{mem}</MemoryInMB>
  <ClipboardRedirection>Disable</ClipboardRedirection>
  <AudioInput>Disable</AudioInput>
  <MappedFolders>
    <MappedFolder><HostFolder>{t}</HostFolder><SandboxFolder>C:\agent\tools</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>{m}</HostFolder><SandboxFolder>C:\agent\mailbox</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <LogonCommand><Command>C:\agent\tools\doppel-guest.exe</Command></LogonCommand>
</Configuration>
",
        mem = o.memory_mb
    )
}

/// There while a Windows Sandbox is being started, from before the check that none runs until it is ready or the start
/// failed: a second doppeldesk server starting one meanwhile is refused, instead of passing the same check and clearing
/// the first one's folder. A named mutex used only for being there (made by one, found by the others), not owned:
/// its handle is closed when the start ends, from whatever thread the start ends on, and by Windows when the process
/// ends.
struct Starting(isize);

impl Starting {
    fn take() -> Result<Self, String> {
        let h = unsafe { CreateMutexW(None, false, windows::core::w!("Local\\doppeldesk-sandbox-start")) }.map_err(|e| e.to_string())?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(h) };
            return Err("another doppeldesk is starting a Windows Sandbox; only one can run at a time".into());
        }
        Ok(Starting(h.0 as isize))
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(HANDLE(self.0 as *mut core::ffi::c_void)) };
    }
}

impl Sandbox {
    pub async fn start(o: Options) -> Result<Self, String> {
        if !available() {
            return Err("Windows Sandbox is not enabled (Pro/Enterprise/Education: Windows Features > Windows Sandbox)".into());
        }
        let _starting = Starting::take()?;
        if running()? {
            return Err("a Windows Sandbox is already running; only one can run at a time, close it first".into());
        }
        if vm_left_over()? {
            return Err("an earlier Windows Sandbox is still shutting down or stuck (vmmemWindowsSandbox is running with no                         window); a new one cannot start until it exits. Wait a minute and try again; if it stays, restarting                         Windows clears it. backend \"hidden\" works meanwhile."
                .into());
        }
        // The guest is this same exe: copied under the name doppel-guest.exe, it runs as the guest (`main`), since
        // the logon command is given no arguments.
        let guest = std::env::current_exe().map_err(|e| e.to_string())?;
        // Outside OneDrive and similar sync folders, which would fight over the mailbox.
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        let work = PathBuf::from(local).join("doppeldesk").join("sandbox");
        let tools = work.join("tools");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&tools).map_err(|e| format!("{}: {e}", tools.display()))?;
        std::fs::copy(&guest, tools.join("doppel-guest.exe")).map_err(|e| e.to_string())?;
        let mailbox = Mailbox::create(work.join("mailbox"))?; // before boot, see proto
        // Beside the mailbox, not in it: the Sandbox can write its mailbox, and the tray trusts this pid.
        std::fs::write(work.join(doppel_proto::SERVER_PID_NAME), std::process::id().to_string()).map_err(|e| e.to_string())?;
        let config = work.join("doppeldesk.wsb");
        std::fs::write(&config, wsb(&tools, mailbox.dir(), &o)).map_err(|e| e.to_string())?;

        let t0 = Instant::now();
        Command::new(exe()).arg(&config).spawn().map_err(|e| format!("could not start Windows Sandbox: {e}"))?;
        let ready = mailbox.dir().join(READY_NAME);
        while !ready.exists() {
            if t0.elapsed() > BOOT_TIMEOUT {
                // Nothing is ended: the one it started may have failed, and a Sandbox that runs now may be one the
                // person opened meanwhile (only one runs at a time); they cannot be told apart. Left, and said.
                forget_pid();
                return Err(format!(
                    "the helper did not report ready within {} s; a Windows Sandbox window that is open was left as it is: close it if \
                     it is the one doppeldesk started",
                    BOOT_TIMEOUT.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let owned = owned_now().map_err(|e| {
            format!("Windows Sandbox started, but its processes could not be listed ({e}), so doppeldesk could not end it later: close its window")
        })?;
        Ok(Sandbox { mailbox, boot: t0.elapsed(), killed: false, owned })
    }
}

/// End this session's Windows Sandbox processes (`owned`, the virtual machine not), each only while it is still the
/// same process: a pid given since to another process is left alone, and so is one that cannot be opened to end it.
/// A Sandbox the user started after this one closed is never touched.
pub fn end(owned: &[Owned]) {
    for o in owned.iter().filter(|o| o.end) {
        let Ok(h) = (unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, o.pid) }) else { continue };
        if created_of(h) == Some(o.created) {
            let _ = unsafe { TerminateProcess(h, 1) };
        }
        let _ = unsafe { CloseHandle(h) };
    }
}

/// Whether the Windows Sandbox of this session still runs: one of its own processes (not the virtual machine alone,
/// which outlives its window for a while) is still the same process. False once it was closed by hand: then nobody is
/// in it, and its folder may already hold another server's Sandbox.
pub fn alive(owned: &[Owned]) -> bool {
    owned.iter().filter(|o| o.end).any(still_there)
}

/// Err when this session's Sandbox processes, or its virtual machine (which a new start would trip over), are still
/// there after 30 s.
pub fn wait_gone(owned: &[Owned]) -> Result<(), String> {
    wait_for(owned, Duration::from_secs(30))?;
    // The server pid beside the mailbox, once the Sandbox is gone (a failed stop keeps the session listed): a guest
    // started by hand afterwards must not count as this server's session.
    forget_pid();
    Ok(())
}

/// Remove the server pid beside the mailbox when it is this server's: another server that started a Sandbox since has
/// its own there.
fn forget_pid() {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        forget_pid_at(&PathBuf::from(local).join("doppeldesk").join("sandbox").join(doppel_proto::SERVER_PID_NAME));
    }
}

fn forget_pid_at(file: &Path) {
    if std::fs::read_to_string(file).is_ok_and(|s| s.trim() == std::process::id().to_string()) {
        let _ = std::fs::remove_file(file);
    }
}

/// Wait until none of `owned` is still the same process; Err after `limit`.
fn wait_for(owned: &[Owned], limit: Duration) -> Result<(), String> {
    let t0 = Instant::now();
    while owned.iter().any(still_there) {
        if t0.elapsed() > limit {
            return Err("this session's Windows Sandbox (or its virtual machine) is still running; close its window or wait a \
                        minute, then call session_stop again"
                .into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_session_whose_sandbox_is_gone_is_not_alive() {
        use super::{Owned, alive, created};
        let mut p = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        let own = Owned { pid: p.id(), created: created(p.id()).unwrap(), end: true };
        assert!(alive(&[own]));
        // The virtual machine alone does not keep it alive.
        assert!(!alive(&[Owned { end: false, ..own }]));
        p.kill().unwrap();
        p.wait().unwrap();
        assert!(!alive(&[own]));
    }

    #[test]
    fn removes_only_its_own_server_pid() {
        let dir = std::env::temp_dir().join(format!("doppel-pid-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mine, other) = (dir.join("mine"), dir.join("other"));
        std::fs::write(&mine, std::process::id().to_string()).unwrap();
        std::fs::write(&other, (std::process::id() + 1).to_string()).unwrap();
        super::forget_pid_at(&mine);
        super::forget_pid_at(&other);
        assert!(!mine.exists() && other.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_sandbox_start_at_a_time() {
        let first = super::Starting::take().unwrap();
        assert!(super::Starting::take().is_err_and(|e| e.contains("another doppeldesk is starting")));
        drop(first);
        assert!(super::Starting::take().is_ok(), "free again once the first start ended");
    }

    #[test]
    fn reads_the_sandbox_rows_of_tasklist_csv_with_their_pids() {
        let csv = concat!(
            "\"WindowsSandboxClient.exe\",\"4120\",\"Console\",\"1\",\"40,000 K\"\r\n",
            "\"vmmemWindowsSandbox\",\"6336\",\"Services\",\"0\",\"1,000 K\"\r\n",
            "\"doppel.exe\",\"24600\",\"Console\",\"1\",\"9,000 K\"\r\n",
            "\"windowssandbox.exe\",\"77\",\"Console\",\"1\",\"9 K\"\r\n",
            "\"WindowsSandboxServer.exe\",\"not a pid\",\"Console\",\"1\",\"9 K\"\r\n",
        );
        let names = [super::SANDBOX_PROCESSES[0], super::SANDBOX_PROCESSES[2], super::SANDBOX_PROCESSES[3], super::SANDBOX_VM];
        assert_eq!(
            super::rows_of(csv, &names),
            [("WindowsSandboxClient.exe", 4120), ("vmmemWindowsSandbox", 6336), ("WindowsSandbox.exe", 77)]
        );
    }

    #[test]
    fn ends_only_a_process_confirmed_as_its_own() {
        use super::{Owned, created, end, still_there, wait_for};
        use std::time::Duration;
        let spawn = || std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        // Its own: the same pid, made at the same time; ended, and waited for.
        let mut mine = spawn();
        let own = Owned { pid: mine.id(), created: created(mine.id()).unwrap(), end: true };
        end(&[own]);
        assert!(wait_for(&[own], Duration::from_secs(10)).is_ok() && !mine.wait().unwrap().success());
        // A process with that pid made at another time (the pid given again): not ended, and not waited for.
        let mut other = spawn();
        let reused = Owned { pid: other.id(), created: created(other.id()).unwrap() - 1, end: true };
        end(&[reused]);
        assert!(!still_there(&reused) && wait_for(&[reused], Duration::ZERO).is_ok());
        assert!(other.try_wait().unwrap().is_none(), "another process with that pid is left running");
        // The virtual machine is waited for, not ended.
        let vm = Owned { pid: other.id(), created: created(other.id()).unwrap(), end: false };
        end(&[vm]);
        assert!(other.try_wait().unwrap().is_none() && wait_for(&[vm], Duration::from_millis(300)).is_err());
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(wait_for(&[vm], Duration::from_secs(5)).is_ok(), "gone: nothing more to wait for");
        // One that cannot be opened to end it (the System process): left, with no error.
        end(&[Owned { pid: 4, created: 0, end: true }]);
    }

    #[test]
    fn finds_image_names_in_tasklist_csv() {
        let csv = concat!("\"vmmemWindowsSandbox\",\"6336\",\"Services\"\r\n", "\"doppel.exe\",\"24600\"\r\n");
        assert!(listed(csv, &[SANDBOX_VM]));
        assert!(!listed(csv, &SANDBOX_PROCESSES));
        assert!(!listed("\"vmmemWindowsSandboxX\",\"1\"", &[SANDBOX_VM]));
    }

    use super::*;

    #[test]
    fn sandbox_config_keeps_tools_read_only_and_the_clipboard_separate() {
        let config = wsb(Path::new(r"D:\Build"), Path::new(r"E:\Mail & Files"), &Options { network: true, memory_mb: 3072 });
        assert!(config.contains("<Networking>Default</Networking>"));
        assert!(config.contains("<ClipboardRedirection>Disable</ClipboardRedirection>"));
        assert!(config.contains(r"<Command>C:\agent\tools\doppel-guest.exe</Command>"));
        let mappings: Vec<_> = config.split("<MappedFolder>").skip(1)
            .map(|s| s.split_once("</MappedFolder>").unwrap().0).collect();
        assert_eq!(mappings.len(), 2);
        for (host, guest, read_only) in [(r"D:\Build", "tools", true), (r"E:\Mail &amp; Files", "mailbox", false)] {
            let mapping = mappings.iter().find(|s| s.contains(&format!("<HostFolder>{host}</HostFolder>"))).unwrap();
            assert!(mapping.contains(&format!(r"<SandboxFolder>C:\agent\{guest}</SandboxFolder>")));
            assert!(mapping.contains(&format!("<ReadOnly>{read_only}</ReadOnly>")));
        }
    }

    #[test]
    fn wsb_escapes_paths_and_sets_network() {
        let o = Options { network: false, memory_mb: 2048 };
        let x = wsb(Path::new(r"C:\Users\A&B\tools"), Path::new(r"C:\m"), &o);
        assert!(x.contains(r"<HostFolder>C:\Users\A&amp;B\tools</HostFolder>"));
        assert!(x.contains("<Networking>Disable</Networking>") && x.contains("<MemoryInMB>2048</MemoryInMB>"));
        assert!(!x.contains("A&B"));
        // Windows Sandbox gives the microphone to the sandbox unless told not to.
        assert!(x.contains("<AudioInput>Disable</AudioInput>"));
    }
}
