//! Optional record on this PC only. Off unless the user turns it on.
//! Holds times and program names, never folders, window titles, keys or addresses.

use crate::event::{Culprit, Event, Kind};
use crate::trust::{Place, Signature, Trust};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);
/// More than anyone scrolls through.
const SHOW: usize = 2000;

#[derive(Default)]
pub struct History {
    file: Option<PathBuf>,
    pub on: bool,
}

const KINDS: [(Kind, &str); 7] = [
    (Kind::Console, "console"),
    (Kind::Sound, "sound"),
    (Kind::Focus, "focus"),
    (Kind::Microphone, "microphone"),
    (Kind::Camera, "camera"),
    (Kind::Startup, "startup"),
    (Kind::Internet, "internet"),
];

fn field(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

fn write_line(e: &Event) -> String {
    let secs = e.time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let kind = KINDS.iter().find(|k| k.0 == e.kind).unwrap().1;
    let (who, name) = match &e.culprit {
        Culprit::App { name, .. } => ("app", name.as_str()),
        Culprit::Task { name, .. } => ("task", name.as_str()),
        Culprit::SystemSound => ("system", ""),
        Culprit::Unknown => ("unknown", ""),
    };
    let (sign, signer) = match e.trust.as_ref().map(|t| &t.signature) {
        None => ("", ""),
        Some(Signature::Signed(s)) => ("signed", s.as_str()),
        Some(Signature::Unsigned) => ("unsigned", ""),
        Some(Signature::Unconfirmed) => ("unconfirmed", ""),
        Some(Signature::Altered) => ("altered", ""),
    };
    let place = match e.trust.as_ref().and_then(|t| t.place) {
        None => "",
        Some(Place::Temp) => "temp",
        Some(Place::Downloads) => "downloads",
    };
    let chain = e.chain.iter().map(|c| field(c)).collect::<Vec<_>>().join(">");
    format!("{secs}\t{kind}\t{}\t{who}\t{}\t{chain}\t{sign}\t{}\t{place}\n", e.count, field(name), field(signer))
}

fn read_line(line: &str) -> Option<Event> {
    let f: Vec<&str> = line.split('\t').collect();
    let [secs, kind, count, who, name, chain, sign, signer, place] = f[..] else { return None };
    let culprit = match who {
        "app" => Culprit::App { name: name.into(), path: None },
        "task" => Culprit::Task { name: name.into(), path: None },
        "system" => Culprit::SystemSound,
        _ => Culprit::Unknown,
    };
    let signature = match sign {
        "signed" => Some(Signature::Signed(signer.into())),
        "unsigned" => Some(Signature::Unsigned),
        "unconfirmed" => Some(Signature::Unconfirmed),
        "altered" => Some(Signature::Altered),
        _ => None,
    };
    let place = match place {
        "temp" => Some(Place::Temp),
        "downloads" => Some(Place::Downloads),
        _ => None,
    };
    let chain = chain.split('>').filter(|c| !c.is_empty()).map(str::to_owned).collect();
    let mut e = Event::new(KINDS.iter().find(|k| k.1 == kind)?.0, 0, culprit, chain);
    e.time = UNIX_EPOCH + Duration::from_secs(secs.parse().ok()?);
    e.count = count.parse().ok()?;
    e.trust = signature.map(|signature| Trust { signature, place });
    Some(e)
}

impl History {
    pub fn new(folder: Option<&Path>, on: bool) -> Self {
        Self { file: folder.map(|f| f.join("history.tsv")), on }
    }

    pub fn add(&self, e: &Event) {
        let (true, Some(file)) = (self.on, &self.file) else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = f.write_all(write_line(e).as_bytes());
        }
    }

    /// Newest first.
    pub fn read(&self) -> Vec<Event> {
        let text = self.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut all: Vec<Event> = text.lines().filter_map(read_line).collect();
        all.sort_by_key(|e| std::cmp::Reverse(e.time));
        all.truncate(SHOW);
        all
    }

    /// Drops everything older than 30 days.
    pub fn trim(&self, now: SystemTime) {
        let Some(file) = &self.file else { return };
        let Ok(text) = std::fs::read_to_string(file) else { return };
        let oldest = now.duration_since(UNIX_EPOCH + KEEP).map_or(0, |d| d.as_secs());
        let recent = |l: &&str| l.split('\t').next().and_then(|s| s.parse::<u64>().ok()).is_some_and(|t| t >= oldest);
        let kept: String = text.lines().filter(recent).flat_map(|l| [l, "\n"]).collect();
        if kept.len() != text.len() {
            let new = file.with_extension("new");
            if std::fs::write(&new, kept).is_ok() {
                let _ = std::fs::rename(&new, file);
            }
        }
    }

    pub fn delete(&self) {
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("wwt-{name}-{}", std::process::id()))
    }
    fn event(secs: u64) -> Event {
        let culprit = Culprit::App { name: "Tab\tbed".into(), path: Some(r"C:\Users\ayse\x.exe".into()) };
        let mut e = Event::new(Kind::Startup, 5, culprit, vec!["x.exe".into(), "cmd.exe".into()]);
        e.time = UNIX_EPOCH + Duration::from_secs(secs);
        e.count = 3;
        e.trust = Some(Trust { signature: Signature::Signed("Contoso".into()), place: Some(Place::Temp) });
        e
    }

    #[test]
    fn nothing_is_written_while_it_is_off() {
        let dir = temp("off");
        History::new(Some(&dir), false).add(&event(1));
        assert!(!dir.exists());
    }

    #[test]
    fn what_goes_in_comes_out_without_folders() {
        let dir = temp("on");
        let h = History::new(Some(&dir), true);
        h.add(&event(1000));
        h.add(&event(2000));
        let text = std::fs::read_to_string(dir.join("history.tsv")).unwrap();
        let back = h.read();
        h.delete();
        assert!(h.read().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!text.contains("ayse"));
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].time, UNIX_EPOCH + Duration::from_secs(2000));
        assert_eq!(back[0].culprit, Culprit::App { name: "Tab bed".into(), path: None });
        assert_eq!((back[0].kind, back[0].count, back[0].chain.len()), (Kind::Startup, 3, 2));
        assert_eq!(back[0].trust, event(1).trust);
    }

    #[test]
    fn old_and_broken_lines_go_away() {
        let dir = temp("trim");
        let h = History::new(Some(&dir), true);
        let day = 86400;
        h.add(&event(100 * day));
        h.add(&event(131 * day));
        std::fs::OpenOptions::new().append(true).open(dir.join("history.tsv")).unwrap().write_all(b"half a li").unwrap();
        h.trim(UNIX_EPOCH + Duration::from_secs(131 * day));
        let left = h.read();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].time, UNIX_EPOCH + Duration::from_secs(131 * day));
    }
}
