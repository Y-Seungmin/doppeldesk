//! Windows Sandbox backend (Pro / Enterprise / Education). Writes a .wsb that maps two folders and starts
//! the guest at logon (this exe, copied as `doppel-guest.exe`), then talks to it through the mailbox described in
//! `doppel-proto`.
//! Only one Windows Sandbox can run on a PC at a time.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use doppel_proto::READY_NAME;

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
    /// taskkill already sent: a retried session_stop only checks again, so it cannot close a Sandbox the user opened
    /// in the meantime.
    pub killed: bool,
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

impl Sandbox {
    pub async fn start(o: Options) -> Result<Self, String> {
        if !available() {
            return Err("Windows Sandbox is not enabled (Pro/Enterprise/Education: Windows Features > Windows Sandbox)".into());
        }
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
                let _ = stop();
                return Err(format!("the helper did not report ready within {} s", BOOT_TIMEOUT.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok(Sandbox { mailbox, boot: t0.elapsed(), killed: false })
    }
}

/// Close every Windows Sandbox process. There is no API for one instance, and only one can run anyway.
pub fn stop() -> Result<(), String> {
    kill();
    wait_gone()
}

pub fn kill() {
    for p in SANDBOX_PROCESSES {
        let _ = Command::new("taskkill").args(["/F", "/IM", p]).output(); // fails for the ones not running
    }
}

/// Err when the Sandbox's processes, or its virtual machine (which a new start would trip over), are still there.
pub fn wait_gone() -> Result<(), String> {
    let t0 = std::time::Instant::now();
    while running()? || vm_left_over()? {
        if t0.elapsed() > Duration::from_secs(30) {
            return Err("Windows Sandbox (or its virtual machine) is still running; close its window or wait a minute, \
                        then call session_stop again"
                .into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    // The server pid beside the mailbox, once the Sandbox is gone (a failed stop keeps the session listed): a guest
    // started by hand afterwards must not count as this server's session.
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let _ = std::fs::remove_file(PathBuf::from(local).join("doppeldesk").join("sandbox").join(doppel_proto::SERVER_PID_NAME));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_image_names_in_tasklist_csv() {
        let csv = concat!("\"vmmemWindowsSandbox\",\"6336\",\"Services\"\r\n", "\"doppel.exe\",\"24600\"\r\n");
        assert!(listed(csv, &[SANDBOX_VM]));
        assert!(!listed(csv, &SANDBOX_PROCESSES));
        assert!(!listed("\"vmmemWindowsSandboxX\",\"1\"", &[SANDBOX_VM]));
    }

    use super::*;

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
