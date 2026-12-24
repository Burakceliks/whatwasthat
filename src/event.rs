//! The last 60 seconds, in memory only.

use std::time::{Duration, Instant};

pub const KEEP: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Console,
    Sound,
    Focus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Culprit {
    App { name: String, path: Option<String> },
    Task { name: String, path: Option<String> },
    SystemSound,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: Instant,
    /// Last moment it was still going on. Equals `at` for things that happen once.
    pub until: Instant,
    pub kind: Kind,
    pub pid: u32,
    pub culprit: Culprit,
    /// Program files involved, the responsible one first.
    pub chain: Vec<String>,
    pub count: u32,
}

#[derive(Default)]
pub struct EventLog {
    events: Vec<Event>,
}

impl EventLog {
    /// Repeats of the same thing become one line with a count.
    pub fn push(&mut self, e: Event) {
        self.prune(e.at);
        if let Some(i) = self.events.iter().position(|o| o.kind == e.kind && o.culprit == e.culprit && o.chain == e.chain) {
            let old = self.events.remove(i);
            let count = old.count + e.count;
            self.events.push(Event { count, at: e.at.max(old.at), until: e.until.max(old.until), ..e });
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

    pub fn recent(&mut self, now: Instant) -> Vec<Event> {
        self.prune(now);
        let mut out = self.events.clone();
        out.sort_by_key(|e| std::cmp::Reverse(e.until));
        out
    }

    fn prune(&mut self, now: Instant) {
        self.events.retain(|e| now.saturating_duration_since(e.until) <= KEEP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(at: Instant, kind: Kind, name: &str) -> Event {
        Event { at, until: at, kind, pid: 7, culprit: Culprit::App { name: name.into(), path: None }, chain: vec![], count: 1 }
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
}
