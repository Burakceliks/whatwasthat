//! Remembers which programs run, who started them, and, for a minute, those that already ended.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::core::PWSTR;

/// How long an ended program can still be named.
pub const REMEMBER: Duration = Duration::from_secs(60);
/// 100 ns units between 1601 (Windows) and 1970 (Unix).
pub const EPOCH_GAP: u64 = 116_444_736_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub path: Option<String>,
    /// Start time in Windows ticks. Together with `pid` this identifies a process.
    pub started: u64,
}

impl ProcessInfo {
    pub fn started_at(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_nanos(self.started.saturating_sub(EPOCH_GAP) * 100)
    }

    pub fn age(&self) -> Duration {
        SystemTime::now().duration_since(self.started_at()).unwrap_or_default()
    }
}

/// One row of the system's process list.
#[derive(Clone, Copy)]
pub struct Entry<'a> {
    pub pid: u32,
    pub parent: u32,
    pub started: u64,
    pub name: &'a [u16],
}

#[derive(Default)]
pub struct ProcessTable {
    live: HashMap<u32, (u32, ProcessInfo)>,
    dead: VecDeque<(Instant, ProcessInfo)>,
    round: u32,
    buffer: Vec<u64>,
}

impl ProcessTable {
    /// Merges a fresh process list. `path_of` is asked only about new processes.
    pub fn apply<'a>(&mut self, now: Instant, entries: impl Iterator<Item = Entry<'a>>, path_of: impl Fn(u32) -> Option<String>) {
        self.round = self.round.wrapping_add(1);
        let round = self.round;
        for e in entries {
            if let Some((seen, p)) = self.live.get_mut(&e.pid) {
                if p.started == e.started {
                    *seen = round;
                    continue;
                }
                // The number was reused by another program.
                let old = p.clone();
                self.dead.push_back((now, old));
            }
            let info = ProcessInfo {
                pid: e.pid,
                parent: e.parent,
                name: String::from_utf16_lossy(e.name),
                path: path_of(e.pid),
                started: e.started,
            };
            self.live.insert(e.pid, (round, info));
        }
        let dead = &mut self.dead;
        self.live.retain(|_, (seen, p)| {
            if *seen != round {
                dead.push_back((now, p.clone()));
            }
            *seen == round
        });
        while self.dead.front().is_some_and(|(at, _)| now.duration_since(*at) > REMEMBER) {
            self.dead.pop_front();
        }
    }

    pub fn refresh(&mut self) {
        let mut buffer = std::mem::take(&mut self.buffer);
        if let Some(entries) = read_system(&mut buffer) {
            self.apply(Instant::now(), entries, image_path);
        }
        self.buffer = buffer;
    }

    pub fn get(&self, pid: u32) -> Option<&ProcessInfo> {
        self.live.get(&pid).map(|(_, p)| p).or_else(|| self.dead.iter().rev().map(|(_, p)| p).find(|p| p.pid == pid))
    }

    fn parent_of(&self, child: &ProcessInfo) -> Option<&ProcessInfo> {
        // A "parent" younger than its child is a stranger that got a reused number.
        let fits = |p: &&ProcessInfo| p.pid == child.parent && p.pid != child.pid && p.started <= child.started;
        self.live.get(&child.parent).map(|(_, p)| p).filter(fits).or_else(|| self.dead.iter().rev().map(|(_, p)| p).find(fits))
    }

    /// The process itself, then its parent, grandparent and so on.
    pub fn chain(&self, pid: u32) -> Vec<ProcessInfo> {
        let mut out: Vec<ProcessInfo> = self.get(pid).cloned().into_iter().collect();
        while out.len() < 10 {
            let Some(next) = out.last().and_then(|p| self.parent_of(p)).cloned() else { break };
            out.push(next);
        }
        out
    }

    /// Windows 11 may show a console inside Windows Terminal, which hides who asked for it.
    /// The asker is the parent of the `conhost.exe` that Windows just started for it.
    pub fn terminal_client(&self) -> Option<u32> {
        let all = self.live.values().map(|(_, p)| p).chain(self.dead.iter().map(|(_, p)| p));
        let mut fits = all.filter(|p| p.name.eq_ignore_ascii_case("conhost.exe") && p.age() < Duration::from_secs(3));
        let first = fits.next()?.parent;
        fits.all(|p| p.parent == first).then_some(first)
    }
}

/// The desktop, taskbar, Start menu and lock screen come and go all the time.
pub fn is_shell(name: &str) -> bool {
    [
        "explorer.exe",
        "searchhost.exe",
        "searchapp.exe",
        "startmenuexperiencehost.exe",
        "shellexperiencehost.exe",
        "lockapp.exe",
        "logonui.exe",
        "textinputhost.exe",
    ]
    .iter()
    .any(|n| name.eq_ignore_ascii_case(n))
}

fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, needed: *mut u32) -> i32;
}

/// Tells cheaply that a program probably just started, so that the full list, which costs a
/// thousand times more, is read at the right moment instead of constantly.
///
/// Starting a program copies dozens of shared memory pages at once; an idle system copies none.
#[derive(Default)]
pub struct StartHint {
    last: Option<u32>,
}

impl StartHint {
    /// `None` if this Windows does not offer the counter.
    pub fn check(&mut self) -> Option<bool> {
        const COPY_ON_WRITE: usize = 16; // SYSTEM_PERFORMANCE_INFORMATION.CopyOnWriteCount
        let mut info = [0u32; 256];
        let mut needed = 0;
        let size = size_of_val(&info) as u32;
        if unsafe { NtQuerySystemInformation(2, info.as_mut_ptr().cast(), size, &mut needed) } != 0 {
            return None;
        }
        let now = info[COPY_ON_WRITE];
        let before = self.last.replace(now).unwrap_or(now);
        Some(now.wrapping_sub(before) >= 4)
    }
}

/// The leading fields of SYSTEM_PROCESS_INFORMATION on 64-bit Windows.
#[repr(C)]
struct RawProcess {
    next: u32,
    threads: u32,
    _a: [u64; 3],
    created: i64,
    _b: [i64; 2],
    name_len: u16,
    name_max: u16,
    name: *const u16,
    priority: i32,
    pid: usize,
    parent: usize,
}

fn read_system(buffer: &mut Vec<u64>) -> Option<impl Iterator<Item = Entry<'_>>> {
    const TOO_SMALL: i32 = 0xC000_0004u32 as i32;
    if buffer.is_empty() {
        buffer.resize(64 * 1024, 0);
    }
    loop {
        let mut needed = 0;
        let size = (buffer.len() * 8) as u32;
        match unsafe { NtQuerySystemInformation(5, buffer.as_mut_ptr().cast(), size, &mut needed) } {
            0 => break,
            TOO_SMALL if buffer.len() < 8 << 20 => buffer.resize((needed as usize / 8 + 8192).max(buffer.len() + 1), 0),
            _ => return None,
        }
    }
    let mut at = Some(buffer.as_ptr().cast::<u8>());
    let life = std::marker::PhantomData::<&[u64]>;
    Some(std::iter::from_fn(move || {
        let _ = life;
        let base = at?;
        // Entries are 8-byte aligned and lie inside `buffer`, which outlives the iterator.
        let raw = unsafe { &*base.cast::<RawProcess>() };
        at = (raw.next != 0).then(|| unsafe { base.add(raw.next as usize) });
        let name = if raw.name.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(raw.name, raw.name_len as usize / 2) } };
        Some(Entry { pid: raw.pid as u32, parent: raw.parent as u32, started: raw.created as u64, name })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(t: &ProcessTable, pid: u32) -> Vec<String> {
        t.chain(pid).into_iter().map(|p| p.name).collect()
    }
    fn feed(t: &mut ProcessTable, now: Instant, list: &[(u32, u32, u64, &str)]) {
        let wide: Vec<Vec<u16>> = list.iter().map(|e| e.3.encode_utf16().collect()).collect();
        let rows = list.iter().zip(&wide).map(|(e, name)| Entry { pid: e.0, parent: e.1, started: e.2, name });
        t.apply(now, rows, |_| None);
    }

    #[test]
    fn a_parent_that_ended_is_still_named_for_a_minute() {
        let (mut t, now) = (ProcessTable::default(), Instant::now());
        feed(&mut t, now, &[(1, 0, 10, "updater.exe")]);
        feed(&mut t, now, &[(2, 1, 20, "cmd.exe")]);
        assert_eq!(names(&t, 2), ["cmd.exe", "updater.exe"]);
        feed(&mut t, now + REMEMBER, &[(2, 1, 20, "cmd.exe")]);
        assert_eq!(names(&t, 2), ["cmd.exe", "updater.exe"]);
        feed(&mut t, now + REMEMBER + Duration::from_secs(1), &[(2, 1, 20, "cmd.exe")]);
        assert_eq!(names(&t, 2), ["cmd.exe"]);
    }

    #[test]
    fn a_reused_number_never_blames_the_newcomer() {
        let (mut t, now) = (ProcessTable::default(), Instant::now());
        feed(&mut t, now, &[(1, 0, 10, "updater.exe"), (2, 1, 20, "cmd.exe")]);
        feed(&mut t, now, &[(1, 0, 30, "innocent.exe"), (2, 1, 20, "cmd.exe")]);
        assert_eq!(names(&t, 2), ["cmd.exe", "updater.exe"]);
        assert_eq!(t.get(1).unwrap().name, "innocent.exe");
    }

    #[test]
    fn an_unknown_parent_just_ends_the_chain() {
        let (mut t, now) = (ProcessTable::default(), Instant::now());
        feed(&mut t, now, &[(2, 99, 20, "cmd.exe")]);
        assert_eq!(names(&t, 2), ["cmd.exe"]);
        assert!(names(&t, 7).is_empty());
    }

    #[test]
    fn reads_this_very_process() {
        let mut t = ProcessTable::default();
        t.refresh();
        let me = t.get(std::process::id()).expect("own process is listed").clone();
        let exe = std::env::current_exe().unwrap();
        assert!(exe.ends_with(&me.name));
        assert!(me.path.unwrap().ends_with(&me.name));
        assert!(t.live.len() > 10);
        assert!(t.chain(std::process::id()).len() > 1);
    }
}
