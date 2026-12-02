//! Whose turn it is on the agent desktop: the agent's, a person's the agent asked for, or a person's who took
//! control at a viewer. While it is not the agent's, its requests are refused (the person may be typing a password),
//! and when it is the agent's again it is told what happened. Only the agent's own hand_off and a viewer's hold /
//! release change the state; nothing on the desktop does.

use doppel_proto::Action;

/// A viewer in control says so at least once a second; this long without and it is taken for gone. Counted only
/// over time the guest was listening (`LISTEN_GAP_MS`).
pub const LAPSE_MS: u64 = 5000;

/// The longest gap between two looks (`Turns::tick`, each right after the viewers' batches were read) that counts as
/// listening. A longer one is time the guest was busy (an agent's request, a person's batch, a slow file) and could
/// not have heard a viewer: it is not silence. The loop looks every 10-13 ms (sleep of 10 ms measured 2026-12-02:
/// median 10.6, 99th percentile 12.7, at most 18.4 ms), so 250 ms leaves room for a slow round and is still short.
pub const LISTEN_GAP_MS: u64 = 250;

#[derive(Default)]
pub struct Turns {
    /// The agent's request for the person: the reason, and since when (Unix ms).
    asked: Option<(String, u64)>,
    /// The viewer in control (its id) and when it last said so. One at a time: viewers share one input file, and
    /// two people driving one desktop would undo each other.
    holders: Vec<(u64, u64)>,
    /// Since when a viewer has been in control without a gap.
    held_since: Option<u64>,
    /// The token of the last control given: the viewer sends it back with everything it does in that control, so
    /// what it sends after the control ended (it fell silent, the agent went on) is told apart and not run.
    token: u64,
    /// session_stop is under way: no viewer is given control any more.
    closing: bool,
    /// The last look (`tick`), and the time listened since the viewer in control was last heard (gaps up to
    /// LISTEN_GAP_MS only).
    looked_at: Option<u64>,
    silent_ms: u64,
    /// What happened since it stopped being the agent's turn.
    story: Option<Story>,
    /// For the agent now that it may act again; kept until one of its actions was started.
    note: Option<String>,
    /// What that note tells, so a turn of the person's that ends before the agent had the note is added to it.
    told: Option<Back>,
}

#[derive(Default)]
struct Story {
    /// Viewers were in control for this long in all; None: never.
    held_ms: Option<u64>,
    /// What the agent asked for last, and when it first asked.
    asked: Option<(String, u64)>,
    /// The person answered the request (a release from a viewer).
    answered: bool,
    /// The last control ended because the viewer fell silent.
    lapsed: bool,
}

/// What a viewer's batch says, as far as the turn goes.
pub struct Batch {
    pub viewer: u64,
    pub token: u64,
    pub hold: bool,
    /// It carries clicks or keys.
    pub input: bool,
}

/// What an event did.
#[derive(Debug, PartialEq, Default)]
pub struct Change {
    /// The last viewer's control ended: refs from before are void.
    pub control_ended: bool,
    /// It is the agent's turn again, and this is what happened meanwhile (None: nothing to tell).
    pub back: Option<Back>,
}

/// How a turn of the person's went, told when it is the agent's again.
#[derive(Debug, PartialEq, Clone)]
pub struct Back {
    /// How long viewers were in control in all; None: the person answered the request without taking control.
    pub held_ms: Option<u64>,
    /// What the agent had asked for, and how long ago.
    pub asked: Option<(String, u64)>,
    /// The last control ended with the viewer going away, not with a hand-back.
    pub lapsed: bool,
}

impl Turns {
    fn story(&mut self) -> &mut Story {
        self.story.get_or_insert_with(Story::default)
    }

    /// The agent asks for the person. Asking again keeps the first time.
    pub fn ask(&mut self, reason: &str, now: u64) {
        self.closing = false;
        let since = self.asked.as_ref().map_or(now, |a| a.1);
        self.asked = Some((reason.to_string(), since));
        self.story().asked = Some((reason.to_string(), since));
    }

    /// The agent takes its request back.
    pub fn cancel(&mut self, now: u64) -> Change {
        self.asked = None;
        self.closing = false;
        if let Some(s) = self.story.as_mut().filter(|_| !self.holders.is_empty()) {
            s.asked = None; // taken back: a control that goes on is told later without it
        }
        self.settle(now, false)
    }

    /// A viewer's batch says `hold`. With token 0 it asks for control, given when nobody has it and the session is
    /// not being stopped; with the token of its control it goes on with it. Ok(true) when a control starts now. An
    /// error (and nothing of the batch is run) when another viewer is in control, or when the token is of a control
    /// that has ended: the agent may have acted since, so what the person typed must not land there.
    pub fn hold(&mut self, viewer: u64, token: u64, now: u64) -> Result<bool, String> {
        let current = self.token;
        if let Some(h) = self.holders.iter_mut().find(|h| h.0 == viewer) {
            // A control is kept alive only with its token. Asking again (no token) while it lasts gives nothing and
            // does not make it last longer: it ends by the lapse, and then it can be asked for anew.
            if token == 0 {
                return Err("this viewer was given control already and did not send its token; nothing was run. That control ends by itself within 5 s: take control again then".into());
            }
            if token != current {
                return Err(ENDED.into());
            }
            h.1 = now;
            self.heard(now);
            return Ok(false);
        }
        if token != 0 {
            return Err(ENDED.into());
        }
        if !self.holders.is_empty() {
            return Err("another viewer is in control of this agent desktop; nothing was run".into());
        }
        if self.closing {
            return Err("the agent is stopping this session; control was not taken".into());
        }
        self.holders.push((viewer, now));
        self.heard(now);
        self.token = now.max(self.token + 1);
        self.held_since = Some(now);
        self.story().held_ms.get_or_insert(0);
        Ok(true)
    }

    /// The viewer in control was heard at `now`: its silence starts again from there, not from the last look.
    fn heard(&mut self, now: u64) {
        self.silent_ms = 0;
        self.looked_at = Some(now);
    }

    /// The viewer in control and the token of its control (0, 0: nobody).
    pub fn holder(&self) -> (u64, u64) {
        self.holders.first().map_or((0, 0), |h| (h.0, self.token))
    }

    /// session_stop asks: when it is the agent's turn, no viewer is given control from now on (until the agent
    /// asks for the person or takes a request back), and true. False while it is the person's turn.
    pub fn close(&mut self) -> bool {
        self.closing = self.asked.is_none() && self.holders.is_empty();
        self.closing
    }

    /// Whether a viewer is in control.
    pub fn held(&self) -> bool {
        !self.holders.is_empty()
    }

    /// Whether this viewer is the one in control.
    pub fn holds(&self, viewer: u64) -> bool {
        self.holders.iter().any(|h| h.0 == viewer)
    }

    /// What a viewer's batch may do, decided before anything of it is done; an error refuses the whole batch.
    /// Input is run, and a control kept or handed back, only for the viewer in control with the token of that
    /// control: nothing else gets input onto the desktop, whatever the batch says and whoever sends it. With no
    /// token a batch can only ask for control (`hold`, given when nobody has it) or say "done" (`release`, which
    /// answers the agent's request and touches nobody's control), and carries no input.
    /// Ok(true): a control starts with this batch.
    pub fn admit(&mut self, b: &Batch, now: u64) -> Result<bool, String> {
        let owner = b.token != 0 && b.token == self.token && self.holds(b.viewer);
        if b.token != 0 && !owner {
            return Err(ENDED.into());
        }
        if b.input && !owner {
            return Err(if self.held() && !self.holds(b.viewer) {
                "another viewer is in control of this agent desktop; nothing was run".into()
            } else {
                "input is run only from the viewer in control, with the token of its control; nothing was run. Take control first".into()
            });
        }
        if b.hold {
            return self.hold(b.viewer, b.token, now);
        }
        // Any batch of the viewer in control with its token says it is there (a beat), `hold` set or not.
        if owner && let Some(h) = self.holders.iter_mut().find(|h| h.0 == b.viewer) {
            h.1 = now;
            self.heard(now);
        }
        Ok(false)
    }

    /// "Done" from a viewer that is not handing back a control: answers the agent's request, ends nobody's control.
    pub fn answer(&mut self, now: u64) -> Change {
        if self.asked.take().is_some() {
            self.story().answered = true;
        }
        self.settle(now, false)
    }

    /// The person hands back from a viewer: ends that viewer's control (nobody else's) and answers the agent's
    /// request.
    pub fn release(&mut self, viewer: u64, now: u64) -> Change {
        let held = self.holders.len();
        self.holders.retain(|h| h.0 != viewer);
        let control_ended = self.close_span(held, now, false);
        if self.asked.take().is_some() {
            self.story().answered = true;
        }
        self.settle(now, control_ended)
    }

    /// A look, right after the viewers' batches were read. Viewers in control that have not said so for LAPSE_MS of
    /// listening are gone: their control ends, a request stays open. A gap since the last look longer than
    /// LISTEN_GAP_MS was busy time and is not counted.
    pub fn tick(&mut self, now: u64) -> Change {
        let gap = self.looked_at.map_or(0, |t| now.saturating_sub(t));
        self.looked_at = Some(now);
        if self.holders.is_empty() {
            self.silent_ms = 0;
        } else if gap <= LISTEN_GAP_MS {
            self.silent_ms += gap;
        }
        let held = self.holders.len();
        let last_heard = self.holders.iter().map(|h| h.1).max().unwrap_or(now);
        if self.silent_ms >= LAPSE_MS {
            self.holders.clear();
        }
        // The control lasted until the viewer was last heard from, not until its silence was noticed.
        let control_ended = self.close_span(held, last_heard, true);
        self.settle(now, control_ended)
    }

    /// The last holder went (there were `held` before): the time in control is added up. True when that happened.
    fn close_span(&mut self, held: usize, until: u64, lapsed: bool) -> bool {
        if held == 0 || !self.holders.is_empty() {
            return false;
        }
        let since = self.held_since.take().unwrap_or(until);
        let story = self.story();
        story.held_ms = Some(story.held_ms.unwrap_or(0) + until.saturating_sub(since));
        story.lapsed = lapsed;
        true
    }

    /// When it is the agent's turn again, the story of the person's turn ends and is told.
    fn settle(&mut self, now: u64, control_ended: bool) -> Change {
        if self.asked.is_some() || !self.holders.is_empty() {
            return Change { control_ended, back: None };
        }
        let back = self.story.take().filter(|s| s.held_ms.is_some() || s.answered).map(|s| Back {
            held_ms: s.held_ms,
            asked: s.asked.map(|(r, t)| (r, now.saturating_sub(t))),
            lapsed: s.lapsed,
        });
        Change { control_ended, back }
    }

    /// Why a request of the agent's is refused now; None: it is the agent's turn.
    pub fn refusal(&self, now: u64) -> Option<String> {
        let secs = |t: u64| now.saturating_sub(t) / 1000;
        if let Some(since) = self.held_since {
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

    #[cfg(test)]
    pub fn set_note(&mut self, note: String) {
        self.note = Some(note);
    }

    /// A turn of the person's ended (`back`); `changes`: what changed on the desktop since the first turn the
    /// agent has not been told of. A note the agent has not had yet is not replaced but added to: the person may
    /// hand back, take control again and hand back before the agent's next call, and it must hear of all of it
    /// (what it asked, every control, everything that changed).
    pub fn tell(&mut self, back: Back, changes: &[String]) {
        let all = match self.told.take().filter(|_| self.note.is_some()) {
            Some(first) => Back {
                held_ms: match (first.held_ms, back.held_ms) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
                },
                asked: back.asked.or(first.asked),
                // "Done" with no control says nothing of how the control before it ended.
                lapsed: if back.held_ms.is_some() { back.lapsed } else { first.lapsed },
            },
            None => back,
        };
        self.note = Some(note(&all, changes));
        self.told = Some(all);
    }

    /// What the agent is told with each reply until one of its actions was started.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// An action of the agent's was started on the desktop: it has had the note.
    pub fn acted(&mut self) {
        self.note = None;
        self.told = None;
    }

    /// The state, for the tray and the viewers (None: the agent's turn).
    pub fn info(&self) -> Option<doppel_proto::Hold> {
        let reason = self.asked.as_ref().map(|a| a.0.clone());
        match (self.held_since, &self.asked) {
            (Some(since), _) => Some(doppel_proto::Hold { person: true, reason, since_ms: since }),
            (None, Some((_, since))) => Some(doppel_proto::Hold { person: false, reason, since_ms: *since }),
            (None, None) => None,
        }
    }
}

/// What a viewer is told when it goes on with a control that has ended.
const ENDED: &str = "your control of the agent desktop had ended (the viewer was not heard from for 5 s, or the session moved on); nothing was run. Take control again";

/// Whether a request does something on the desktop (the note for the agent is kept until one of these started).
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

/// The note for the agent when it may act again. One phrase, no full stop (the host joins notes into a sentence).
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

    const A: u64 = 11;
    const B: u64 = 22;

    /// A viewer's batch as it really sends them: the first asks (token 0), the later ones carry the token given.
    fn hold(t: &mut Turns, viewer: u64, now: u64) -> bool {
        let token = if t.holds(viewer) { t.holder().1 } else { 0 };
        t.hold(viewer, token, now).expect("nobody else is in control")
    }

    /// The guest listening (looking every 100 ms) from its last look or from when the viewer in control was last
    /// heard, whichever is later, up to `now`: what those looks did, together.
    fn look(t: &mut Turns, now: u64) -> Change {
        let heard = t.holders.iter().map(|h| h.1).max();
        let mut at = t.looked_at.max(heard).unwrap_or(now).min(now);
        let mut all = Change::default();
        if t.looked_at != Some(at) {
            // A look at the start: the gap before it (nobody in control, or a test's jump) is no listening.
            t.looked_at = None;
            all = t.tick(at);
        }
        loop {
            at = (at + 100).min(now);
            let c = t.tick(at);
            all.control_ended |= c.control_ended;
            if c.back.is_some() {
                all.back = c.back;
            }
            if at == now {
                return all;
            }
        }
    }

    fn back(c: Change) -> Back {
        c.back.expect("the agent's turn again, with a story")
    }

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
        let c = t.release(A, 70_000);
        assert!(!c.control_ended, "nobody was in control: refs stay");
        let b = back(c);
        assert_eq!(b, Back { held_ms: None, asked: Some(("sign in, then come back".into(), 60_000)), lapsed: false });
        assert!(t.refusal(70_000).is_none() && t.info().is_none());
        assert_eq!(
            note(&b, &[]),
            "the person answered your request (you asked: sign in, then come back) after 60 s without taking control; \
             look again before acting, and leave what they did as it is"
        );
    }

    #[test]
    fn a_person_in_control_refuses_the_agent_and_hands_back() {
        let mut t = Turns::default();
        t.ask("solve the robot check", 0);
        assert!(hold(&mut t, A, 5_000), "control starts");
        assert!(!hold(&mut t, A, 6_000) && !hold(&mut t, A, 7_000), "the same control goes on");
        let why = t.refusal(9_000).unwrap();
        assert!(why.starts_with("the person has control of the agent desktop (for 4 s)"), "{why}");
        assert_eq!(t.info(), Some(doppel_proto::Hold { person: true, reason: Some("solve the robot check".into()), since_ms: 5_000 }));
        assert_eq!(look(&mut t, 9_000), Change::default(), "heard 2 s ago");
        let c = t.release(A, 47_000);
        assert!(c.control_ended);
        let b = back(c);
        assert_eq!(b, Back { held_ms: Some(42_000), asked: Some(("solve the robot check".into(), 47_000)), lapsed: false });
        assert!(t.refusal(47_000).is_none());
        assert_eq!(
            note(&b, &["closed \"Sign in\"".into(), "front: \"Inbox\"".into()]),
            "the person had control of the agent desktop for 42 s (you asked: solve the robot check) and handed it back; \
             meanwhile: closed \"Sign in\", front: \"Inbox\"; refs from before are void; look again before acting, and leave \
             what they did as it is"
        );
        // Nothing to release now.
        assert_eq!(t.release(A, 48_000), Change::default());
    }

    #[test]
    fn control_belongs_to_one_viewer() {
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 1_000));
        // Another viewer cannot take it, hand it back, or keep it alive.
        assert!(t.hold(B, 0, 2_000).unwrap_err().starts_with("another viewer is in control"));
        assert!(t.holds(A) && !t.holds(B));
        assert_eq!(t.release(B, 3_000), Change::default(), "A still has control");
        assert!(t.refusal(3_500).unwrap().starts_with("the person has control"));
        assert_eq!(look(&mut t, 1_000 + LAPSE_MS - 1), Change::default());
        assert!(look(&mut t, 1_000 + LAPSE_MS).control_ended, "B's attempts did not count as A saying so");
        // Now B may.
        assert!(hold(&mut t, B, 9_000));
        let c = t.release(B, 10_000);
        assert!(c.control_ended);
        assert_eq!(back(c).held_ms, Some(1_000));
    }

    #[test]
    fn done_at_one_viewer_answers_the_request_but_leaves_anothers_control() {
        let mut t = Turns::default();
        t.ask("sign in", 0);
        hold(&mut t, A, 1_000);
        // "Done" pressed in viewer B, which is not in control: the request is answered, A keeps control.
        let c = t.release(B, 2_000);
        assert_eq!(c, Change::default());
        assert_eq!(t.info(), Some(doppel_proto::Hold { person: true, reason: None, since_ms: 1_000 }));
        let b = back(t.release(A, 5_000));
        assert_eq!(b, Back { held_ms: Some(4_000), asked: Some(("sign in".into(), 5_000)), lapsed: false });
    }

    #[test]
    fn a_viewer_that_goes_away_ends_control_but_does_not_answer_a_request() {
        // Unasked: the agent may act again, and is told how it ended.
        let mut t = Turns::default();
        hold(&mut t, A, 1_000);
        hold(&mut t, A, 2_000);
        assert_eq!(look(&mut t, 2_000 + LAPSE_MS - 1), Change::default());
        let c = look(&mut t, 2_000 + LAPSE_MS);
        assert!(c.control_ended);
        let b = back(c);
        assert_eq!(b, Back { held_ms: Some(1_000), asked: None, lapsed: true });
        assert!(t.refusal(9_000).is_none());
        assert!(note(&b, &[]).contains("their viewer went away without handing back; refs from before are void"));
        // Asked: back to waiting, refs void, nothing told yet.
        let mut t = Turns::default();
        t.ask("sign in", 0);
        hold(&mut t, A, 1_000);
        hold(&mut t, A, 3_000);
        let c = look(&mut t, 3_000 + LAPSE_MS);
        assert_eq!(c, Change { control_ended: true, back: None });
        assert!(t.refusal(10_000).unwrap().starts_with("waiting for the person (asked 10 s ago: sign in)"));
        assert_eq!(t.info().map(|h| h.person), Some(false));
        // The person comes back and presses done: the control that was is part of the story.
        let b = back(t.release(B, 20_000));
        assert_eq!(b, Back { held_ms: Some(2_000), asked: Some(("sign in".into(), 20_000)), lapsed: true });
        // ... and control taken again and handed back properly is added, and ends the story as handed back.
        let mut t = Turns::default();
        t.ask("sign in", 0);
        hold(&mut t, A, 1_000);
        hold(&mut t, A, 3_000);
        look(&mut t, 3_000 + LAPSE_MS);
        hold(&mut t, B, 20_000);
        let b = back(t.release(B, 23_000));
        assert_eq!(b, Back { held_ms: Some(5_000), asked: Some(("sign in".into(), 23_000)), lapsed: false });
    }

    #[test]
    fn cancel_takes_the_request_back_but_not_a_persons_control() {
        let mut t = Turns::default();
        assert_eq!(t.cancel(0), Change::default());
        t.ask("sign in", 0);
        assert_eq!(t.cancel(1), Change::default(), "nothing happened meanwhile: nothing to tell");
        assert!(t.refusal(1).is_none());
        t.ask("sign in", 0);
        hold(&mut t, A, 1_000);
        assert_eq!(t.cancel(1_500), Change::default());
        assert!(t.refusal(2_000).unwrap().starts_with("the person has control"));
        assert_eq!(t.info(), Some(doppel_proto::Hold { person: true, reason: None, since_ms: 1_000 }));
        assert_eq!(back(t.release(A, 3_000)), Back { held_ms: Some(2_000), asked: None, lapsed: false }, "told without the request taken back");
        // Control that came and went while the agent waited is told when it takes the request back.
        let mut t = Turns::default();
        t.ask("sign in", 0);
        hold(&mut t, A, 1_000);
        look(&mut t, 1_000 + LAPSE_MS);
        let b = back(t.cancel(9_000));
        assert_eq!(b, Back { held_ms: Some(0), asked: Some(("sign in".into(), 9_000)), lapsed: true });
    }

    #[test]
    fn the_note_stays_until_an_action_started() {
        let mut t = Turns::default();
        hold(&mut t, A, 0);
        let b = back(t.release(A, 3_000));
        t.set_note(note(&b, &[]));
        assert!(t.note().is_some());
        assert!(t.note().is_some(), "reading it does not use it up");
        t.acted();
        assert!(t.note().is_none());
        // Asking again or a new turn of the person's does not use it up either (nothing is answered meanwhile, and
        // the next hand-back brings a new one).
        t.set_note("first".into());
        t.ask("again", 10_000);
        hold(&mut t, A, 11_000);
        assert_eq!(t.note(), Some("first"));
        let b = back(t.release(A, 12_000));
        t.set_note(note(&b, &[]));
        assert!(t.note().unwrap().starts_with("the person had control of the agent desktop for 1 s (you asked: again)"));
    }

    #[test]
    fn a_control_that_ended_is_not_gone_on_with() {
        let mut t = Turns::default();
        assert_eq!(t.holder(), (0, 0));
        assert!(hold(&mut t, A, 1_000));
        let (who, first) = t.holder();
        assert!(who == A && first != 0);
        assert_eq!(t.hold(A, first, 2_000), Ok(false));
        // The viewer falls silent (the laptop slept): its control lapses, the agent may act.
        assert!(look(&mut t, 2_000 + LAPSE_MS).control_ended);
        assert_eq!(t.holder(), (0, 0));
        // It wakes up and sends on with its old token: refused, whatever came with it is not run.
        assert!(t.hold(A, first, 9_000).unwrap_err().starts_with("your control of the agent desktop had ended"));
        assert!(t.refusal(9_000).is_none(), "that did not start a control");
        // Asking anew gives a new control with another token; the old one stays dead.
        assert_eq!(t.hold(A, 0, 10_000), Ok(true));
        let second = t.holder().1;
        assert!(second != 0 && second != first);
        assert!(t.hold(A, first, 10_500).is_err());
        // Without the token the viewer in control cannot keep it alive: heard at 10 000 last, it lapses at 15 000.
        assert!(t.hold(A, 0, 14_000).unwrap_err().starts_with("this viewer was given control already"));
        assert_eq!(look(&mut t, 10_000 + LAPSE_MS - 1), Change::default());
        assert!(look(&mut t, 10_000 + LAPSE_MS).control_ended, "asking again did not make it last longer");
        assert_eq!(t.hold(A, 0, 16_000), Ok(true));
        let second = t.holder().1;
        assert_eq!(t.hold(A, second, 17_000), Ok(false));
        // Another viewer cannot go on with a token either.
        assert!(t.hold(B, second, 17_500).is_err());
    }

    /// `_release`: a hand-back or "done" in the batch changes nothing about what is admitted (the token decides).
    fn batch(viewer: u64, token: u64, hold: bool, _release: bool, input: bool) -> Batch {
        Batch { viewer, token, hold, input }
    }

    #[test]
    fn input_runs_only_for_the_viewer_in_control_with_its_token() {
        let mut t = Turns::default();
        // Nobody in control: input is refused however the batch is put (the path viewers from before turns used).
        assert!(t.admit(&batch(A, 0, false, false, true), 1_000).unwrap_err().starts_with("input is run only from the viewer in control"));
        assert!(t.admit(&batch(0, 0, false, false, true), 1_000).is_err(), "a viewer with no id");
        assert!(t.admit(&batch(A, 0, true, false, true), 1_000).is_err(), "asking for control and input in one batch");
        assert!(t.admit(&batch(A, 77, false, false, true), 1_000).unwrap_err().starts_with("your control of the agent desktop had ended"));
        assert!(t.refusal(1_000).is_none(), "none of that started a control");
        // Asked for and given: from then on with the token.
        assert_eq!(t.admit(&batch(A, 0, true, false, false), 2_000), Ok(true));
        let token = t.holder().1;
        assert_eq!(t.admit(&batch(A, token, true, false, true), 2_500), Ok(false));
        assert_eq!(t.admit(&batch(A, token, false, true, true), 2_600), Ok(false), "the last input goes with the hand-back");
        assert!(t.admit(&batch(A, 0, true, false, true), 2_700).is_err(), "the owner without its token");
        assert!(t.admit(&batch(A, token + 1, true, false, true), 2_700).is_err());
        assert!(t.admit(&batch(B, token, true, false, true), 2_700).is_err(), "the token in another viewer's batch");
        assert!(t.admit(&batch(B, 0, false, false, true), 2_700).unwrap_err().starts_with("another viewer is in control"));
        // The control lapses; what its viewer sends on, with or without `hold`, input or hand-back, is refused.
        assert!(look(&mut t, 2_600 + LAPSE_MS).control_ended);
        for b in [batch(A, token, true, false, true), batch(A, token, false, false, true), batch(A, token, false, true, false), batch(A, token, true, false, false)] {
            assert!(t.admit(&b, 9_000).unwrap_err().starts_with("your control of the agent desktop had ended"));
        }
        assert!(t.refusal(9_000).is_none());
    }

    #[test]
    fn done_without_control_answers_and_a_dead_controls_hand_back_does_not() {
        let mut t = Turns::default();
        t.ask("sign in", 0);
        // The "done" button: no control, no token, no input.
        assert_eq!(t.admit(&batch(B, 0, false, true, false), 1_000), Ok(false));
        let b = back(t.answer(1_000));
        assert_eq!(b.held_ms, None);
        // A control taken for a request lapses; its viewer's Ctrl+] afterwards does not close the request.
        t.ask("sign in", 2_000);
        assert_eq!(t.admit(&batch(A, 0, true, false, false), 3_000), Ok(true));
        let token = t.holder().1;
        look(&mut t, 3_000 + LAPSE_MS);
        assert!(t.admit(&batch(A, token, false, true, false), 9_000).is_err());
        assert!(t.refusal(9_000).unwrap().starts_with("waiting for the person"));
        // "Done" from another viewer while one is in control answers and leaves that control alone.
        assert_eq!(t.admit(&batch(A, 0, true, false, false), 10_000), Ok(true));
        assert_eq!(t.admit(&batch(B, 0, false, true, false), 10_500), Ok(false));
        assert_eq!(t.answer(10_500), Change::default());
        assert!(t.refusal(11_000).unwrap().starts_with("the person has control"));
    }

    #[test]
    fn stopping_the_session_gives_no_more_control() {
        let mut t = Turns::default();
        t.ask("sign in", 0);
        assert!(!t.close(), "the person is asked for: not the agent's turn");
        assert!(hold(&mut t, A, 1_000));
        assert!(!t.close(), "a person is in control");
        t.release(A, 2_000);
        assert!(t.close());
        assert!(t.hold(A, 0, 3_000).unwrap_err().starts_with("the agent is stopping this session"));
        assert!(t.refusal(3_000).is_none());
        // The stop did not happen and the agent goes on asking: viewers may take control again.
        t.ask("again", 4_000);
        assert_eq!(t.hold(A, 0, 5_000), Ok(true));
    }

    #[test]
    fn a_note_the_agent_has_not_had_is_added_to_not_replaced() {
        let mut t = Turns::default();
        // Asked; the person takes control, presses the button, hands back.
        t.ask("press Done", 0);
        hold(&mut t, A, 1_000);
        let b = back(t.release(A, 4_000));
        t.tell(b, &["window renamed to done clicked".into()]);
        // Before the agent's next call they take control again, unasked, and hand back.
        hold(&mut t, A, 10_000);
        let b = back(t.release(A, 19_000));
        assert_eq!(b, Back { held_ms: Some(9_000), asked: None, lapsed: false });
        t.tell(b, &["window renamed to done clicked".into()]);
        let n = t.note().unwrap();
        assert!(n.starts_with("the person had control of the agent desktop for 12 s (you asked: press Done) and handed it back"), "{n}");
        assert!(n.contains("meanwhile: window renamed to done clicked"), "{n}");
        // "Done" with no control, then a control: both are told.
        let mut t = Turns::default();
        t.ask("check it", 0);
        let b = back(t.answer(2_000));
        t.tell(b, &[]);
        hold(&mut t, A, 3_000);
        let b = back(t.release(A, 5_000));
        t.tell(b, &[]);
        assert!(t.note().unwrap().starts_with("the person had control of the agent desktop for 2 s (you asked: check it)"), "{}", t.note().unwrap());
        // A control that lapsed, then a request answered with "done" and no control: the note still says the
        // viewer went away, not that it handed back.
        let mut t = Turns::default();
        hold(&mut t, A, 0);
        let b = look(&mut t, LAPSE_MS).back.unwrap();
        assert!(b.lapsed);
        t.tell(b, &[]);
        t.ask("look at it", 6_000);
        let b = back(t.answer(8_000));
        t.tell(b, &[]);
        let n = t.note().unwrap();
        assert!(n.contains("(you asked: look at it)") && n.contains("went away without handing back") && !n.contains("handed it back"), "{n}");
        // Once the agent acted, the next turn of the person's is told by itself.
        t.acted();
        hold(&mut t, A, 20_000);
        let b = back(t.release(A, 21_000));
        t.tell(b, &[]);
        assert!(t.note().unwrap().starts_with("the person had control of the agent desktop for 1 s and handed it back"), "{}", t.note().unwrap());
    }

    #[test]
    fn which_requests_act() {
        assert!(acts(&Action::Key { keys: "enter".into() }) && acts(&Action::ClipboardSet { text: "x".into(), append: false }));
        assert!(!acts(&Action::ListWindows) && !acts(&Action::ClipboardGet) && !acts(&Action::Ping));
    }

    #[test]
    fn only_time_the_guest_was_listening_is_silence() {
        // Heard at 1 s; the guest looks every 10 ms for 2 s, is busy 8 s (one long request or batch), then looks on.
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 1_000));
        let mut now = 1_000;
        while now < 3_000 {
            assert_eq!(t.tick(now), Change::default());
            now += 10;
        }
        now += 8_000; // busy: not counted
        let mut ended = None;
        while ended.is_none() && now < 30_000 {
            if t.tick(now).control_ended {
                ended = Some(now);
            }
            now += 10;
        }
        // 1.99 s of silence before the busy time (looks at 1.00 .. 2.99 s), so 3.01 s more after it: not at its end.
        assert_eq!(ended, Some(11_000 + 3_010), "listened 1.99 s + 3.01 s = LAPSE_MS");
        // A beat after the busy time keeps it: the silence starts again.
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 1_000));
        let token = t.holder().1;
        t.tick(1_000);
        t.tick(4_990); // a gap of 4 s: busy, not counted
        assert_eq!(t.hold(A, token, 5_000), Ok(false));
        assert_eq!(t.tick(5_000), Change::default());
        assert!(t.held());
        // A gap of exactly LISTEN_GAP_MS counts, one longer does not.
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 0));
        t.tick(0);
        let mut now = 0;
        for _ in 0..20 {
            now += LISTEN_GAP_MS;
            t.tick(now);
        }
        assert!(!t.held(), "20 x 250 ms = 5 s listened");
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 0));
        t.tick(0);
        let mut now = 0;
        for _ in 0..100 {
            now += LISTEN_GAP_MS + 1;
            t.tick(now);
        }
        assert!(t.held(), "gaps over LISTEN_GAP_MS are busy time");
        // The time in control told is until the last beat, not until the silence was noticed.
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 1_000));
        let token = t.holder().1;
        assert_eq!(t.hold(A, token, 2_000), Ok(false));
        t.tick(2_000);
        t.tick(20_000); // busy
        let c = look(&mut t, 20_000 + LAPSE_MS);
        assert!(c.control_ended);
        assert_eq!(back(c).held_ms, Some(1_000));
    }

    #[test]
    fn silence_starts_at_the_beat_and_any_batch_with_the_token_is_one() {
        // Looked at 1.000 s, control taken at 1.200 s, looks every 10 ms: 5 s of silence from 1.200 s, not 1.000 s.
        let mut t = Turns::default();
        t.tick(1_000);
        assert!(hold(&mut t, A, 1_200));
        let mut now = 1_210;
        while t.held() {
            t.tick(now);
            now += 10;
        }
        assert_eq!(now - 10, 1_200 + LAPSE_MS);
        // A batch with the token and no hold (input) is a beat too.
        let mut t = Turns::default();
        assert!(hold(&mut t, A, 0));
        let token = t.holder().1;
        t.tick(0);
        let mut now = 0;
        while now < 4_900 {
            now += 10;
            t.tick(now);
        }
        assert_eq!(t.admit(&batch(A, token, false, false, true), now), Ok(false));
        while now < 9_000 {
            now += 10;
            t.tick(now);
        }
        assert!(t.held(), "heard at 4.9 s: still in control at 9 s");
    }
}
