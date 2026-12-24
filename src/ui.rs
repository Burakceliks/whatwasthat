//! Tray icon, shortcut and the list window.

use crate::event::{Culprit, Event, Kind};
use crate::explain::explain;
use crate::text::{self, Key, Lang, clock, summary, t, what, when, who};
use crate::trust::{Place, Signature, Trust, fingerprint};
use crate::watch::{self, Shared};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const SETTINGS: PCWSTR = w!("Software\\whatwasthat");
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

const MSG_TRAY: u32 = WM_APP + 1;
const MSG_OPEN: u32 = WM_APP + 2;
const MSG_ALERT: u32 = WM_APP + 3;
const HOTKEY: i32 = 1;
/// The icon was chosen with the keyboard.
const NIN_KEYSELECT: u32 = WM_USER + 1;
/// The notification was clicked.
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
const REFRESH: usize = 1;
const CF_UNICODETEXT: u32 = 13;

const CTRL_ALT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0);
const CTRL_SHIFT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0);
const WIN_ALT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(MOD_WIN.0 | MOD_ALT.0);
const SHORTCUTS: [(&str, HOT_KEY_MODIFIERS, VIRTUAL_KEY); 4] = [
    ("Ctrl+Alt+W", CTRL_ALT, VK_W),
    ("Ctrl+Shift+F12", CTRL_SHIFT, VK_F12),
    ("Ctrl+Shift+Space", CTRL_SHIFT, VK_SPACE),
    ("Win+Alt+W", WIN_ALT, VK_W),
];
const NO_SHORTCUT: u32 = 99;

// ---- Layout, in units of 1/96 inch ---------------------------------------------------------

const WIDTH: i32 = 440;
const HEAD: i32 = 64;
const ROW: i32 = 92;
const FOOT: i32 = 54;
const EMPTY: i32 = 150;
const MAX_ROWS: usize = 4;
/// Explains the chosen row in plain words.
const NOTE: i32 = 76;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Row(usize),
    Copy,
    Open,
    Search,
    /// Between the list and the history.
    Switch,
    TurnOn,
}

fn height(rows: usize) -> i32 {
    if rows == 0 { HEAD + EMPTY } else { HEAD + ROW * rows.min(MAX_ROWS) as i32 + NOTE + FOOT }
}

fn button(rows: usize, which: Hit) -> RECT {
    let (left, top, right) = match which {
        Hit::Switch => (WIDTH - 108, 16, WIDTH - 16),
        Hit::TurnOn => (16, HEAD + 100, 176),
        Hit::Copy => (16, height(rows) - FOOT + 11, 108),
        Hit::Open => (116, height(rows) - FOOT + 11, 272),
        _ => (280, height(rows) - FOOT + 11, WIDTH - 16),
    };
    RECT { left, top, right, bottom: top + 32 }
}

/// What is at this point? Rows are counted from the top of the whole list.
fn hit(rows: usize, scroll: usize, x: i32, y: i32) -> Option<Hit> {
    let inside = |h: &Hit| {
        let r = button(rows, *h);
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    };
    let buttons: &[Hit] = if rows == 0 { &[Hit::Switch, Hit::TurnOn] } else { &[Hit::Switch, Hit::Copy, Hit::Open, Hit::Search] };
    if let Some(h) = buttons.iter().copied().find(inside) {
        return Some(h);
    }
    let shown = rows.min(MAX_ROWS) as i32;
    let row = (y >= HEAD && y < HEAD + ROW * shown).then(|| ((y - HEAD) / ROW) as usize + scroll);
    row.filter(|i| *i < rows).map(Hit::Row)
}

// ---- State -------------------------------------------------------------------------------

struct Colors {
    back: u32,
    chosen: u32,
    line: u32,
    text: u32,
    soft: u32,
    dim: u32,
    button: u32,
    hover: u32,
    warn: u32,
    kinds: [u32; 7],
}
const DARK: Colors = Colors {
    back: 0x202024,
    chosen: 0x2E2E35,
    line: 0x3A3A42,
    text: 0xF3F3F5,
    soft: 0xB9B9C2,
    dim: 0x9494A0,
    button: 0x3A3A43,
    hover: 0x4A4A55,
    warn: 0xFFB454,
    kinds: [0xF0AC48, 0x5CABFF, 0xB794FF, 0xFF7B72, 0xFF7B72, 0xF2D35C, 0x4FD1B5],
};
const LIGHT: Colors = Colors {
    back: 0xFFFFFF,
    chosen: 0xF1F1F6,
    line: 0xDEDEE5,
    text: 0x1B1B1F,
    soft: 0x4E4E59,
    dim: 0x686874,
    button: 0xE9E9EF,
    hover: 0xDADAE3,
    warn: 0xA34E00,
    kinds: [0xB26A00, 0x0B66C2, 0x6B3FD4, 0xC62F26, 0xC62F26, 0x8A6D00, 0x0B7A69],
};

struct Ui {
    shared: Arc<Shared>,
    icon: HICON,
    lang: Lang,
    theme: Option<bool>,
    dark: bool,
    dpi: i32,
    /// Only for sample pictures.
    fixed_dpi: Option<i32>,
    items: Vec<Event>,
    chosen: usize,
    scroll: usize,
    hover: Option<Hit>,
    copied: Option<Instant>,
    closed: Option<Instant>,
    icons: HashMap<String, HICON>,
    shortcut: u32,
    demo: bool,
    /// Showing the history instead of the last minute.
    past: bool,
}

thread_local!(static UI: RefCell<Option<Ui>> = const { RefCell::new(None) });

/// Never call Windows functions that send messages back to our window from inside `f`.
fn with<R: Default>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| u.try_borrow_mut().ok().and_then(|mut u| u.as_mut().map(f))).unwrap_or_default()
}

impl Ui {
    fn px(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }

    fn load(&mut self) {
        if self.past {
            // Read once when it is opened. A list that moves while being read is no help.
            return;
        }
        let old = self.items.get(self.chosen).cloned();
        self.items = self.shared.log.lock().unwrap().recent(Instant::now());
        // Keep the same event chosen while others arrive above it.
        let same = |e: &Event| old.as_ref().is_some_and(|o| o.same_thing(e));
        self.chosen = self.items.iter().position(same).unwrap_or(0);
        self.scroll = self.scroll.min(self.items.len().saturating_sub(MAX_ROWS));
    }

    fn show_past(&mut self, past: bool) {
        self.past = past;
        self.items = if past { self.shared.history.lock().unwrap().read() } else { Vec::new() };
        self.load();
        (self.scroll, self.chosen, self.hover, self.copied) = (0, 0, None, None);
    }

    fn history_on(&self) -> bool {
        self.shared.history.lock().unwrap().on
    }

    fn choose(&mut self, i: usize) {
        self.chosen = i.min(self.items.len().saturating_sub(1));
        self.copied = None;
        self.scroll = self.scroll.clamp((self.chosen + 1).saturating_sub(MAX_ROWS), self.chosen);
    }

    fn drop_icons(&mut self) {
        for (_, i) in self.icons.drain() {
            let _ = unsafe { DestroyIcon(i) };
        }
    }

    fn file_icon(&mut self, path: &str) -> Option<HICON> {
        if !self.icons.contains_key(path) {
            let mut info = SHFILEINFOW::default();
            let size = size_of::<SHFILEINFOW>() as u32;
            unsafe {
                SHGetFileInfoW(&HSTRING::from(path), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut info), size, SHGFI_ICON | SHGFI_LARGEICON)
            };
            if info.hIcon.is_invalid() {
                return None;
            }
            self.icons.insert(path.to_owned(), info.hIcon);
        }
        self.icons.get(path).copied()
    }
}

// ---- Drawing -----------------------------------------------------------------------------

fn color(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16)
}

struct Canvas {
    dc: HDC,
    dpi: i32,
    fonts: [HFONT; 4],
}
const TITLE: usize = 0;
const NAME: usize = 1;
const BODY: usize = 2;
const SMALL: usize = 3;

impl Canvas {
    fn new(dc: HDC, dpi: i32) -> Self {
        let font = |size: i32, weight: i32| unsafe {
            CreateFontW(
                -(size * dpi + 48) / 96,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe UI"),
            )
        };
        unsafe { SetBkMode(dc, TRANSPARENT) };
        Self { dc, dpi, fonts: [font(16, 600), font(15, 600), font(13, 400), font(12, 400)] }
    }
    fn scale(&self, r: RECT) -> RECT {
        let s = |v: i32| (v * self.dpi + 48) / 96;
        RECT { left: s(r.left), top: s(r.top), right: s(r.right), bottom: s(r.bottom) }
    }
    fn fill(&self, r: RECT, c: u32) {
        unsafe {
            SetDCBrushColor(self.dc, color(c));
            FillRect(self.dc, &self.scale(r), HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }
    fn rounded(&self, r: RECT, c: u32) {
        let (r, d) = (self.scale(r), 8 * self.dpi / 96);
        unsafe {
            SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SelectObject(self.dc, GetStockObject(DC_PEN));
            SetDCBrushColor(self.dc, color(c));
            SetDCPenColor(self.dc, color(c));
            let _ = RoundRect(self.dc, r.left, r.top, r.right, r.bottom, d, d);
        }
    }
    /// Returns the width used, in layout units.
    fn text(&self, s: &str, r: RECT, font: usize, c: u32, align: DRAW_TEXT_FORMAT) -> i32 {
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        if wide.is_empty() {
            return 0;
        }
        let mut size = SIZE::default();
        unsafe {
            SelectObject(self.dc, self.fonts[font].into());
            SetTextColor(self.dc, color(c));
            let _ = GetTextExtentPoint32W(self.dc, &wide, &mut size);
            let more = if align.contains(DT_WORDBREAK) { DRAW_TEXT_FORMAT(0) } else { DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS };
            DrawTextW(self.dc, &mut wide, &mut self.scale(r), align | more | DT_NOPREFIX);
        }
        size.cx * 96 / self.dpi + 1
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, GetStockObject(SYSTEM_FONT));
            for f in self.fonts {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}

fn draw(u: &mut Ui, dc: HDC) {
    let c = if u.dark { &DARK } else { &LIGHT };
    let g = Canvas::new(dc, u.dpi);
    let (n, now) = (u.items.len(), Instant::now());
    let bottom = height(n);
    g.fill(rect(0, 0, WIDTH, bottom), c.line);
    let px = |v: i32| (v * u.dpi + 48) / 96;
    unsafe {
        SetDCBrushColor(dc, color(c.back));
        FillRect(dc, &rect(1, 1, px(WIDTH) - 1, px(bottom) - 1), HBRUSH(GetStockObject(DC_BRUSH).0));
    }
    let shade = |h| if u.hover == Some(h) { c.hover } else { c.button };
    let button_text = |h, key| {
        let r = button(n, h);
        g.rounded(r, shade(h));
        g.text(t(u.lang, key), r, BODY, c.text, DT_CENTER);
    };
    let (title, period, switch) =
        if u.past { (Key::History, Key::HistoryPeriod, Key::Back) } else { (Key::Title, Key::Period, Key::History) };
    g.text(t(u.lang, title), rect(16, 10, WIDTH - 120, 34), TITLE, c.text, DT_LEFT);
    let range = if n > MAX_ROWS { format!("{}–{} / {n}  ·  ", u.scroll + 1, (u.scroll + MAX_ROWS).min(n)) } else { String::new() };
    g.text(&(range + t(u.lang, period)), rect(16, 34, WIDTH - 116, 52), SMALL, c.dim, DT_LEFT);
    button_text(Hit::Switch, switch);
    if n == 0 {
        let (title, hint) = match (u.past, u.history_on()) {
            (false, _) => (Key::Empty, Key::EmptyHint),
            (true, true) => (Key::HistoryEmpty, Key::HistoryEmptyHint),
            (true, false) => (Key::HistoryOff, Key::HistoryOffHint),
        };
        g.text(t(u.lang, title), rect(16, HEAD + 6, WIDTH - 16, HEAD + 32), NAME, c.text, DT_LEFT);
        g.text(t(u.lang, hint), rect(16, HEAD + 36, WIDTH - 16, HEAD + 96), BODY, c.soft, DT_LEFT | DT_WORDBREAK);
        if title == Key::HistoryOff {
            button_text(Hit::TurnOn, Key::TurnOn);
        }
        return;
    }
    for i in u.scroll..n.min(u.scroll + MAX_ROWS) {
        let e = u.items[i].clone();
        let y = HEAD + ROW * (i - u.scroll) as i32;
        if i == u.chosen {
            g.rounded(rect(8, y, WIDTH - 8, y + ROW), c.chosen);
        }
        let kind = c.kinds[match e.kind {
            Kind::Console => 0,
            Kind::Sound => 1,
            Kind::Focus => 2,
            Kind::Microphone => 3,
            Kind::Camera => 4,
            Kind::Startup => 5,
            Kind::Internet => 6,
        }];
        let path = match &e.culprit {
            Culprit::App { path, .. } => path.clone(),
            Culprit::Task { .. } => Some(r"C:\Windows\System32\taskschd.msc".into()),
            _ => None,
        };
        let icon = path.and_then(|p| u.file_icon(&p));
        match icon {
            Some(icon) => {
                let _ = unsafe { DrawIconEx(dc, u.px(20), u.px(y + 15), icon, u.px(32), u.px(32), 0, None, DI_NORMAL) };
            }
            None => {
                g.rounded(rect(20, y + 15, 52, y + 47), c.button);
                let sign = match &e.culprit {
                    Culprit::App { name, .. } | Culprit::Task { name, .. } => name.chars().take(1).collect::<String>().to_uppercase(),
                    Culprit::SystemSound => "♪".into(),
                    Culprit::Unknown => "?".into(),
                };
                g.text(&sign, rect(20, y + 15, 52, y + 47), TITLE, c.soft, DT_CENTER);
            }
        }
        let ago = if u.past { clock(u.lang, e.time, SystemTime::now()) } else { when(u.lang, now.saturating_duration_since(e.until)) };
        let used = g.text(&ago, rect(WIDTH - 120, y + 9, WIDTH - 20, y + 30), SMALL, c.dim, DT_RIGHT);
        g.text(&who(u.lang, &e.culprit), rect(66, y + 9, WIDTH - 32 - used, y + 30), NAME, c.text, DT_LEFT);
        g.fill(rect(66, y + 37, 74, y + 45), kind);
        let times = if e.count > 1 { format!("  ×{}", e.count) } else { String::new() };
        g.text(&format!("{}{times}", what(u.lang, e.kind)), rect(81, y + 31, WIDTH - 20, y + 50), BODY, c.soft, DT_LEFT);
        g.text(&e.chain.join(" → "), rect(66, y + 50, WIDTH - 20, y + 67), SMALL, c.dim, DT_LEFT);
        if let Some(v) = &e.trust {
            let (line, odd) = text::trust(u.lang, v);
            let (sign, ink) = if odd { ("⚠ ", c.warn) } else { ("", c.dim) };
            g.text(&format!("{sign}{line}"), rect(66, y + 67, WIDTH - 20, y + 84), SMALL, ink, DT_LEFT);
        }
    }
    let e = &u.items[u.chosen];
    let program = e.culprit.file().and_then(|p| explain(u.lang, p, e.trust.as_ref()));
    // Advice only where it can be followed: the history knows no files to look up.
    let odd = program.is_none() && e.culprit.file().is_some() && e.trust.as_ref().is_some_and(Trust::is_odd);
    let advice = odd.then(|| t(u.lang, Key::AboutOdd));
    let note = [program, Some(text::about(u.lang, e.kind)), advice].into_iter().flatten().collect::<Vec<_>>().join("\n");
    let y = bottom - FOOT - NOTE;
    g.fill(rect(16, y + 5, WIDTH - 16, y + 6), c.line);
    g.text(&note, rect(16, y + 13, WIDTH - 16, y + NOTE + 4), SMALL, c.soft, DT_LEFT | DT_WORDBREAK);
    let shade = |h| if u.hover == Some(h) { c.hover } else { c.button };
    let r = button(n, Hit::Copy);
    let copied = u.copied.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
    g.rounded(r, shade(Hit::Copy));
    g.text(t(u.lang, if copied { Key::Copied } else { Key::Copy }), r, BODY, c.text, DT_CENTER);
    let chosen = &u.items[u.chosen];
    let also = [(Hit::Open, open_label(chosen)), (Hit::Search, chosen.culprit.file().map(|_| Key::Search))];
    for (h, key) in also.into_iter().filter_map(|(h, k)| Some((h, k?))) {
        let r = button(n, h);
        g.rounded(r, shade(h));
        g.text(t(u.lang, key), r, BODY, c.text, DT_CENTER);
    }
}

fn open_label(e: &Event) -> Option<Key> {
    match &e.culprit {
        Culprit::App { path: Some(_), .. } => Some(Key::OpenFolder),
        Culprit::Task { .. } => Some(Key::OpenTasks),
        _ => None,
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        // Draw off screen first so that nothing flickers.
        let mem = CreateCompatibleDC(Some(dc));
        let bmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
        let old = SelectObject(mem, bmp.into());
        with(|u| draw(u, mem));
        let _ = BitBlt(dc, 0, 0, r.right, r.bottom, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

// ---- Opening, closing, acting -------------------------------------------------------------

/// Bottom right corner of the screen the mouse is on.
fn place(hwnd: HWND, show: bool) {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // While open, stay on the same screen.
        let monitor = if show { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) } else { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let (w, h, gap) = with(|u| {
            u.dpi = u.fixed_dpi.unwrap_or(dx as i32);
            (u.px(WIDTH), u.px(height(u.items.len())), u.px(12))
        });
        let area = info.rcWork;
        let flags = if show { SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), area.right - w - gap, area.bottom - h - gap, w, h, flags);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn open(hwnd: HWND) {
    let first = with(|u| {
        u.dark = u.theme.unwrap_or_else(|| {
            read_number(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")) == Some(0)
        });
        u.show_past(false);
        u.items.first().map(|e| summary(u.lang, e, Instant::now(), false)).unwrap_or_else(|| t(u.lang, Key::Empty).into())
    });
    unsafe {
        // The window title is not visible, but screen readers announce it.
        let _ = SetWindowTextW(hwnd, &HSTRING::from(first));
        place(hwnd, true);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(Some(hwnd), REFRESH, 500, None);
    }
}

fn close(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), REFRESH);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    with(|u| {
        u.closed = Some(Instant::now());
        u.items.clear();
        u.drop_icons();
    });
}

fn refresh(hwnd: HWND) {
    let resized = with(|u| {
        let before = u.items.len();
        u.load();
        height(before) != height(u.items.len())
    });
    if resized {
        place(hwnd, false);
    }
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn put_on_clipboard(owner: Option<HWND>, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(owner).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut done = false;
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(mem).cast::<u16>();
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(mem);
            // On success the clipboard owns the memory.
            done = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_ok();
            if !done {
                let _ = GlobalFree(Some(mem));
            }
        }
        let _ = CloseClipboard();
        done
    }
}

fn copy(hwnd: HWND) {
    let Some(text) = with(|u| u.items.get(u.chosen).map(|e| summary(u.lang, e, Instant::now(), u.past))) else { return };
    if put_on_clipboard(Some(hwnd), &text) {
        with(|u| u.copied = Some(Instant::now()));
    }
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn open_place(hwnd: HWND) {
    let Some(culprit) = with(|u| u.items.get(u.chosen).map(|e| e.culprit.clone())) else { return };
    let (file, args) = match culprit {
        Culprit::App { path: Some(p), .. } => ("explorer.exe".to_owned(), format!("/select,\"{p}\"")),
        Culprit::Task { .. } => ("taskschd.msc".to_owned(), String::new()),
        _ => return,
    };
    close(hwnd);
    unsafe { ShellExecuteW(None, None, &HSTRING::from(file), &HSTRING::from(args), None, SW_SHOWNORMAL) };
}

/// Opens the web page about this exact file. Only its fingerprint leaves the PC.
fn search(hwnd: HWND) {
    let Some(path) = with(|u| u.items.get(u.chosen).and_then(|e| e.culprit.file().map(str::to_owned))) else { return };
    close(hwnd);
    // Large files take a moment.
    std::thread::spawn(move || {
        if let Some(print) = fingerprint(&path) {
            let page = HSTRING::from(format!("https://www.virustotal.com/gui/file/{print}"));
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                ShellExecuteW(None, None, &page, None, None, SW_SHOWNORMAL);
            }
        }
    });
}

fn switch(hwnd: HWND) {
    with(|u| u.show_past(!u.past));
    place(hwnd, false);
}

fn keep_history(on: bool) {
    with(|u| u.shared.history.lock().unwrap().on = on);
    if !with(|u| u.demo) {
        write_number(w!("History"), on as u32);
    }
}

// ---- Settings ----------------------------------------------------------------------------

fn read_number(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut len) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut len)) };
    (r == ERROR_SUCCESS).then_some(v)
}

fn write_number(name: PCWSTR, v: u32) {
    let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, SETTINGS, name, REG_DWORD.0, Some((&raw const v).cast()), 4) };
}

fn starts_with_windows(key: PCWSTR) -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("whatwasthat"), RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

fn set_start_with_windows(key: PCWSTR, on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, w!("whatwasthat"));
        } else if let Ok(exe) = std::env::current_exe() {
            let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, w!("whatwasthat"), REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2);
        }
    }
}

/// False if another program already uses it. The previous shortcut then stays.
fn set_shortcut(hwnd: HWND, i: u32) -> bool {
    let old = with(|u| u.shortcut);
    let register = |i: u32| match SHORTCUTS.get(i as usize) {
        Some((_, mods, key)) => unsafe { RegisterHotKey(Some(hwnd), HOTKEY, *mods | MOD_NOREPEAT, key.0 as u32) }.is_ok(),
        None => true,
    };
    let _ = unsafe { UnregisterHotKey(Some(hwnd), HOTKEY) };
    if register(i) {
        with(|u| u.shortcut = i);
        return true;
    }
    if old != i {
        register(old);
    }
    false
}

// ---- Tray --------------------------------------------------------------------------------

fn wide<const N: usize>(s: &str) -> [u16; N] {
    let mut out = [0; N];
    for (o, c) in out[..N - 1].iter_mut().zip(s.encode_utf16()) {
        *o = c;
    }
    out
}

fn tray(hwnd: HWND, action: NOTIFY_ICON_MESSAGE, balloon: Option<String>) {
    let (icon, tip) = with(|u| {
        let shortcut = SHORTCUTS.get(u.shortcut as usize).map(|s| format!("  ({})", s.0)).unwrap_or_default();
        (u.icon.0 as usize, format!("{}{shortcut}", t(u.lang, Key::Title)))
    });
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: MSG_TRAY,
        hIcon: HICON(icon as _),
        szTip: wide(&tip),
        ..Default::default()
    };
    if let Some(text) = balloon {
        d.uFlags |= NIF_INFO;
        d.szInfo = wide(&text);
        d.szInfoTitle = wide("whatwasthat");
        // Our own notification must not show up as a mystery sound.
        d.dwInfoFlags = NIIF_USER | NIIF_NOSOUND;
    }
    unsafe {
        let _ = Shell_NotifyIconW(action, &d);
        if action == NIM_ADD {
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }
}

/// A program will now start with Windows. That is worth interrupting for.
fn alert(hwnd: HWND) {
    let Some(text) = with(|u| {
        let all: Vec<Event> = u.shared.alerts.lock().unwrap().drain(..).collect();
        let lines: Vec<String> = all
            .iter()
            .map(|e| {
                let about = e.trust.as_ref().map(|v| format!(". {}", text::trust(u.lang, v).0)).unwrap_or_default();
                format!("{}: {}{about}", what(u.lang, e.kind), who(u.lang, &e.culprit))
            })
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }) else {
        return;
    };
    tray(hwnd, NIM_MODIFY, Some(text));
}

fn say(hwnd: HWND, key: Key, with_shortcut: bool) {
    let text = with(|u| {
        let s = SHORTCUTS.get(u.shortcut as usize).filter(|_| with_shortcut).map(|s| format!(" {}", s.0)).unwrap_or_default();
        format!("{}{s}", t(u.lang, key))
    });
    tray(hwnd, NIM_MODIFY, Some(text));
}

fn menu(hwnd: HWND) {
    let (lang, shortcut) = with(|u| Some((u.lang, u.shortcut))).unwrap_or((Lang::En, 0));
    let label = |k| HSTRING::from(t(lang, k));
    let tick = |on| if on { MF_CHECKED } else { MF_STRING };
    let picked = unsafe {
        let (Ok(m), Ok(sub)) = (CreatePopupMenu(), CreatePopupMenu()) else { return };
        for (i, s) in SHORTCUTS.iter().enumerate() {
            let _ = AppendMenuW(sub, tick(i as u32 == shortcut), 100 + i, &HSTRING::from(s.0));
        }
        let _ = AppendMenuW(sub, tick(shortcut == NO_SHORTCUT), 100 + NO_SHORTCUT as usize, &label(Key::MenuNoShortcut));
        let _ = AppendMenuW(m, MF_STRING, 1, &label(Key::MenuOpen));
        let _ = SetMenuDefaultItem(m, 1, 0);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, &label(Key::MenuShortcut));
        let _ = AppendMenuW(m, tick(starts_with_windows(RUN_KEY)), 2, &label(Key::MenuStartup));
        let _ = AppendMenuW(m, tick(with(|u| u.history_on())), 5, &label(Key::MenuHistory));
        let _ = AppendMenuW(m, MF_STRING, 6, &label(Key::MenuDelete));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, 3, &label(Key::MenuAbout));
        let _ = AppendMenuW(m, MF_STRING, 4, &label(Key::MenuQuit));
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu would not close when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None).0 as u32;
        let _ = DestroyMenu(m);
        picked
    };
    match picked {
        1 => open(hwnd),
        2 => set_start_with_windows(RUN_KEY, !starts_with_windows(RUN_KEY)),
        3 => {
            let title = HSTRING::from(format!("whatwasthat {VERSION}"));
            unsafe { MessageBoxW(Some(hwnd), &label(Key::About), &title, MB_OK | MB_SETFOREGROUND) };
        }
        4 => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        5 => keep_history(!with(|u| u.history_on())),
        6 => {
            let style = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND;
            if unsafe { MessageBoxW(Some(hwnd), &label(Key::AskDelete), w!("whatwasthat"), style) } == IDYES {
                with(|u| u.shared.history.lock().unwrap().delete());
            }
        }
        100.. => {
            if set_shortcut(hwnd, picked - 100) {
                write_number(w!("Shortcut"), picked - 100);
                tray(hwnd, NIM_MODIFY, None);
            } else {
                say(hwnd, Key::ShortcutTaken, false);
            }
        }
        _ => {}
    }
}

// ---- Window ------------------------------------------------------------------------------

fn point(l: LPARAM) -> (i32, i32) {
    let dpi = with(|u| u.dpi).max(96);
    let part = |v: isize| (v & 0xFFFF) as i16 as i32 * 96 / dpi;
    (part(l.0), part(l.0 >> 16))
}

fn under(l: LPARAM) -> Option<Hit> {
    let (x, y) = point(l);
    with(|u| hit(u.items.len(), u.scroll, x, y))
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let redraw = || {
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    };
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if wp.0 == REFRESH => refresh(hwnd),
        WM_HOTKEY | MSG_OPEN => {
            if msg == WM_HOTKEY && unsafe { IsWindowVisible(hwnd) }.as_bool() {
                close(hwnd)
            } else {
                open(hwnd)
            }
        }
        MSG_TRAY => match lp.0 as u32 & 0xFFFF {
            NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => {
                // The click that lands on the icon has just closed the window by taking the focus.
                let just_closed = with(|u| u.closed.is_some_and(|t| t.elapsed() < Duration::from_millis(400)));
                if !just_closed {
                    open(hwnd);
                }
            }
            WM_CONTEXTMENU => menu(hwnd),
            _ => {}
        },
        MSG_ALERT => alert(hwnd),
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
            if !with(|u| u.demo) && unsafe { IsWindowVisible(hwnd) }.as_bool() {
                close(hwnd);
            }
        }
        WM_KEYDOWN => {
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            match VIRTUAL_KEY(wp.0 as u16) {
                VK_ESCAPE => close(hwnd),
                VK_DOWN => with(|u| u.choose(u.chosen + 1)),
                VK_UP => with(|u| u.choose(u.chosen.saturating_sub(1))),
                VK_C if ctrl => copy(hwnd),
                VK_TAB => switch(hwnd),
                VK_NEXT => with(|u| u.choose(u.chosen + MAX_ROWS)),
                VK_PRIOR => with(|u| u.choose(u.chosen.saturating_sub(MAX_ROWS))),
                VK_RETURN => open_place(hwnd),
                _ => {}
            }
            redraw();
        }
        WM_MOUSEWHEEL => {
            let up = (wp.0 >> 16) as u16 as i16 > 0;
            with(|u| {
                let most = u.items.len().saturating_sub(MAX_ROWS);
                u.scroll = if up { u.scroll.saturating_sub(1) } else { (u.scroll + 1).min(most) };
            });
            redraw();
        }
        WM_MOUSEMOVE => {
            let h = under(lp).filter(|h| !matches!(h, Hit::Row(_)));
            if with(|u| std::mem::replace(&mut u.hover, h) != h) {
                redraw();
            }
        }
        WM_LBUTTONDOWN => {
            match under(lp) {
                Some(Hit::Row(i)) => with(|u| u.choose(i)),
                Some(Hit::Copy) => copy(hwnd),
                Some(Hit::Open) => open_place(hwnd),
                Some(Hit::Search) => search(hwnd),
                Some(Hit::Switch) => switch(hwnd),
                Some(Hit::TurnOn) if with(|u| u.past && !u.history_on()) => keep_history(true),
                Some(Hit::TurnOn) => {}
                None => {}
            }
            redraw();
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            if unsafe { IsWindowVisible(hwnd) }.as_bool() {
                place(hwnd, false);
            }
        }
        WM_ENDSESSION if wp.0 != 0 => with(|u| u.shared.finish()),
        WM_DESTROY => {
            with(|u| u.shared.finish());
            tray(hwnd, NIM_DELETE, None);
            unsafe { PostQuitMessage(0) };
        }
        // Explorer restarted and forgot all icons.
        _ if msg == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } => tray(hwnd, NIM_ADD, None),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn sample(shared: &Shared) {
    let now = Instant::now();
    let add = |secs, kind, culprit, chain: &[&str], count, trust| {
        let at = now.checked_sub(Duration::from_secs(secs)).unwrap_or(now);
        let chain = chain.iter().map(|c| c.to_string()).collect();
        let e = Event { at, until: at, count, trust, ..Event::new(kind, 0, culprit, chain) };
        shared.log.lock().unwrap().push(e);
    };
    let app = |name: &str, file: &str| Culprit::App { name: name.into(), path: Some(format!(r"C:\Windows\System32\{file}")) };
    let signed = |who: &str| Some(Trust { signature: Signature::Signed(who.into()), place: None });
    let odd = Some(Trust { signature: Signature::Unsigned, place: Some(Place::Temp) });
    add(3, Kind::Console, app("updater.exe", "mmc.exe"), &["updater.exe", "cmd.exe"], 1, odd);
    add(14, Kind::Microphone, app("Northwind Chat", "osk.exe"), &["NorthwindChat.exe"], 1, signed("Northwind Traders"));
    add(26, Kind::Console, Culprit::Task { name: "Nightly Cleanup".into(), path: None }, &["powershell.exe"], 4, None);
    add(2400, Kind::Startup, app("Contoso Sync", "mstsc.exe"), &["ContosoSync.exe"], 1, signed("Contoso Ltd"));
    add(4000, Kind::Internet, app("The curl executable", "curl.exe"), &["ContosoSync.exe", "curl.exe"], 1, signed("Microsoft Windows"));
}

/// `%LOCALAPPDATA%\whatwasthat`
fn data_folder() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("whatwasthat"))
}

pub fn run(args: Vec<String>) {
    let has = |a: &str| args.iter().any(|x| x == a);
    let demo = has("--demo");
    let value = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)).map(String::as_str);
    let fixed_dpi = value("--scale").and_then(|v| v.parse::<i32>().ok()).map(|v| v.clamp(100, 400) * 96 / 100);
    let lang = match value("--lang") {
        Some("tr") => Lang::Tr,
        Some(_) => Lang::En,
        None if unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF == 0x1F => Lang::Tr,
        None => Lang::En,
    };
    // A copy with its own folder runs next to the normal one, without shortcut and settings.
    let apart = value("--data").map(PathBuf::from);
    let class = match (&apart, demo) {
        (Some(_), _) => w!("whatwasthat_apart"),
        (None, true) => w!("whatwasthat_demo"),
        _ => w!("whatwasthat"),
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _one = CreateMutexW(None, false, class);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Already running: starting it again just opens the list.
            if let Ok(h) = FindWindowW(class, None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(h), MSG_OPEN, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let icon = LoadImageW(
            Some(inst),
            PCWSTR(1 as _),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        );
        let icon = HICON(icon.map(|h| h.0).unwrap_or_default());
        let wc = WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            w!("whatwasthat"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(inst),
            None,
        ) else {
            return;
        };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), 4);
        let keep = apart.is_some() || read_number(SETTINGS, w!("History")) == Some(1);
        let shared = if demo { watch::idle() } else { watch::start(apart.clone().or_else(data_folder), keep) };
        let theme = if has("--dark") {
            Some(true)
        } else if has("--light") {
            Some(false)
        } else {
            None
        };
        UI.set(Some(Ui {
            shared: shared.clone(),
            icon,
            lang,
            theme,
            dark: false,
            dpi: 96,
            fixed_dpi,
            items: vec![],
            chosen: 0,
            scroll: 0,
            hover: None,
            copied: None,
            closed: None,
            icons: HashMap::new(),
            shortcut: NO_SHORTCUT,
            demo,
            past: false,
        }));
        if demo {
            if !has("--empty") {
                sample(&shared);
            }
            open(hwnd);
            if let Some(i) = value("--row").and_then(|v| v.parse().ok()) {
                with(|u| u.choose(i));
            }
            if has("--history") {
                switch(hwnd);
            }
        } else if apart.is_some() {
            tray(hwnd, NIM_ADD, None);
            shared.send_alerts_to(hwnd, MSG_ALERT);
        } else {
            let wanted = read_number(SETTINGS, w!("Shortcut")).unwrap_or(0);
            let ok = set_shortcut(hwnd, wanted);
            tray(hwnd, NIM_ADD, None);
            if !ok {
                say(hwnd, Key::ShortcutTaken, false);
            } else if read_number(SETTINGS, w!("Welcomed")).is_none() {
                say(hwnd, Key::Welcome, true);
                write_number(w!("Welcomed"), 1);
            }
            shared.send_alerts_to(hwnd, MSG_ALERT);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_land_on_the_right_row() {
        assert_eq!(hit(3, 0, 100, HEAD), Some(Hit::Row(0)));
        assert_eq!(hit(3, 0, 100, HEAD + ROW * 3 - 1), Some(Hit::Row(2)));
        assert_eq!(hit(9, 2, 100, HEAD), Some(Hit::Row(2)));
        assert_eq!(hit(3, 0, 100, HEAD + ROW * 3 + 5), None, "the explanation is not a row");
        assert_eq!(hit(3, 0, 100, HEAD - 1), None);
        assert_eq!(hit(0, 0, 200, HEAD + 5), None);
        assert_eq!(hit(0, 0, 20, HEAD + 110), Some(Hit::TurnOn));
    }

    #[test]
    fn buttons_are_found_and_stay_inside_the_window() {
        for n in [1, 6, 20] {
            for h in [Hit::Copy, Hit::Open, Hit::Search, Hit::Switch] {
                let r = button(n, h);
                assert_eq!(hit(n, 0, r.left, r.top), Some(h));
                assert!(r.right < WIDTH && r.bottom < height(n));
            }
        }
    }

    #[test]
    fn starting_with_windows_can_be_switched_on_and_off() {
        // A key of its own: the real one is the developer's business.
        let key = w!("Software\\whatwasthat-test");
        assert!(!starts_with_windows(key));
        set_start_with_windows(key, true);
        assert!(starts_with_windows(key));
        set_start_with_windows(key, false);
        assert!(!starts_with_windows(key));
        let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key) };
    }

    #[test]
    fn copied_text_arrives_on_the_clipboard() {
        use windows::Win32::System::StationsAndDesktops::*;
        unsafe {
            // A window station of its own has its own clipboard, so the real one is left alone.
            let before = GetProcessWindowStation().unwrap();
            let own = CreateWindowStationW(None, 0, 0x37F, None).unwrap();
            SetProcessWindowStation(own).unwrap();
            let copied = put_on_clipboard(None, "Güncelleyici → cmd.exe");
            let _ = OpenClipboard(None);
            let text = GetClipboardData(CF_UNICODETEXT).map(|h| {
                let p = GlobalLock(HGLOBAL(h.0)).cast::<u16>();
                let text = PCWSTR(p).to_string().unwrap();
                let _ = GlobalUnlock(HGLOBAL(h.0));
                text
            });
            let _ = CloseClipboard();
            SetProcessWindowStation(before).unwrap();
            assert!(copied);
            assert_eq!(text.unwrap(), "Güncelleyici → cmd.exe");
        }
    }

    #[test]
    fn long_text_is_cut_but_always_ends() {
        let w: [u16; 4] = wide("abcdef");
        assert_eq!(w, [97, 98, 99, 0]);
    }
}
