//! Hidden-desktop backend (Windows Home, or any edition without Windows Sandbox). Creates a second desktop on the
//! user's window station with CreateDesktop and starts `doppel guest --hidden` on it (this same exe). Nothing shows on the
//! user's screen and the guest never touches the real mouse or keyboard, but this is not a security boundary:
//! programs there run as the user, with the user's files and network.
//!
//! The guest and everything it starts sit in a job object that kills them all when its last handle closes, so a
//! crashed or killed doppel.exe leaves nothing behind on the hidden desktop. A packaged (Store) app is run outside
//! that job by the system; when the session is stopped, such a process is ended too if it is certainly this
//! session's (`stray`).

use std::time::{Duration, Instant};

use doppel_proto::READY_NAME;
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, FILETIME, HANDLE, HWND, LPARAM, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, EnumDesktopWindows, HDESK};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, DETACHED_PROCESS, GetProcessTimes, OpenProcess, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, ResumeThread, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, EnumWindows, GetWindowThreadProcessId};
use windows::core::{BOOL, HSTRING, PWSTR};

use crate::mailbox::Mailbox;

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const GENERIC_ALL: u32 = 0x1000_0000;

pub struct Hidden {
    pub mailbox: Mailbox,
    pub boot: Duration,
    job: HANDLE,
    desktop: HDESK,
    /// When the session began, as a FILETIME number (100 ns since 1601), to tell its processes from older ones.
    since: u64,
    /// `end_strays` was called (session_stop reports what it left): not done a second time when dropped.
    strays_ended: bool,
}

/// How many hidden desktops this server has made: each gets a name of its own (`desktop_name`).
static DESKTOPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The hidden desktop's name: this server's (two clients each have their own), and never one this server used
/// before. A desktop lives on while a program that could not be ended is still on it, and CreateDesktop with its
/// name would hand that one back, old windows and all (measured 2026-11-27).
fn desktop_name(pid: u32, nth: u32) -> String {
    format!("doppeldesk-{pid}-{nth}")
}

/// Whether the process `pid`, which has a window on the hidden desktop, is ended with the session although it
/// is not in the job (a packaged app such as Paint: the system starts it outside). Only when it is certainly this
/// session's: it was created after the session began, and it has no window on the user's own desktop. A process
/// is never chosen by its name: the same app open on the user's desktop is another process and stays.
fn stray(pid: u32, me: u32, on_the_users_desktop: &[u32], created: Option<u64>, since: u64) -> bool {
    pid != me && !on_the_users_desktop.contains(&pid) && created.is_some_and(|c| c >= since)
}

unsafe extern "system" fn window_pid(h: HWND, to: LPARAM) -> BOOL {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let pids = &mut *(to.0 as *mut Vec<u32>);
        if pid != 0 && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    true.into()
}

/// A top-level window's process and those of every window inside it: a program can show itself inside another's
/// window (a child window of its own in a host's frame) and have no top-level window at all.
unsafe extern "system" fn window_pid_deep(h: HWND, to: LPARAM) -> BOOL {
    unsafe {
        let _ = window_pid(h, to);
        // What EnumChildWindows returns is not used (the documentation says so): it does not say whether it failed.
        let _ = EnumChildWindows(Some(h), Some(window_pid), to);
    }
    true.into()
}

fn filetime_now() -> u64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (unix.as_nanos() / 100) as u64 + 116_444_736_000_000_000
}

impl Hidden {
    /// End what `stray` names; the process ids it could not end come back. Called when the session stops, while
    /// the hidden desktop's windows still exist.
    ///
    /// The processes are opened first and looked at again while their handles are held: a process id can pass to
    /// another process only once the last handle to the old one is closed, so what the second look says about a
    /// number is about the process that is open here. When either desktop's windows cannot be listed whole,
    /// nothing is ended: a process missing from the user's list would look like one of the session's.
    pub fn end_strays(&mut self) -> Vec<u32> {
        self.strays_ended = true;
        let mut left = Vec::new();
        unsafe {
            let list = |desktop: Option<HDESK>| {
                let mut pids = Vec::<u32>::new();
                let to = LPARAM(&mut pids as *mut _ as isize);
                // Every window, also those inside others (EnumChildWindows works on another desktop's windows too,
                // measured 2026-11-27). This process lives on the user's desktop.
                let whole = match desktop {
                    Some(d) => EnumDesktopWindows(Some(d), Some(window_pid_deep), to).is_ok(),
                    None => EnumWindows(Some(window_pid_deep), to).is_ok(),
                };
                whole.then_some(pids)
            };
            let Some(first) = list(Some(self.desktop)) else { return left };
            let me = std::process::id();
            // None: a process that cannot be opened even to look at. It is not ended; it is named.
            let held: Vec<(u32, Option<(HANDLE, bool)>)> = first
                .into_iter()
                .filter(|pid| *pid != me)
                .map(|pid| {
                    let open = |rights| OpenProcess(rights, false, pid).ok();
                    let handle = open(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)
                        .map(|h| (h, true))
                        .or_else(|| open(PROCESS_QUERY_LIMITED_INFORMATION).map(|h| (h, false)));
                    (pid, handle)
                })
                .collect();
            let looked = list(Some(self.desktop)).zip(list(None));
            for (pid, handle) in held {
                let Some((process, may_end)) = handle else {
                    // Still there with a window on the hidden desktop and none on the user's (one that ended
                    // meanwhile is in neither list).
                    if looked.as_ref().is_some_and(|(ours, theirs)| ours.contains(&pid) && !theirs.contains(&pid)) {
                        left.push(pid);
                    }
                    continue;
                };
                if let Some((ours, theirs)) = &looked {
                    let (mut created, mut x, mut y, mut z) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                    let created = GetProcessTimes(process, &mut created, &mut x, &mut y, &mut z)
                        .ok()
                        .map(|_| (created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64);
                    if ours.contains(&pid) && stray(pid, me, theirs, created, self.since) && (!may_end || TerminateProcess(process, 0).is_err()) {
                        left.push(pid);
                    }
                }
                let _ = CloseHandle(process);
            }
        }
        left
    }
}

// The handles are only used from behind the session lock.
unsafe impl Send for Hidden {}

impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            // Before the job is ended: its processes are then still whole, and ending them here cannot fail on
            // one that is already going.
            if !self.strays_ended {
                let _ = self.end_strays();
            }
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
        // The guest is this same exe (`doppel guest`).
        let guest = std::env::current_exe().map_err(|e| e.to_string())?;
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        // One folder per server process (several clients may each run one), named by its pid.
        let all = std::path::PathBuf::from(local).join("doppeldesk").join("hidden");
        remove_stale(&all);
        let mailbox = Mailbox::create(all.join(std::process::id().to_string()).join("mailbox"))?;
        // Unique per server process, so two clients each get their own desktop.
        let name = desktop_name(std::process::id(), DESKTOPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst));

        let t0 = Instant::now();
        let since = filetime_now();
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
        let mut me = Hidden { mailbox, boot: Duration::ZERO, job, desktop, since, strays_ended: false };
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
        let mut cmdline: Vec<u16> = format!("\"{}\" guest \"{}\" --hidden", guest.display(), self.mailbox.dir().display())
            .encode_utf16()
            .chain([0])
            .collect();
        let mut desk: Vec<u16> = format!("WinSta0\\{desktop}").encode_utf16().chain([0]).collect();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(desk.as_mut_ptr()), ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            // With no console (doppel.exe is a console program): no window of one on the agent's desktop.
            CreateProcessW(None, Some(PWSTR(cmdline.as_mut_ptr())), None, None, false, CREATE_SUSPENDED | DETACHED_PROCESS, None, None, &si, &mut pi)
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

/// Not by its exit code: a process that ended with 259 would read as still running (GetExitCodeProcess's
/// documentation). A process that has ended is signalled. One this process may not open (access denied: a service's,
/// another user's) still runs: its folder is not removed (`remove_stale`); no other failure is of a running process.
pub(crate) fn process_alive(pid: u32) -> bool {
    unsafe {
        let h = match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(h) => h,
            Err(e) => return e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        };
        let alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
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

#[cfg(test)]
mod tests {
    use super::{desktop_name, process_alive, stray};

    #[test]
    fn a_desktop_name_is_never_used_twice_by_one_server() {
        assert_eq!(desktop_name(412, 0), "doppeldesk-412-0");
        assert_ne!(desktop_name(412, 0), desktop_name(412, 1));
        assert_ne!(desktop_name(41, 20), desktop_name(412, 0));
    }

    #[test]
    fn a_process_that_ended_is_not_alive_whatever_it_ended_with() {
        assert!(process_alive(std::process::id()));
        for code in ["0", "259"] {
            // The child is kept until the end: its number cannot pass to another process meanwhile.
            let mut child = std::process::Command::new("cmd.exe").args(["/c", "exit", code]).spawn().unwrap();
            assert_eq!(child.wait().unwrap().code(), code.parse().ok());
            assert!(!process_alive(child.id()), "ended with {code}");
        }
        // The System process (4): one a process that is not elevated may not open, and it runs.
        assert!(process_alive(4));
    }

    #[test]
    fn only_what_is_certainly_the_sessions_is_ended_with_it() {
        let (me, since) = (10, 1_000);
        // Started during the session, a window on the hidden desktop only: this session's.
        assert!(stray(77, me, &[5, 6], Some(1_000), since) && stray(77, me, &[], Some(2_000), since));
        // The same app on the user's desktop is a process with a window there: it stays, whenever it started.
        assert!(!stray(77, me, &[5, 77], Some(2_000), since));
        // Older than the session (it only put a window here), a start time that cannot be read, this process.
        assert!(!stray(77, me, &[], Some(999), since) && !stray(77, me, &[], None, since) && !stray(me, me, &[], Some(2_000), since));
    }
}
