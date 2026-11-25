//! Whose turn it is on the agent desktop: the agent's, a person's the agent asked for, or a person's who took
//! control at a viewer. While it is not the agent's, its requests are refused (the person may be typing a password),
//! and when it is the agent's again it is told what happened. Only the agent's own hand_off and a viewer's hold /
//! release change the state; nothing on the desktop does.

use doppel_proto::Action;

/// A viewer in control says so at least once a second; this long without and it is taken for gone.
pub const LAPSE_MS: u64 = 5000;

#[derive(Default)]
pub struct Turns {
    /// The agent's request for the person: the reason, and since when (Unix ms).
    asked: Option<(String, u64)>,
    /// A viewer in control: since when, and when it last said so.
    person: Option<(u64, u64)>,
    /// For the agent now that it may act again; kept until one of its actions ran.
    note: Option<String>,
}

/// How a person's turn ended.
#[derive(Debug, PartialEq)]
pub struct Back {
    /// How long a viewer was in control; None: the person answered the request without taking control.
    pub held_ms: Option<u64>,
    /// What the agent had asked for, and how long ago.
    pub asked: Option<(String, u64)>,
    /// The viewer went away instead of handing back.
    pub lapsed: bool,
    /// The agent's request is still open (a viewer that went away does not answer it).
    pub waiting: bool,
}

impl Turns {
    /// The agent asks for the person. Asking again keeps the first time.
    pub fn ask(&mut self, reason: &str, now: u64) {
        let since = self.asked.as_ref().map_or(now, |a| a.1);
        self.asked = Some((reason.to_string(), since));
    }

    /// The agent takes its request back; false when there was none.
    pub fn cancel(&mut self) -> bool {
        self.asked.take().is_some()
    }

    /// A viewer says its person is in control. True when that starts now.
    pub fn hold(&mut self, now: u64) -> bool {
        let start = self.person.is_none();
        self.person = Some((self.person.map_or(now, |p| p.0), now));
        start
    }

    /// The person hands back from a viewer: ends their control and answers the agent's request. None when it was
    /// the agent's turn already.
    pub fn release(&mut self, now: u64) -> Option<Back> {
        let held_ms = self.person.take().map(|p| now.saturating_sub(p.0));
        let asked = self.asked.take().map(|(r, t)| (r, now.saturating_sub(t)));
        (held_ms.is_some() || asked.is_some()).then_some(Back { held_ms, asked, lapsed: false, waiting: false })
    }

    /// A viewer in control that has not said so for LAPSE_MS is gone: its control ends, a request stays open.
    pub fn tick(&mut self, now: u64) -> Option<Back> {
        let (since, heard) = self.person?;
        if now.saturating_sub(heard) < LAPSE_MS {
            return None;
        }
        self.person = None;
        let asked = self.asked.clone().map(|(r, t)| (r, now.saturating_sub(t)));
        Some(Back { held_ms: Some(heard.saturating_sub(since)), waiting: asked.is_some(), asked, lapsed: true })
    }

    /// Why a request of the agent's is refused now; None: it is the agent's turn.
    pub fn refusal(&self, now: u64) -> Option<String> {
        let secs = |t: u64| now.saturating_sub(t) / 1000;
        if let Some((since, _)) = self.person {
            return Some(format!(
                "the person has control of the agent desktop (for {} s); nothing was done and nothing can be read meanwhile. \
                 Wait for them to hand it back: hand_off with wait_s waits",
                secs(since)
            ));
        }
        let (reason, since) = self.asked.as_ref()?;
        Some(format!(
            "waiting for the person (asked {} s ago: {reason}); nothing was done and nothing can be read meanwhile. \
             hand_off with wait_s waits for them, hand_off cancel=true takes the request back",
            secs(*since)
        ))
    }

    pub fn set_note(&mut self, note: String) {
        self.note = Some(note);
    }

    /// What the agent is told with each reply until one of its actions ran.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// An action of the agent's ran: it has had the note.
    pub fn acted(&mut self) {
        self.note = None;
    }

    /// The state, for the tray and the viewers (None: the agent's turn).
    pub fn info(&self) -> Option<doppel_proto::Hold> {
        let reason = self.asked.as_ref().map(|a| a.0.clone());
        match (self.person, &self.asked) {
            (Some((since, _)), _) => Some(doppel_proto::Hold { person: true, reason, since_ms: since }),
            (None, Some((_, since))) => Some(doppel_proto::Hold { person: false, reason, since_ms: *since }),
            (None, None) => None,
        }
    }
}

/// Whether a request does something on the desktop (the note for the agent is kept until one of these ran).
pub fn acts(a: &Action) -> bool {
    matches!(
        a,
        Action::Click { .. }
            | Action::ClickRef { .. }
            | Action::Drag { .. }
            | Action::TypeText { .. }
            | Action::Key { .. }
            | Action::Scroll { .. }
            | Action::SetValue { .. }
            | Action::Launch { .. }
            | Action::Window { .. }
            | Action::ClipboardSet { .. }
    )
}

/// The note for the agent when a person's turn ended and it may act again. One phrase, no full stop (the host
/// joins notes into one sentence).
pub fn note(back: &Back, changes: &[String]) -> String {
    let secs = |ms: u64| ms / 1000;
    let asked = back.asked.as_ref().map(|(r, _)| format!(" (you asked: {r})")).unwrap_or_default();
    let mut out = match (back.held_ms, back.lapsed) {
        (Some(ms), false) => format!("the person had control of the agent desktop for {} s{asked} and handed it back", secs(ms)),
        (Some(ms), true) => {
            format!("the person had control of the agent desktop for {} s{asked}; their viewer went away without handing back", secs(ms))
        }
        (None, _) => {
            let waited = back.asked.as_ref().map_or(0, |a| secs(a.1));
            format!("the person answered your request{asked} after {waited} s without taking control")
        }
    };
    if !changes.is_empty() {
        out.push_str(&format!("; meanwhile: {}", changes.join(", ")));
    }
    if back.held_ms.is_some() {
        out.push_str("; refs from before are void");
    }
    out.push_str("; look again before acting, and leave what they did as it is");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_refuses_until_the_person_hands_back() {
        let mut t = Turns::default();
        assert!(t.refusal(0).is_none() && t.info().is_none());
        t.ask("sign in to the mail account", 10_000);
        let why = t.refusal(52_000).unwrap();
        assert!(why.starts_with("waiting for the person (asked 42 s ago: sign in to the mail account)"), "{why}");
        assert_eq!(t.info(), Some(doppel_proto::Hold { person: false, reason: Some("sign in to the mail account".into()), since_ms: 10_000 }));
        // Asking again keeps the first time, with the new words.
        t.ask("sign in, then come back", 30_000);
        assert!(t.refusal(52_000).unwrap().contains("asked 42 s ago: sign in, then come back"));
        // Done without taking control answers it.
        let back = t.release(70_000).unwrap();
        assert_eq!(back, Back { held_ms: None, asked: Some(("sign in, then come back".into(), 60_000)), lapsed: false, waiting: false });
        assert!(t.refusal(70_000).is_none() && t.info().is_none());
        assert_eq!(
            note(&back, &[]),
            "the person answered your request (you asked: sign in, then come back) after 60 s without taking control; \
             look again before acting, and leave what they did as it is"
        );
    }

    #[test]
    fn a_person_in_control_refuses_the_agent_and_hands_back() {
        let mut t = Turns::default();
        t.ask("solve the robot check", 0);
        assert!(t.hold(5_000), "control starts");
        assert!(!t.hold(6_000) && !t.hold(7_000), "the same control goes on");
        let why = t.refusal(9_000).unwrap();
        assert!(why.starts_with("the person has control of the agent desktop (for 4 s)"), "{why}");
        assert_eq!(t.info(), Some(doppel_proto::Hold { person: true, reason: Some("solve the robot check".into()), since_ms: 5_000 }));
        assert!(t.tick(9_000).is_none(), "heard 2 s ago");
        let back = t.release(47_000).unwrap();
        assert_eq!(back, Back { held_ms: Some(42_000), asked: Some(("solve the robot check".into(), 47_000)), lapsed: false, waiting: false });
        assert!(t.refusal(47_000).is_none());
        assert_eq!(
            note(&back, &["closed \"Sign in\"".into(), "front: \"Inbox\"".into()]),
            "the person had control of the agent desktop for 42 s (you asked: solve the robot check) and handed it back; \
             meanwhile: closed \"Sign in\", front: \"Inbox\"; refs from before are void; look again before acting, and leave \
             what they did as it is"
        );
        // Nothing to release now.
        assert!(t.release(48_000).is_none());
    }

    #[test]
    fn a_viewer_that_goes_away_ends_control_but_does_not_answer_a_request() {
        // Unasked: the agent may act again, and is told how it ended.
        let mut t = Turns::default();
        t.hold(1_000);
        t.hold(2_000);
        assert!(t.tick(2_000 + LAPSE_MS - 1).is_none());
        let back = t.tick(2_000 + LAPSE_MS).unwrap();
        assert_eq!(back, Back { held_ms: Some(1_000), asked: None, lapsed: true, waiting: false });
        assert!(t.refusal(9_000).is_none());
        assert!(note(&back, &[]).contains("their viewer went away without handing back; refs from before are void"));
        // Asked: back to waiting.
        let mut t = Turns::default();
        t.ask("sign in", 0);
        t.hold(1_000);
        let back = t.tick(1_000 + LAPSE_MS).unwrap();
        assert!(back.lapsed && back.waiting);
        assert!(t.refusal(10_000).unwrap().starts_with("waiting for the person (asked 10 s ago: sign in)"));
        assert_eq!(t.info().map(|h| h.person), Some(false));
    }

    #[test]
    fn cancel_takes_the_request_back_but_not_a_persons_control() {
        let mut t = Turns::default();
        assert!(!t.cancel());
        t.ask("sign in", 0);
        assert!(t.cancel() && t.refusal(1).is_none());
        t.ask("sign in", 0);
        t.hold(1_000);
        assert!(t.cancel());
        assert!(t.refusal(2_000).unwrap().starts_with("the person has control"));
        assert_eq!(t.info(), Some(doppel_proto::Hold { person: true, reason: None, since_ms: 1_000 }));
    }

    #[test]
    fn the_note_stays_until_an_action_ran() {
        let mut t = Turns::default();
        t.hold(0);
        let back = t.release(3_000).unwrap();
        t.set_note(note(&back, &[]));
        assert!(t.note().is_some());
        assert!(t.note().is_some(), "reading it does not use it up");
        t.acted();
        assert!(t.note().is_none());
        // Asking again or a new turn of the person's does not use it up either (nothing is answered meanwhile, and
        // the next hand-back brings a new one).
        t.set_note("first".into());
        t.ask("again", 10_000);
        t.hold(11_000);
        assert_eq!(t.note(), Some("first"));
        let back = t.release(12_000).unwrap();
        t.set_note(note(&back, &[]));
        assert!(t.note().unwrap().starts_with("the person had control of the agent desktop for 1 s (you asked: again)"));
    }

    #[test]
    fn which_requests_act() {
        assert!(acts(&Action::Key { keys: "enter".into() }) && acts(&Action::ClipboardSet { text: "x".into(), append: false }));
        assert!(!acts(&Action::ListWindows) && !acts(&Action::ClipboardGet) && !acts(&Action::Ping));
    }
}
