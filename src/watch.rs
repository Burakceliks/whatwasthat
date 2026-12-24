//! Collects what happens on the desktop and turns it into events with a culprit.

use crate::blame::{Verdict, blame, files, is_linux_starting, without_task};
use crate::event::{Culprit, Event, EventLog, Kind};
use crate::focus::{FocusCause, FocusContext, InputWatch, classify};
use crate::history::History;
use crate::known::Known;
use crate::process::{self, ProcessInfo, ProcessTable, StartHint};
use crate::trust::Checker;
use crate::{devices, internet, sound, startup, tasks};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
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

enum News {
    Raw(Raw),
    /// The culprit is already known.
    Ready(Event),
}

pub struct Shared {
    pub log: Mutex<EventLog>,
    pub known: Mutex<Known>,
    pub history: Mutex<History>,
    pub checker: Mutex<Checker>,
    /// Events that deserve a notification, and the window that shows it.
    pub alerts: Mutex<VecDeque<Event>>,
    alert_to: Mutex<Option<(isize, u32)>>,
    table: Mutex<ProcessTable>,
    tx: Sender<News>,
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
        let _ = self.tx.send(News::Raw(raw));
    }

    pub fn announce(&self, e: Event) {
        let _ = self.tx.send(News::Ready(e));
    }

    /// `message` is posted to `window` whenever `alerts` gets a new event.
    pub fn send_alerts_to(&self, window: HWND, message: u32) {
        *self.alert_to.lock().unwrap() = Some((window.0 as isize, message));
        // Something may have been found before the window was ready.
        self.ring();
    }

    fn ring(&self) {
        if let Some((window, message)) = *self.alert_to.lock().unwrap() {
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), message, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Writes down what is still only in memory. Call before the program ends.
    pub fn finish(&self) {
        let rest = self.log.lock().unwrap().take_all();
        let history = self.history.lock().unwrap();
        rest.iter().for_each(|e| history.add(e));
    }

    fn new(tx: Sender<News>, folder: Option<PathBuf>, history: bool) -> Arc<Self> {
        Arc::new(Self {
            log: Default::default(),
            known: Mutex::new(Known::load(folder.as_deref(), SystemTime::now())),
            history: Mutex::new(History::new(folder.as_deref(), history)),
            checker: Default::default(),
            alerts: Default::default(),
            alert_to: Default::default(),
            table: Default::default(),
            tx,
        })
    }
}

/// Watches nothing. For showing sample data.
pub fn idle() -> Arc<Shared> {
    Shared::new(channel().0, None, false)
}

/// Watches nothing and hands over what is announced.
#[cfg(test)]
pub fn for_test() -> (Arc<Shared>, impl Fn() -> Vec<Event>) {
    let (tx, rx) = channel();
    let ready = move || rx.try_iter().filter_map(|n| if let News::Ready(e) = n { Some(e) } else { None }).collect();
    (Shared::new(tx, None, false), ready)
}

/// `folder` holds the list of known programs and, if `history` is on, the record.
pub fn start(folder: Option<PathBuf>, history: bool) -> Arc<Shared> {
    let (tx, rx) = channel();
    let shared = Shared::new(tx, folder, history);
    shared.table.lock().unwrap().refresh();
    let s = shared.clone();
    let (checked, unchecked) = channel();
    std::thread::spawn(move || resolve(&s, rx, checked));
    let s = shared.clone();
    std::thread::spawn(move || check(&s, unchecked));
    let s = shared.clone();
    std::thread::spawn(move || keep_history(&s));
    let s = shared.clone();
    std::thread::spawn(move || follow_processes(&s));
    sound::start(shared.clone());
    startup::start(shared.clone());
    devices::start(shared.clone());
    internet::start(shared.clone());
    let s = shared.clone();
    std::thread::spawn(move || watch_windows(s));
    shared
}

fn keep_history(shared: &Shared) {
    let mut trimmed: Option<Instant> = None;
    loop {
        if trimmed.is_none_or(|t| t.elapsed() > Duration::from_secs(6 * 3600)) {
            trimmed = Some(Instant::now());
            shared.history.lock().unwrap().trim(SystemTime::now());
        }
        std::thread::sleep(Duration::from_secs(5));
        let gone = shared.log.lock().unwrap().take_gone(Instant::now());
        let history = shared.history.lock().unwrap();
        gone.iter().for_each(|e| history.add(e));
    }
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

fn resolve(shared: &Shared, rx: Receiver<News>, checked: Sender<Event>) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut names = HashMap::new();
    for news in rx {
        let e = match news {
            News::Ready(e) => e,
            News::Raw(raw) => {
                let (culprit, from) = culprit(&raw, &mut names);
                let console = raw.kind == Kind::Console || !matches!(culprit, Culprit::App { .. });
                let chain = files(&raw.chain, from, console);
                let time = SystemTime::now() - raw.at.elapsed();
                Event { at: raw.at, until: raw.at, time, ..Event::new(raw.kind, raw.pid, culprit, chain) }
            }
        };
        shared.log.lock().unwrap().push(e.clone());
        let _ = checked.send(e);
    }
}

/// Adds the signature afterwards, because looking it up must not delay the list.
fn check(shared: &Shared, rx: Receiver<Event>) {
    for mut e in rx {
        if let Some(path) = e.culprit.file() {
            e.trust = shared.checker.lock().unwrap().check(path);
            if let Some(trust) = &e.trust {
                shared.log.lock().unwrap().set_trust(path, trust);
            }
        }
        if e.kind.lasts() {
            shared.history.lock().unwrap().add(&e);
        }
        if e.kind == Kind::Startup {
            shared.alerts.lock().unwrap().push_back(e);
            shared.ring();
        }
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
                    names.insert(path.clone(), display_name(path)?);
                }
                names.get(path).cloned()
            });
            (Culprit::App { name: name.unwrap_or_else(|| p.name.clone()), path: p.path.clone() }, i)
        }
        _ => (Culprit::Unknown, 2),
    }
}

/// The name a program gives itself, such as "Google Chrome" for chrome.exe.
pub fn display_name(path: &str) -> Option<String> {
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
        if cause != FocusCause::Spontaneous || is_linux_starting(&chain) {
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
