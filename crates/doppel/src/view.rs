//! `doppel view`: watch the agent desktop live inside the terminal, as Sixel pictures (Windows Terminal 1.22+ or any
//! Sixel terminal). View only; the agent keeps working through MCP meanwhile. It finds the running session through
//! the mailbox folders, beats in their `view.json` and prints each new `live.six` the guest writes (see doppel-proto).

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use doppel_proto::{LIVE_META_NAME, LIVE_NAME, Live, VIEW_NAME, View, encode_view};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetConsoleScreenBufferInfo,
    GetNumberOfConsoleInputEvents, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleMode,
};

use crate::mailbox::write_in_place;

/// Used when the terminal does not answer the cell-size query.
const FALLBACK_CELL: (u32, u32) = (10, 20);

struct Console {
    input: HANDLE,
    output: HANDLE,
    saved: (CONSOLE_MODE, CONSOLE_MODE),
}

impl Console {
    /// Raw keys as VT sequences in, VT sequences out, alternate screen, no cursor.
    fn open() -> Result<Self, String> {
        unsafe {
            let input = GetStdHandle(STD_INPUT_HANDLE).map_err(|e| e.to_string())?;
            let output = GetStdHandle(STD_OUTPUT_HANDLE).map_err(|e| e.to_string())?;
            let (mut im, mut om) = (CONSOLE_MODE(0), CONSOLE_MODE(0));
            GetConsoleMode(input, &mut im).map_err(|_| "doppel view needs a terminal (Windows Terminal 1.22 or newer)")?;
            GetConsoleMode(output, &mut om).map_err(|_| "doppel view needs a terminal (Windows Terminal 1.22 or newer)")?;
            let raw_in = (im & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
            SetConsoleMode(input, raw_in).map_err(|e| e.to_string())?;
            let _ = SetConsoleMode(output, om | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            let c = Console { input, output, saved: (im, om) };
            c.write("\x1b[?1049h\x1b[?25l\x1b[2J");
            Ok(c)
        }
    }

    fn write(&self, s: &str) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(s.as_bytes());
        let _ = out.flush();
    }

    /// Characters typed since the last call (terminal replies arrive this way too).
    fn read_chars(&self) -> String {
        let mut s = String::new();
        unsafe {
            loop {
                let mut n = 0u32;
                if GetNumberOfConsoleInputEvents(self.input, &mut n).is_err() || n == 0 {
                    return s;
                }
                let mut recs = vec![INPUT_RECORD::default(); n as usize];
                let mut got = 0u32;
                if ReadConsoleInputW(self.input, &mut recs, &mut got).is_err() {
                    return s;
                }
                let units: Vec<u16> = recs[..got as usize]
                    .iter()
                    .filter(|r| r.EventType as u32 == KEY_EVENT && r.Event.KeyEvent.bKeyDown.as_bool())
                    .map(|r| r.Event.KeyEvent.uChar.UnicodeChar)
                    .filter(|&u| u != 0)
                    .collect();
                s.push_str(&String::from_utf16_lossy(&units));
            }
        }
    }

    /// Text area in cells.
    fn size(&self) -> (u32, u32) {
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        if unsafe { GetConsoleScreenBufferInfo(self.output, &mut info) }.is_err() {
            return (80, 24);
        }
        let w = &info.srWindow;
        ((w.Right - w.Left + 1).max(10) as u32, (w.Bottom - w.Top + 1).max(4) as u32)
    }

    /// Pixel size of one cell: ask the terminal (CSI 16 t, answered as CSI 6 ; h ; w t).
    fn cell(&self) -> (u32, u32) {
        let _ = self.read_chars();
        self.write("\x1b[16t");
        let t0 = Instant::now();
        let mut reply = String::new();
        while t0.elapsed() < Duration::from_millis(500) {
            reply.push_str(&self.read_chars());
            if let Some(cell) = parse_cell_reply(&reply) {
                return cell;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        FALLBACK_CELL
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.write("\x1b[?25h\x1b[?1049l");
        unsafe {
            let _ = SetConsoleMode(self.input, self.saved.0);
            let _ = SetConsoleMode(self.output, self.saved.1);
        }
    }
}

/// "ESC [ 6 ; height ; width t" -> (width, height).
fn parse_cell_reply(s: &str) -> Option<(u32, u32)> {
    let start = s.find("\x1b[6;")? + 4;
    let end = start + s[start..].find('t')?;
    let mut it = s[start..end].split(';').map(|n| n.parse::<u32>().ok());
    let (h, w) = (it.next()??, it.next()??);
    (w > 0 && h > 0).then_some((w, h))
}

struct Source {
    name: &'static str,
    dir: PathBuf,
    frame: u64,
    seen: Option<Instant>,
}

pub fn run() -> Result<(), String> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?).join("doppeldesk");
    let mut sources: Vec<Source> = [("sandbox", "sandbox"), ("hidden desktop", "hidden")]
        .into_iter()
        .map(|(name, d)| Source { name, dir: local.join(d).join("mailbox"), frame: 0, seen: None })
        .collect();
    // A stopped session leaves its last frame behind; only frames written from now on count.
    for s in sources.iter_mut() {
        s.frame = read_live(&s.dir).map_or(0, |l| l.frame);
    }
    let con = Console::open()?;
    let cell = con.cell();
    // Unique per run, so a guest that saw an earlier viewer still notices this one.
    let mut beat = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs());
    let mut last_beat = Instant::now() - Duration::from_secs(10);
    let mut cells = (0, 0);
    let mut shown: Option<(&'static str, u64)> = None;
    let mut last_status = String::new();
    loop {
        if con.read_chars().chars().any(|c| matches!(c, 'q' | 'Q' | '\x03')) {
            return Ok(());
        }
        let size = con.size();
        if size != cells {
            cells = size;
            con.write("\x1b[2J");
            shown = None;
            last_status.clear();
            last_beat = Instant::now() - Duration::from_secs(10); // send the new size now
        }
        let (cols, rows) = cells;
        if last_beat.elapsed() >= Duration::from_secs(1) {
            last_beat = Instant::now();
            beat += 1;
            let v = View { beat, width: cols * cell.0, height: (rows - 1) * cell.1 };
            for s in &sources {
                let _ = write_in_place(&s.dir.join(VIEW_NAME), &encode_view(&v)); // only where a session made one
            }
        }
        // Show whichever session produced the newest frame.
        let mut fresh = None;
        for s in sources.iter_mut() {
            if let Some(l) = read_live(&s.dir).filter(|l| l.frame != s.frame) {
                s.frame = l.frame;
                s.seen = Some(Instant::now());
                fresh = Some((s.name, s.dir.clone(), l));
            }
        }
        if let Some((name, dir, l)) = fresh
            && let Ok(six) = std::fs::read_to_string(dir.join(LIVE_NAME))
        {
            if shown.is_some_and(|(n, _)| n != name) {
                con.write("\x1b[2J");
            }
            con.write(&format!("\x1b[H{six}"));
            shown = Some((name, l.frame));
            last_status.clear(); // a taller picture may have run over the status line
        }
        let status = match shown {
            Some((name, frame)) => {
                let quiet = sources.iter().filter_map(|s| s.seen).max().map_or(0, |t| t.elapsed().as_secs());
                let still = if quiet >= 5 { format!(", no change for {quiet} s") } else { String::new() };
                format!("doppeldesk view: {name}, frame {frame}{still}.  q: quit")
            }
            None => "doppeldesk view: waiting for a session (the agent starts one with session_start).  q: quit".into(),
        };
        let line: String = status.chars().take(cols as usize - 1).collect();
        if line != last_status {
            con.write(&format!("\x1b[{rows};1H\x1b[2K\x1b[7m{line}\x1b[0m"));
            last_status = line;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn read_live(dir: &std::path::Path) -> Option<Live> {
    serde_json::from_str(&std::fs::read_to_string(dir.join(LIVE_META_NAME)).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::parse_cell_reply;

    #[test]
    fn cell_reply() {
        assert_eq!(parse_cell_reply("\x1b[6;20;10t"), Some((10, 20)));
        assert_eq!(parse_cell_reply("junk\x1b[6;24;11tmore"), Some((11, 24)));
        assert_eq!(parse_cell_reply("\x1b[6;20"), None);
        assert_eq!(parse_cell_reply("\x1b[6;0;0t"), None);
    }
}
