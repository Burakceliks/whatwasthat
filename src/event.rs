//! What happened recently, in memory only.

use crate::trust::Trust;
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Console,
    Sound,
    Focus,
    Microphone,
    Camera,
    Startup,
    Internet,
}

impl Kind {
    /// Annoyances matter for a minute. The rest is still worth knowing hours later.
    pub fn keep(self) -> Duration {
        Duration::from_secs(if self.lasts() { 24 * 3600 } else { 60 })
    }

    pub fn lasts(self) -> bool {
        !matches!(self, Kind::Console | Kind::Sound | Kind::Focus)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Culprit {
    App { name: String, path: Option<String> },
    Task { name: String, path: Option<String> },
    SystemSound,
    Unknown,
}

impl Culprit {
    /// The file to look at. A task's own file is just the tool it runs, so it says nothing.
    pub fn file(&self) -> Option<&str> {
        match self {
            Culprit::App { path, .. } => path.as_deref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: Instant,
    /// Last moment it was still going on. Equals `at` for things that happen once.
    pub until: Instant,
    pub time: SystemTime,
    pub kind: Kind,
    pub pid: u32,
    pub culprit: Culprit,
    /// Program files involved, the responsible one first.
    pub chain: Vec<String>,
    pub count: u32,
    pub trust: Option<Trust>,
}

impl Event {
    pub fn new(kind: Kind, pid: u32, culprit: Culprit, chain: Vec<String>) -> Self {
        let at = Instant::now();
        Self { at, until: at, time: SystemTime::now(), kind, pid, culprit, chain, count: 1, trust: None }
    }

    pub fn same_thing(&self, o: &Event) -> bool {
        self.kind == o.kind && self.culprit == o.culprit && self.chain == o.chain
    }
}

#[derive(Default)]
pub struct EventLog {
    events: Vec<Event>,
    gone: Vec<Event>,
}

impl EventLog {
    /// Repeats of the same thing become one line with a count.
    pub fn push(&mut self, e: Event) {
        self.prune(e.at);
        if let Some(i) = self.events.iter().position(|o| o.same_thing(&e)) {
            let old = self.events.remove(i);
            let count = old.count + e.count;
            let trust = e.trust.clone().or(old.trust);
            self.events.push(Event { count, trust, at: e.at.max(old.at), until: e.until.max(old.until), ..e });
        } else {
            self.events.push(e);
        }
    }

    /// The program is still making noise.
    pub fn still_sounding(&mut self, pid: u32, now: Instant) {
        if let Some(e) = self.events.iter_mut().find(|e| e.kind == Kind::Sound && e.pid == pid) {
            e.until = now;
        }
    }

    /// The program is still using the microphone or camera.
    pub fn still_using(&mut self, kind: Kind, culprit: &Culprit, now: Instant) {
        if let Some(e) = self.events.iter_mut().find(|e| e.kind == kind && e.culprit == *culprit) {
            e.until = now;
        }
    }

    pub fn set_trust(&mut self, path: &str, trust: &Trust) {
        for e in self.events.iter_mut().filter(|e| e.culprit.file() == Some(path)) {
            e.trust = Some(trust.clone());
        }
    }

    pub fn recent(&mut self, now: Instant) -> Vec<Event> {
        self.prune(now);
        let mut out = self.events.clone();
        out.sort_by_key(|e| std::cmp::Reverse(e.until));
        out
    }

    /// Short-lived events that have just been forgotten, with their final count.
    pub fn take_gone(&mut self, now: Instant) -> Vec<Event> {
        self.prune(now);
        std::mem::take(&mut self.gone)
    }

    /// Everything short-lived, forgotten or not. For when the program ends.
    pub fn take_all(&mut self) -> Vec<Event> {
        let mut out = std::mem::take(&mut self.gone);
        out.extend(std::mem::take(&mut self.events).into_iter().filter(|e| !e.kind.lasts()));
        out
    }

    fn prune(&mut self, now: Instant) {
        let gone = &mut self.gone;
        self.events.retain(|e| {
            let keep = now.saturating_duration_since(e.until) <= e.kind.keep();
            if !keep && !e.kind.lasts() {
                gone.push(e.clone());
            }
            keep
        });
        // Nobody collects these while history is off.
        let extra = gone.len().saturating_sub(500);
        gone.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(at: Instant, kind: Kind, name: &str) -> Event {
        let culprit = Culprit::App { name: name.into(), path: Some(name.into()) };
        Event { at, until: at, ..Event::new(kind, 7, culprit, vec![]) }
    }
    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn forgets_after_a_minute_and_shows_newest_first() {
        let (mut log, t) = (EventLog::default(), Instant::now());
        log.push(ev(t, Kind::Sound, "a"));
        log.push(ev(t + secs(5), Kind::Focus, "b"));
        let kinds: Vec<_> = log.recent(t + secs(60)).iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [Kind::Focus, Kind::Sound]);
        assert_eq!(log.recent(t + secs(61)).len(), 1);
        assert_eq!(log.recent(t + secs(66)).len(), 0);
    }

    #[test]
    fn security_events_stay_for_a_day() {
        let (mut log, t) = (EventLog::default(), Instant::now());
        log.push(ev(t, Kind::Startup, "a"));
        assert_eq!(log.recent(t + secs(86400)).len(), 1);
        assert_eq!(log.recent(t + secs(86401)).len(), 0);
        assert!(log.take_gone(t + secs(86401)).is_empty(), "already recorded when it happened");
    }

    #[test]
    fn forgotten_events_are_handed_over_once_with_their_count() {
        let (mut log, t) = (EventLog::default(), Instant::now());
        log.push(ev(t, Kind::Console, "a"));
        log.push(ev(t + secs(1), Kind::Console, "a"));
        assert!(log.take_gone(t + secs(60)).is_empty());
        let gone = log.take_gone(t + secs(62));
        assert_eq!((gone.len(), gone[0].count), (1, 2));
        assert!(log.take_gone(t + secs(62)).is_empty());
    }

    #[test]
    fn repeats_are_counted_on_one_line() {
        let (mut log, t) = (EventLog::default(), Instant::now());
        for i in 0..3 {
            log.push(ev(t + secs(i), Kind::Console, "a"));
        }
        log.push(ev(t, Kind::Console, "b"));
        let all = log.recent(t + secs(3));
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].count, all[0].at), (3, t + secs(2)));
    }

    #[test]
    fn music_stays_listed_while_it_plays() {
        let (mut log, t) = (EventLog::default(), Instant::now());
        log.push(ev(t, Kind::Sound, "player"));
        log.still_sounding(7, t + secs(300));
        assert_eq!(log.recent(t + secs(301)).len(), 1);
        assert_eq!(log.recent(t + secs(361)).len(), 0);
    }

    #[test]
    fn trust_arrives_later_and_survives_repeats() {
        let (mut log, t) = (EventLog::default(), Instant::now());
        let trust = Trust { signature: crate::trust::Signature::Unsigned, place: None };
        log.push(ev(t, Kind::Console, "a"));
        log.set_trust("a", &trust);
        log.push(ev(t + secs(1), Kind::Console, "a"));
        assert_eq!(log.recent(t + secs(1))[0].trust, Some(trust));
    }
}
