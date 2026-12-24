//! Notices which program starts making noise. Never touches the audio itself, only its level.

use crate::event::Kind;
use crate::watch::{Raw, Shared};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::{BOOL, GUID, Interface, PCWSTR, Ref, Result, implement};

/// About -60 dB. Below this nobody hears anything.
const AUDIBLE: f32 = 0.001;
/// Shorter pauses belong to the same sound.
pub const PAUSE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct SoundTracker {
    last: HashMap<u32, Instant>,
}

impl SoundTracker {
    /// `pid` is audible now. True if this is a new sound rather than the same one going on.
    pub fn hear(&mut self, pid: u32, now: Instant) -> bool {
        self.last.insert(pid, now).is_none_or(|t| now.duration_since(t) >= PAUSE)
    }
}

enum Msg {
    Wake,
    New(IAudioSessionControl),
}
// Every thread that touches these objects is in the multithreaded apartment.
unsafe impl Send for Msg {}

#[implement(IAudioSessionNotification)]
struct OnNew(Sender<Msg>);
impl IAudioSessionNotification_Impl for OnNew_Impl {
    fn OnSessionCreated(&self, s: Ref<IAudioSessionControl>) -> Result<()> {
        if let Some(s) = s.as_ref() {
            let _ = self.0.send(Msg::New(s.clone()));
        }
        Ok(())
    }
}

struct Status {
    active: AtomicBool,
    ended: AtomicBool,
}

#[implement(IAudioSessionEvents)]
struct OnState(Arc<Status>, Sender<Msg>);
impl IAudioSessionEvents_Impl for OnState_Impl {
    fn OnStateChanged(&self, s: AudioSessionState) -> Result<()> {
        self.0.active.store(s == AudioSessionStateActive, Relaxed);
        self.0.ended.store(s == AudioSessionStateExpired, Relaxed);
        let _ = self.1.send(Msg::Wake);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.0.ended.store(true, Relaxed);
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}

struct Session {
    control: IAudioSessionControl2,
    meter: IAudioMeterInformation,
    events: IAudioSessionEvents,
    status: Arc<Status>,
    pid: u32,
    system: bool,
}

impl Session {
    fn new(s: IAudioSessionControl, tx: &Sender<Msg>) -> Result<Self> {
        unsafe {
            let control: IAudioSessionControl2 = s.cast()?;
            let status = Arc::new(Status { active: AtomicBool::new(false), ended: AtomicBool::new(false) });
            let events: IAudioSessionEvents = OnState(status.clone(), tx.clone()).into();
            control.RegisterAudioSessionNotification(&events)?;
            // Read the state after registering, so that no change falls in between.
            status.active.store(control.GetState()? == AudioSessionStateActive, Relaxed);
            let system = control.IsSystemSoundsSession() == S_OK;
            Ok(Self { meter: s.cast()?, pid: if system { 0 } else { control.GetProcessId()? }, system, control, events, status })
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { self.control.UnregisterAudioSessionNotification(&self.events) };
    }
}

struct Device {
    manager: IAudioSessionManager2,
    on_new: IAudioSessionNotification,
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.on_new) };
    }
}

fn device_ids(e: &IMMDeviceEnumerator) -> Result<Vec<String>> {
    unsafe {
        let list = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..list.GetCount()?)
            .map(|i| {
                let id = list.Item(i)?.GetId()?;
                let text = String::from_utf16_lossy(id.as_wide());
                CoTaskMemFree(Some(id.0.cast()));
                Ok(text)
            })
            .collect()
    }
}

fn attach(e: &IMMDeviceEnumerator, tx: &Sender<Msg>, sessions: &mut Vec<Session>) -> Result<Vec<Device>> {
    unsafe {
        let list = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for i in 0..list.GetCount()? {
            let Ok(manager) = list.Item(i)?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let on_new: IAudioSessionNotification = OnNew(tx.clone()).into();
            manager.RegisterSessionNotification(&on_new)?;
            // Windows only starts notifying once the list has been read.
            let known = manager.GetSessionEnumerator()?;
            for k in 0..known.GetCount()? {
                sessions.extend(known.GetSession(k).and_then(|s| Session::new(s, tx)));
            }
            out.push(Device { manager, on_new });
        }
        Ok(out)
    }
}

fn listen(shared: &Shared) -> Result<()> {
    let enumerator: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let mut tracker = SoundTracker::default();
    loop {
        // Headphones plugged in, screen speakers gone: start over with the new set of devices.
        let ids = device_ids(&enumerator)?;
        let (tx, rx) = channel();
        let mut sessions = Vec::new();
        let _devices = attach(&enumerator, &tx, &mut sessions)?;
        let mut checked = Instant::now();
        loop {
            let active = sessions.iter().any(|s| s.status.active.load(Relaxed));
            let mut msg = rx.recv_timeout(Duration::from_millis(if active { 50 } else { 2000 })).ok();
            while let Some(m) = msg {
                if let Msg::New(s) = m {
                    sessions.extend(Session::new(s, &tx));
                }
                msg = rx.try_recv().ok();
            }
            sessions.retain(|s| !s.status.ended.load(Relaxed));
            let now = Instant::now();
            for s in sessions.iter().filter(|s| s.status.active.load(Relaxed)) {
                if unsafe { s.meter.GetPeakValue() }.unwrap_or(0.0) < AUDIBLE {
                    continue;
                }
                if tracker.hear(s.pid, now) {
                    let chain = if s.system { Vec::new() } else { shared.chain(s.pid) };
                    shared.report(Raw { at: now, kind: Kind::Sound, pid: s.pid, chain, system: s.system });
                } else {
                    shared.log.lock().unwrap().still_sounding(s.pid, now);
                }
            }
            if checked.elapsed() >= Duration::from_secs(2) {
                checked = now;
                if device_ids(&enumerator)? != ids {
                    break;
                }
            }
        }
    }
}

pub fn start(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        loop {
            // Fails while there is no working sound device. Try again later.
            let _ = listen(&shared);
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_pause_is_the_same_sound() {
        let (mut t, now) = (SoundTracker::default(), Instant::now());
        let ms = Duration::from_millis;
        assert!(t.hear(1, now));
        assert!(!t.hear(1, now + ms(999)));
        assert!(t.hear(2, now + ms(999)));
        assert!(t.hear(1, now + ms(1999)));
    }
}
