//! Windows Sandbox backend (Pro / Enterprise / Education). Writes a .wsb that maps two folders and starts
//! `doppel-guest.exe` at logon, then talks to it through the mailbox described in `doppel-proto`.
//! Only one Windows Sandbox can run on a PC at a time.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use doppel_proto::{Action, INBOX_NAME, READY_NAME, Request, Response, empty_inbox, encode_inbox, response_name};

const SANDBOX_PROCESSES: [&str; 4] =
    ["WindowsSandboxRemoteSession.exe", "WindowsSandboxServer.exe", "WindowsSandbox.exe", "WindowsSandboxClient.exe"];
const BOOT_TIMEOUT: Duration = Duration::from_secs(240);

pub struct Options {
    pub network: bool,
    pub memory_mb: u32,
}

pub struct Sandbox {
    mailbox: PathBuf,
    seq: u64,
    pub boot: Duration,
}

fn exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join("WindowsSandbox.exe")
}

pub fn available() -> bool {
    exe().exists()
}

/// True if any Windows Sandbox (ours or the user's) is running.
pub fn running() -> bool {
    let out = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output();
    let Ok(out) = out else { return false };
    let list = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    SANDBOX_PROCESSES.iter().any(|p| list.contains(&format!("\"{}\"", p.to_ascii_lowercase())))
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
        if running() {
            return Err("a Windows Sandbox is already running; only one can run at a time, close it first".into());
        }
        let guest = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("doppel-guest.exe");
        if !guest.exists() {
            return Err(format!("{} not found next to doppel.exe", guest.display()));
        }
        // Outside OneDrive and similar sync folders, which would fight over the mailbox.
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        let work = PathBuf::from(local).join("doppeldesk").join("sandbox");
        let (tools, mailbox) = (work.join("tools"), work.join("mailbox"));
        let _ = std::fs::remove_dir_all(&work);
        for d in [&tools, &mailbox] {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::copy(&guest, tools.join("doppel-guest.exe")).map_err(|e| e.to_string())?;
        std::fs::write(mailbox.join(INBOX_NAME), empty_inbox()).map_err(|e| e.to_string())?; // before boot, see proto
        let config = work.join("doppeldesk.wsb");
        std::fs::write(&config, wsb(&tools, &mailbox, &o)).map_err(|e| e.to_string())?;

        let t0 = Instant::now();
        Command::new(exe()).arg(&config).spawn().map_err(|e| format!("could not start Windows Sandbox: {e}"))?;
        let ready = mailbox.join(READY_NAME);
        while !ready.exists() {
            if t0.elapsed() > BOOT_TIMEOUT {
                stop();
                return Err(format!("the helper did not report ready within {} s", BOOT_TIMEOUT.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok(Sandbox { mailbox, seq: 0, boot: t0.elapsed() })
    }

    /// One request at a time (the caller holds the session lock).
    pub async fn request(&mut self, action: Action, timeout: Duration) -> Result<Response, String> {
        self.seq += 1;
        let raw = encode_inbox(&Request { seq: self.seq, action })?;
        write_in_place(&self.mailbox.join(INBOX_NAME), &raw).map_err(|e| format!("inbox: {e}"))?;
        let res = self.mailbox.join(response_name(self.seq));
        let t0 = Instant::now();
        loop {
            if let Ok(text) = std::fs::read_to_string(&res) {
                let _ = std::fs::remove_file(&res);
                let r: Response = serde_json::from_str(&text).map_err(|e| format!("bad reply: {e}"))?;
                return if r.ok { Ok(r) } else { Err(r.error.unwrap_or_else(|| "guest error".into())) };
            }
            if t0.elapsed() > timeout {
                return Err(format!("no reply from the sandbox within {} s", timeout.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub fn take_file(&self, name: &str) -> Result<Vec<u8>, String> {
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(format!("unexpected file name from guest: {name}"));
        }
        let path = self.mailbox.join(name);
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&path);
        Ok(bytes)
    }
}

/// Overwrite the existing file from offset 0 without truncating or replacing it (see doppel-proto).
fn write_in_place(path: &Path, raw: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(raw)?;
    f.sync_all()
}

/// Close every Windows Sandbox process. There is no API for one instance, and only one can run anyway.
pub fn stop() {
    for p in SANDBOX_PROCESSES {
        let _ = Command::new("taskkill").args(["/F", "/IM", p]).output();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsb_escapes_paths_and_sets_network() {
        let o = Options { network: false, memory_mb: 2048 };
        let x = wsb(Path::new(r"C:\Users\A&B\tools"), Path::new(r"C:\m"), &o);
        assert!(x.contains(r"<HostFolder>C:\Users\A&amp;B\tools</HostFolder>"));
        assert!(x.contains("<Networking>Disable</Networking>") && x.contains("<MemoryInMB>2048</MemoryInMB>"));
        assert!(!x.contains("A&B"));
    }
}
