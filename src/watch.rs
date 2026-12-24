//! Collects what happens on the desktop and turns it into events with a culprit.

use crate::blame::{Verdict, blame, without_task};
use crate::event::{Culprit, Event, EventLog, Kind};
use crate::focus::{FocusCause, FocusContext, InputWatch, classify};
use crate::process::{self, ProcessInfo, ProcessTable, StartHint};
use crate::{sound, tasks};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

/// A console that stays open longer was meant to be seen.
const FLASH: Duration = Duration::from_secs(3);
/// How often to ask whether a program may have started.
const HINT_POLL: Duration = Duration::from_millis(15);
/// Read the whole process list at least this often, and this often without the hint.
const FULL_POLL: Duration = Duration::from_secs(1);
const FULL_POLL_NO_HINT: Duration = Duration::from_millis(125);
const INPUT_POLL_MS: u32 = 50;

/// Something happened; who is responsible is worked out later, off the watching thread.
pub struct Raw {
    pub at: Instant,
    pub kind: Kind,
    pub pid: u32,
    pub chain: Vec<ProcessInfo>,
    pub system: bool,
}

pub struct Shared {
    pub log: Mutex<EventLog>,
    table: Mutex<ProcessTable>,
    tx: Sender<Raw>,
}

impl Shared {
    pub fn chain(&self, pid: u32) -> Vec<ProcessInfo> {
        let mut t = self.table.lock().unwrap();
        if t.get(pid).is_none() {
            t.refresh();
        }
        t.chain(pid)
    }

    pub fn report(&self, raw: Raw) {
        let _ = self.tx.send(raw);
    }
}

/// Watches nothing. For showing sample data.
pub fn idle() -> Arc<Shared> {
    Arc::new(Shared { log: Default::default(), table: Default::default(), tx: channel().0 })
}

pub fn start() -> Arc<Shared> {
    let (tx, rx) = channel();
    let shared = Arc::new(Shared { log: Default::default(), table: Default::default(), tx });
    shared.table.lock().unwrap().refresh();
    let s = shared.clone();
    std::thread::spawn(move || resolve(&s, rx));
    let s = shared.clone();
    std::thread::spawn(move || follow_processes(&s));
    sound::start(shared.clone());
    let s = shared.clone();
    std::thread::spawn(move || watch_windows(s));
    shared
}

fn follow_processes(shared: &Shared) {
    let mut hint = StartHint::default();
    let mut full = Instant::now();
    loop {
        std::thread::sleep(HINT_POLL);
        let due = match hint.check() {
            Some(started) => started || full.elapsed() >= FULL_POLL,
            None => full.elapsed() >= FULL_POLL_NO_HINT,
        };
        if due {
            shared.table.lock().unwrap().refresh();
            full = Instant::now();
        }
    }
}

// ---- Who is responsible -------------------------------------------------------------------

fn resolve(shared: &Shared, rx: Receiver<Raw>) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut names = HashMap::new();
    for raw in rx {
        let (culprit, from) = culprit(&raw, &mut names);
        let chain = raw.chain[..raw.chain.len().min(from + 1)].iter().rev().map(|p| p.name.clone()).collect();
        let e = Event { at: raw.at, until: raw.at, kind: raw.kind, pid: raw.pid, culprit, chain, count: 1 };
        shared.log.lock().unwrap().push(e);
    }
}

/// The culprit and how many steps above the process itself it was found.
fn culprit(raw: &Raw, names: &mut HashMap<String, String>) -> (Culprit, usize) {
    if raw.system {
        return (Culprit::SystemSound, 0);
    }
    let mut verdict = blame(&raw.chain, raw.kind == Kind::Console);
    if let Verdict::Task(i) = verdict {
        let p = &raw.chain[i];
        if let Some(name) = tasks::find_task(p.started_at(), &p.name) {
            return (Culprit::Task { name, path: p.path.clone() }, i);
        }
        verdict = without_task(&raw.chain, i);
    }
    match verdict {
        Verdict::App(i) => {
            let p = &raw.chain[i];
            let name = p.path.as_ref().and_then(|path| {
                if !names.contains_key(path) {
                    names.insert(path.clone(), product_name(path)?);
                }
                names.get(path).cloned()
            });
            (Culprit::App { name: name.unwrap_or_else(|| p.name.clone()), path: p.path.clone() }, i)
        }
        _ => (Culprit::Unknown, 2),
    }
}

/// The name a program gives itself, such as "Google Chrome" for chrome.exe.
fn product_name(path: &str) -> Option<String> {
    let file = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u32; size as usize / 4 + 1];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |key: &HSTRING| {
            let (mut p, mut len): (*mut c_void, u32) = (std::ptr::null_mut(), 0);
            let found = VerQueryValueW(data.as_ptr().cast(), key, &mut p, &mut len).as_bool() && !p.is_null() && len > 0;
            found.then_some((p.cast::<u16>(), len as usize))
        };
        let (lang, _) = query(&HSTRING::from("\\VarFileInfo\\Translation"))?;
        let (l, c) = (*lang, *lang.add(1));
        ["FileDescription", "ProductName"].iter().find_map(|field| {
            let (p, len) = query(&HSTRING::from(format!("\\StringFileInfo\\{l:04x}{c:04x}\\{field}")))?;
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let text = text.trim_matches(['\0', ' ']).to_owned();
            (!text.is_empty()).then_some(text)
        })
    }
}

// ---- Windows appearing and coming to the front --------------------------------------------

struct Pending {
    hwnd: HWND,
    at: Instant,
    pid: u32,
    chain: Vec<ProcessInfo>,
    /// Windows may announce a console before it can be seen.
    seen: bool,
    /// It also came to the front by itself. Reported only if the console stays.
    focus: bool,
}

struct State {
    shared: Arc<Shared>,
    input: InputWatch,
    front: HWND,
    front_pid: u32,
    consoles: Vec<Pending>,
    /// Consoles already dealt with. Late news about them must not count twice.
    done: Vec<(HWND, Instant)>,
}

thread_local!(static STATE: RefCell<Option<State>> = const { RefCell::new(None) });

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Store apps live in a shared frame. The app itself is the window inside.
fn owner_of(h: HWND, class: &str) -> u32 {
    let inner = match class {
        "ApplicationFrameWindow" => unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) }.ok(),
        _ => None,
    };
    pid_of(inner.unwrap_or(h))
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n as usize])
}

impl State {
    /// Index of the pending console, or None if this window is not one.
    fn console(&mut self, hwnd: HWND, class: &str) -> Option<usize> {
        if let Some(i) = self.consoles.iter().position(|c| c.hwnd == hwnd) {
            return Some(i);
        }
        if self.done.iter().any(|(h, _)| *h == hwnd) {
            return None;
        }
        let pid = match class {
            "ConsoleWindowClass" => pid_of(hwnd),
            "CASCADIA_HOSTING_WINDOW_CLASS" => {
                let mut t = self.shared.table.lock().unwrap();
                t.refresh();
                t.terminal_client()?
            }
            _ => return None,
        };
        let chain = self.shared.chain(pid);
        self.consoles.push(Pending { hwnd, at: Instant::now(), pid, chain, seen: false, focus: false });
        Some(self.consoles.len() - 1)
    }

    fn shown(&mut self, hwnd: HWND) {
        let class = class_of(hwnd);
        if let Some(i) = self.console(hwnd, &class) {
            self.consoles[i].seen = true;
        }
    }

    fn foreground(&mut self, hwnd: HWND) {
        self.input.poll();
        let class = class_of(hwnd);
        let pid = owner_of(hwnd, &class);
        let gone = unsafe { !IsWindowVisible(self.front).as_bool() || IsIconic(self.front).as_bool() };
        let same = pid == self.front_pid;
        (self.front, self.front_pid) = (hwnd, pid);
        if pid == 0 || pid == std::process::id() {
            return;
        }
        let now = Instant::now();
        let chain = self.shared.chain(pid);
        let cause = classify(&FocusContext {
            since_input: self.input.since_input(),
            same_process: same,
            is_shell: chain.first().is_none_or(|p| process::is_shell(&p.name)),
            previous_gone: gone,
            parent_is_shell: chain.get(1).is_some_and(|p| process::is_shell(&p.name)),
            process_age: chain.first().map(ProcessInfo::age),
            started_by_input: chain.iter().take(3).any(|p| self.input.preceded(now, p.age())),
        });
        let console = self.console(hwnd, &class);
        if cause != FocusCause::Spontaneous {
            return;
        }
        match console {
            Some(i) => self.consoles[i].focus = true,
            None if self.done.iter().any(|(h, _)| *h == hwnd) => {}
            None => self.shared.report(Raw { at: now, kind: Kind::Focus, pid, chain, system: false }),
        }
    }

    fn tick(&mut self) {
        self.input.poll();
        self.done.retain(|(_, t)| t.elapsed() < FLASH);
        let mut i = 0;
        while i < self.consoles.len() {
            let c = &mut self.consoles[i];
            let visible = unsafe { IsWindowVisible(c.hwnd) }.as_bool();
            c.seen |= visible;
            let open = visible || (!c.seen && unsafe { IsWindow(Some(c.hwnd)) }.as_bool());
            let long = c.at.elapsed() > FLASH;
            if open && !long {
                i += 1;
                continue;
            }
            let c = self.consoles.swap_remove(i);
            self.done.push((c.hwnd, Instant::now()));
            let kind = if !long { Some(Kind::Console) } else { c.focus.then_some(Kind::Focus) };
            if let Some(kind) = kind {
                self.shared.report(Raw { at: c.at, kind, pid: c.pid, chain: c.chain, system: false });
            }
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    STATE.with_borrow_mut(|s| {
        let Some(s) = s else { return };
        if event == EVENT_SYSTEM_FOREGROUND { s.foreground(hwnd) } else { s.shown(hwnd) }
    });
}

fn watch_windows(shared: Arc<Shared>) {
    unsafe {
        let front = GetForegroundWindow();
        STATE.set(Some(State {
            shared,
            input: InputWatch::default(),
            front,
            front_pid: pid_of(front),
            consoles: Vec::new(),
            done: Vec::new(),
        }));
        for event in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_SHOW] {
            SetWinEventHook(event, event, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT);
        }
        SetTimer(None, 0, INPUT_POLL_MS, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER {
                STATE.with_borrow_mut(|s| s.as_mut().unwrap().tick());
            }
            DispatchMessageW(&m);
        }
    }
}
