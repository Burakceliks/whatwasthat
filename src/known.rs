//! What has been seen before, so that "first time" means something. A short text file.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// On the first day nearly everything is new. Only odd programs are worth a line then.
pub const LEARNING: Duration = Duration::from_secs(24 * 3600);

#[derive(Default)]
pub struct Known {
    file: Option<PathBuf>,
    seen: BTreeSet<String>,
    since: u64,
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

impl Known {
    pub fn load(folder: Option<&Path>, now: SystemTime) -> Self {
        let file = folder.map(|f| f.join("known.txt"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut k = Self { file, seen: BTreeSet::new(), since: unix(now) };
        for line in text.lines() {
            match line.strip_prefix("since\t").and_then(|v| v.parse().ok()) {
                Some(v) => k.since = v,
                None => _ = k.seen.insert(line.to_owned()),
            }
        }
        k
    }

    pub fn learning(&self, now: SystemTime) -> bool {
        unix(now).saturating_sub(self.since) < LEARNING.as_secs()
    }

    /// Has anything of this sort ever been noted?
    pub fn any(&self, sort: &str) -> bool {
        self.seen.iter().any(|s| s.starts_with(sort))
    }

    pub fn has(&self, key: &str) -> bool {
        self.seen.contains(&one_line(key))
    }

    /// Notes all keys and writes the file once, if anything was new.
    pub fn add(&mut self, keys: impl IntoIterator<Item = String>) {
        let before = self.seen.len();
        self.seen.extend(keys.into_iter().map(|k| one_line(&k)));
        if self.seen.len() != before {
            self.save();
        }
    }

    /// Notes `key` in place of everything that starts with `old`.
    pub fn replace(&mut self, old: &str, key: String) {
        self.seen.retain(|s| !s.starts_with(old));
        self.seen.insert(one_line(&key));
        self.save();
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut text = format!("since\t{}\n", self.since);
        for s in &self.seen {
            text += s;
            text.push('\n');
        }
        // Write next to it and swap, so that a crash never leaves half a file.
        let new = file.with_extension("new");
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&new, text).is_ok() {
            let _ = std::fs::rename(&new, file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_across_restarts() {
        let dir = std::env::temp_dir().join(format!("wwt-known-{}", std::process::id()));
        let day = Duration::from_secs(86400);
        let t = UNIX_EPOCH + day * 20000;
        let mut k = Known::load(Some(&dir), t);
        assert!(!k.any("net\t") && !k.has("net\ta") && k.learning(t));
        k.add(["net\ta".to_owned(), "net\tline\nbreak".to_owned()]);
        let k = Known::load(Some(&dir), t + day);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(k.has("net\ta") && k.has("net\tline\nbreak") && !k.has("net\tb"));
        assert!(k.any("net\t") && !k.any("start\t"));
        assert!(!k.learning(t + day), "the first day is over");
        let mut k = Known::load(None, t);
        k.replace("file\ta\t", "file\ta\t1".into());
        k.replace("file\ta\t", "file\ta\t2".into());
        assert!(k.has("file\ta\t2") && !k.has("file\ta\t1"));
    }
}
