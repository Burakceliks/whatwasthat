//! Decides why a window came to the front.
//!
//! Privacy: only *when* a click or Alt/Win/Enter last happened is kept, never which key.

use std::collections::VecDeque;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

/// A switch this soon after a click or Alt/Win/Enter is the user's own.
pub const INPUT_WINDOW: Duration = Duration::from_millis(700);
/// Programs started from the shell may take this long to show their window.
pub const LAUNCH_WINDOW: Duration = Duration::from_secs(15);
/// A program that starts this soon after a click or Enter was started by the user.
const START_DELAY: Duration = Duration::from_millis(1500);
/// How far back clicks matter: slow programs may need this long to appear.
const HISTORY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusCause {
    User,
    SameApp,
    Shell,
    Returned,
    Launched,
    Spontaneous,
}

#[derive(Debug, Clone)]
pub struct FocusContext {
    pub since_input: Option<Duration>,
    pub same_process: bool,
    pub is_shell: bool,
    pub previous_gone: bool,
    pub parent_is_shell: bool,
    pub process_age: Option<Duration>,
    /// It, or the program that started it, began right after a click or Enter.
    pub started_by_input: bool,
}

pub fn classify(c: &FocusContext) -> FocusCause {
    if c.same_process {
        FocusCause::SameApp
    } else if c.is_shell {
        FocusCause::Shell
    } else if c.since_input.is_some_and(|t| t <= INPUT_WINDOW) {
        FocusCause::User
    } else if c.previous_gone {
        FocusCause::Returned
    } else if c.started_by_input || (c.parent_is_shell && c.process_age.is_some_and(|t| t <= LAUNCH_WINDOW)) {
        FocusCause::Launched
    } else {
        FocusCause::Spontaneous
    }
}

#[derive(Default)]
pub struct InputWatch {
    times: VecDeque<Instant>,
}

impl InputWatch {
    /// Call often: Windows only reports "pressed since the last call".
    pub fn poll(&mut self) {
        // Left, right, middle button; Enter; Alt; both Windows keys.
        const KEYS: [i32; 7] = [0x01, 0x02, 0x04, 0x0D, 0x12, 0x5B, 0x5C];
        let mut pressed = false;
        for key in KEYS {
            // No early exit: every key's "pressed since" bit must be cleared.
            pressed |= unsafe { GetAsyncKeyState(key) } != 0;
        }
        if pressed {
            self.note(Instant::now());
        }
    }

    fn note(&mut self, now: Instant) {
        self.times.push_back(now);
        while self.times.front().is_some_and(|t| now.duration_since(*t) > HISTORY) {
            self.times.pop_front();
        }
    }

    pub fn since_input(&self) -> Option<Duration> {
        self.times.back().map(|t| t.elapsed())
    }

    /// Was there a click or Enter just before something that is now `age` old began?
    pub fn preceded(&self, now: Instant, age: Duration) -> bool {
        // Inputs are noticed up to one poll late, so allow a little after the start as well.
        let slack = Duration::from_millis(100);
        age <= HISTORY
            && self.times.iter().any(|t| {
                let ago = now.duration_since(*t);
                ago + slack >= age && ago <= age + START_DELAY
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> FocusContext {
        FocusContext {
            since_input: None,
            same_process: false,
            is_shell: false,
            previous_gone: false,
            parent_is_shell: false,
            process_age: Some(Duration::from_secs(600)),
            started_by_input: false,
        }
    }

    #[test]
    fn nothing_explains_it() {
        assert_eq!(classify(&quiet()), FocusCause::Spontaneous);
    }

    #[test]
    fn recent_click_is_the_user() {
        let c = FocusContext { since_input: Some(Duration::from_millis(700)), ..quiet() };
        assert_eq!(classify(&c), FocusCause::User);
    }

    #[test]
    fn old_click_does_not_excuse_it() {
        let c = FocusContext { since_input: Some(Duration::from_millis(701)), ..quiet() };
        assert_eq!(classify(&c), FocusCause::Spontaneous);
    }

    #[test]
    fn focus_falls_back_when_the_front_window_closes() {
        let c = FocusContext { previous_gone: true, ..quiet() };
        assert_eq!(classify(&c), FocusCause::Returned);
    }

    #[test]
    fn slow_program_the_user_started() {
        let c = FocusContext { parent_is_shell: true, process_age: Some(Duration::from_secs(15)), ..quiet() };
        assert_eq!(classify(&c), FocusCause::Launched);
    }

    #[test]
    fn long_running_program_started_from_the_shell_is_not_excused() {
        let c = FocusContext { parent_is_shell: true, ..quiet() };
        assert_eq!(classify(&c), FocusCause::Spontaneous);
    }

    #[test]
    fn game_that_a_launcher_opens_slowly() {
        let c = FocusContext { started_by_input: true, ..quiet() };
        assert_eq!(classify(&c), FocusCause::Launched);
    }

    #[test]
    fn only_a_start_right_after_the_click_counts() {
        let (mut w, now) = (InputWatch::default(), Instant::now());
        let s = Duration::from_millis;
        w.note(now);
        let later = now + s(20_000);
        assert!(w.preceded(later, s(19_000)));
        assert!(!w.preceded(later, s(18_000)));
        assert!(!w.preceded(later, s(21_000)));
        assert!(!InputWatch::default().preceded(later, s(10)));
    }

    #[test]
    fn unknown_age_is_not_an_excuse() {
        let c = FocusContext { parent_is_shell: true, process_age: None, ..quiet() };
        assert_eq!(classify(&c), FocusCause::Spontaneous);
    }

    #[test]
    fn own_dialogs_and_the_shell_are_ignored() {
        assert_eq!(classify(&FocusContext { same_process: true, ..quiet() }), FocusCause::SameApp);
        assert_eq!(classify(&FocusContext { is_shell: true, ..quiet() }), FocusCause::Shell);
    }
}
