//! Notices programs that will start together with Windows.

use crate::blame::is_go_between_name;
use crate::event::{Culprit, Event, Kind};
use crate::registry::Key;
use crate::tasks::{self, TaskRun};
use crate::trust::place_of;
use crate::watch::{Shared, display_name};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
use windows::core::HSTRING;

const QUICK: Duration = Duration::from_secs(3);
/// Reading all scheduled tasks costs most of a second of work.
const TASKS: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `run` for the registry, `folder` for the Startup folder, `task` for a scheduled task.
    pub place: &'static str,
    pub name: String,
    pub command: String,
}

/// Splits a command line into program and the rest. Unquoted paths may contain spaces.
fn split(command: &str) -> (String, String) {
    let c = expand(command.trim());
    if let Some(rest) = c.strip_prefix('"') {
        let (exe, args) = rest.split_once('"').unwrap_or((rest, ""));
        return (exe.to_owned(), args.trim().to_owned());
    }
    let ends = c.match_indices(' ').map(|(i, _)| i).chain([c.len()]);
    let whole = ends.clone().find(|&i| Path::new(&c[..i]).is_file());
    let end = whole.or_else(|| c.find(' ')).unwrap_or(c.len());
    (c[..end].to_owned(), c[end..].trim().to_owned())
}

fn expand(s: &str) -> String {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(s), Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() { s.to_owned() } else { String::from_utf16_lossy(&buf[..n - 1]) }
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

impl Entry {
    pub fn program(&self) -> String {
        split(&self.command).0
    }

    /// Identifies the entry. An update that only moves the program to a new version folder is not
    /// news, but a move to a temporary folder is, and so are new orders for a script host.
    pub fn key(&self) -> String {
        let (exe, args) = split(&self.command);
        let file = file_name(&exe);
        let orders = if is_go_between_name(&file) { args } else { String::new() };
        let place = place_of(&exe).map_or("", |_| "odd");
        format!("start\t{}\t{}\t{file}\t{place}\t{orders}", self.place, self.name).to_lowercase()
    }
}

fn quick() -> Vec<Entry> {
    let mut out = Vec::new();
    let current = r"Software\Microsoft\Windows\CurrentVersion";
    let old = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion";
    for (root, base) in [(HKEY_CURRENT_USER, current), (HKEY_LOCAL_MACHINE, current), (HKEY_LOCAL_MACHINE, old)] {
        for list in ["Run", "RunOnce"] {
            let texts = Key::open(root, &format!("{base}\\{list}")).map(|k| k.texts()).unwrap_or_default();
            out.extend(texts.into_iter().filter(|(_, c)| !c.trim().is_empty()).map(|(name, command)| Entry {
                place: "run",
                name,
                command,
            }));
        }
    }
    for folder in ["%APPDATA%", "%ProgramData%"] {
        let path = expand(&format!(r"{folder}\Microsoft\Windows\Start Menu\Programs\Startup"));
        for f in std::fs::read_dir(path).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") {
                out.push(Entry { place: "folder", name, command: format!("\"{}\"", f.path().display()) });
            }
        }
    }
    out
}

/// Windows' own tasks change with every update, and only administrators can add to them.
fn from_tasks(all: Vec<TaskRun>) -> Vec<Entry> {
    let own = |t: &TaskRun| t.place.to_lowercase().starts_with(r"\microsoft\windows\");
    all.into_iter().filter(|t| !own(t)).map(|t| Entry { place: "task", name: tasks::tidy_name(&t.name), command: t.command }).collect()
}

fn compare(shared: &Shared, sort: &str, entries: Vec<Entry>) {
    let me = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let mut known = shared.known.lock().unwrap();
    // The very first look only learns what is already there.
    let first = !known.any(sort);
    let new: Vec<Entry> = entries.iter().filter(|e| !known.has(&e.key())).cloned().collect();
    known.add(entries.iter().map(Entry::key).chain([sort.to_owned()]));
    drop(known);
    for e in new.into_iter().filter(|e| !first && !e.program().eq_ignore_ascii_case(&me)) {
        let exe = e.program();
        let culprit = match e.place {
            "task" => Culprit::Task { name: e.name.clone(), path: None },
            _ => Culprit::App { name: display_name(&exe).unwrap_or(e.name), path: Some(exe.clone()) },
        };
        shared.announce(Event::new(Kind::Startup, 0, culprit, vec![file_name(&exe)]));
    }
}

pub fn start(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        let mut looked: Option<Instant> = None;
        loop {
            compare(&shared, "seen quick", quick());
            if looked.is_none_or(|t| t.elapsed() >= TASKS) {
                looked = Some(Instant::now());
                if let Ok(all) = tasks::read_all() {
                    compare(&shared, "seen tasks", from_tasks(all));
                }
            }
            std::thread::sleep(QUICK);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, command: &str) -> Entry {
        Entry { place: "run", name: name.into(), command: command.into() }
    }

    #[test]
    fn finds_the_program_in_a_command() {
        assert_eq!(run("", r#""C:\A b\x.exe" /min"#).program(), r"C:\A b\x.exe");
        assert_eq!(run("", r"%windir%\System32\cmd.exe /c x").program().to_lowercase(), r"c:\windows\system32\cmd.exe");
        assert_eq!(run("", r"C:\gone\x.exe -a").program(), r"C:\gone\x.exe");
    }

    #[test]
    fn unquoted_path_with_spaces() {
        let dir = std::env::temp_dir().join(format!("wwt a b {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("my tool.exe").display().to_string();
        std::fs::write(&exe, "").unwrap();
        let found = run("", &format!("{exe} --quiet now")).program();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, exe);
    }

    #[test]
    fn updates_are_not_news_but_tricks_are() {
        let key = |c: &str| run("App", c).key();
        assert_eq!(key(r"C:\App\1.0\app.exe"), key(r"C:\App\1.1\APP.exe --new"));
        assert_ne!(key(r"C:\App\app.exe"), key(r"C:\Users\a\AppData\Local\Temp\app.exe"));
        assert_ne!(key("powershell.exe -File a.ps1"), key("powershell.exe -File b.ps1"));
    }

    #[test]
    fn tasks_of_windows_itself_are_skipped() {
        let t = |place: &str| TaskRun {
            name: "T".into(),
            place: place.into(),
            exe: "a.exe".into(),
            command: "a.exe".into(),
            last_run: std::time::UNIX_EPOCH,
        };
        let left = from_tasks(vec![t(r"\Microsoft\Windows\Defrag\T"), t(r"\Microsoft\Office\T"), t(r"\T")]);
        assert_eq!(left.len(), 2);
    }
}
