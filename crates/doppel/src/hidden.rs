//! Hidden-desktop backend (Windows Home, or any edition without Windows Sandbox). Creates a second desktop on the
//! user's window station with CreateDesktop and starts `doppel-guest.exe --hidden` on it. Nothing shows on the
//! user's screen and the guest never touches the real mouse or keyboard, but this is not a security boundary:
//! programs there run as the user, with the user's files and network.
//!
//! The guest and everything it starts sit in a job object that kills them all when its last handle closes, so a
//! crashed or killed doppel.exe leaves nothing behind on the hidden desktop.

use std::time::{Duration, Instant};

use doppel_proto::READY_NAME;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, HDESK};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, GetExitCodeProcess, OpenProcess, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread, STARTUPINFOW, TerminateProcess,
};
use windows::core::{HSTRING, PWSTR};

use crate::mailbox::Mailbox;

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const GENERIC_ALL: u32 = 0x1000_0000;

pub struct Hidden {
    pub mailbox: Mailbox,
    pub boot: Duration,
    job: HANDLE,
    desktop: HDESK,
}

// The handles are only used from behind the session lock.
unsafe impl Send for Hidden {}

impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.job, 0);
            let _ = CloseHandle(self.job);
            // Windows destroys the desktop once its last handle is closed and no thread uses it any more.
            let _ = CloseDesktop(self.desktop);
        }
        if let Some(session_dir) = self.mailbox.dir().parent() {
            // The guest may still hold a file for a moment after being killed.
            for _ in 0..10 {
                if std::fs::remove_dir_all(session_dir).is_ok() || !session_dir.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

impl Hidden {
    pub async fn start() -> Result<Self, String> {
        let guest = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("doppel-guest.exe");
        if !guest.exists() {
            return Err(format!("{} not found next to doppel.exe", guest.display()));
        }
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        // One folder per server process (several clients may each run one), named by its pid.
        let all = std::path::PathBuf::from(local).join("doppeldesk").join("hidden");
        remove_stale(&all);
        let mailbox = Mailbox::create(all.join(std::process::id().to_string()).join("mailbox"))?;
        // Unique per server process, so two clients each get their own desktop.
        let name = format!("doppeldesk-{}", std::process::id());

        let t0 = Instant::now();
        let (desktop, job) = unsafe {
            let desktop = CreateDesktopW(&HSTRING::from(&name), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL, None)
                .map_err(|e| format!("CreateDesktop: {e}"))?;
            let job = match kill_on_close_job() {
                Ok(j) => j,
                Err(e) => {
                    let _ = CloseDesktop(desktop);
                    return Err(e);
                }
            };
            (desktop, job)
        };
        // From here Drop cleans up whatever happens.
        let mut me = Hidden { mailbox, boot: Duration::ZERO, job, desktop };
        unsafe { me.spawn_guest(&guest, &name)? };

        let ready = me.mailbox.dir().join(READY_NAME);
        while !ready.exists() {
            if t0.elapsed() > READY_TIMEOUT {
                return Err(format!("the helper did not report ready within {} s", READY_TIMEOUT.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        me.boot = t0.elapsed();
        Ok(me)
    }

    /// Start the guest suspended, put it in the job before it runs a single instruction, then let it go.
    unsafe fn spawn_guest(&self, guest: &std::path::Path, desktop: &str) -> Result<(), String> {
        let mut cmdline: Vec<u16> = format!("\"{}\" \"{}\" --hidden", guest.display(), self.mailbox.dir().display())
            .encode_utf16()
            .chain([0])
            .collect();
        let mut desk: Vec<u16> = format!("WinSta0\\{desktop}").encode_utf16().chain([0]).collect();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(desk.as_mut_ptr()), ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(None, Some(PWSTR(cmdline.as_mut_ptr())), None, None, false, CREATE_SUSPENDED, None, None, &si, &mut pi)
                .map_err(|e| format!("could not start the helper: {e}"))?;
            let assigned = AssignProcessToJobObject(self.job, pi.hProcess);
            if assigned.is_err() {
                let _ = TerminateProcess(pi.hProcess, 1);
            } else {
                ResumeThread(pi.hThread);
            }
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
            assigned.map_err(|e| format!("job object: {e}"))
        }
    }
}

/// Remove the folders of servers that are no longer running (a crash skips Drop).
fn remove_stale(all: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(all) else { return };
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if pid != std::process::id() && !process_alive(pid) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

pub(crate) fn process_alive(pid: u32) -> bool {
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == STILL_ACTIVE;
        let _ = CloseHandle(h);
        alive
    }
}

unsafe fn kill_on_close_job() -> Result<HANDLE, String> {
    unsafe {
        let job = CreateJobObjectW(None, None).map_err(|e| format!("CreateJobObject: {e}"))?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if let Err(e) = set {
            let _ = CloseHandle(job);
            return Err(format!("job object: {e}"));
        }
        Ok(job)
    }
}
