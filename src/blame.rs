//! Picks the program a person would call responsible, given a process and its ancestors.

use crate::process::ProcessInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Index into the chain.
    App(usize),
    /// Started by Windows on a schedule or on request; look for a task that ran this index.
    Task(usize),
    Unknown,
}

fn is(p: &ProcessInfo, names: &[&str]) -> bool {
    names.iter().any(|n| p.name.eq_ignore_ascii_case(n))
}

/// Tools that run someone else's commands. Naming them explains nothing.
pub fn is_go_between_name(file: &str) -> bool {
    [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "conhost.exe",
        "openconsole.exe",
        "windowsterminal.exe",
        "wscript.exe",
        "cscript.exe",
        "mshta.exe",
        "rundll32.exe",
        "regsvr32.exe",
        "bash.exe",
        "sh.exe",
    ]
    .iter()
    .any(|n| file.eq_ignore_ascii_case(n))
}

fn is_go_between(p: &ProcessInfo) -> bool {
    is_go_between_name(&p.name)
}

/// `chain[0]` did it; the rest are its ancestors, nearest first.
/// `console`: a console window appeared, so the program that opened it matters more than the one inside.
pub fn blame(chain: &[ProcessInfo], console: bool) -> Verdict {
    // An embedded browser belongs to the app around it.
    let Some(first) = chain.iter().position(|p| !is(p, &["msedgewebview2.exe"])) else { return Verdict::Unknown };
    if is(&chain[first], &["applicationframehost.exe"]) {
        return Verdict::Unknown;
    }
    if !console && !is_go_between(&chain[first]) {
        return Verdict::App(first);
    }
    let above = (first + 1..chain.len()).find(|&i| !is_go_between(&chain[i]));
    match above {
        None if is_go_between(&chain[first]) => Verdict::Unknown,
        None => Verdict::App(first),
        Some(i) if is(&chain[i], &["svchost.exe", "taskeng.exe"]) => Verdict::Task(i - 1),
        Some(i) if is(&chain[i], &["explorer.exe", "services.exe", "userinit.exe", "winlogon.exe", "wininit.exe"]) => Verdict::App(i - 1),
        Some(i) => Verdict::App(i),
    }
}

/// When no scheduled task fits: the program itself, unless it is only a go-between.
pub fn without_task(chain: &[ProcessInfo], i: usize) -> Verdict {
    if is_go_between(&chain[i]) { Verdict::Unknown } else { Verdict::App(i) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(names: &[&str]) -> Vec<ProcessInfo> {
        names.iter().map(|n| ProcessInfo { pid: 1, parent: 0, name: n.to_string(), path: None, started: 0 }).collect()
    }
    fn console(names: &[&str]) -> Verdict {
        blame(&chain(names), true)
    }
    fn other(names: &[&str]) -> Verdict {
        blame(&chain(names), false)
    }

    #[test]
    fn console_blames_the_app_that_opened_it() {
        assert_eq!(console(&["cmd.exe", "OneDriveSetup.exe", "explorer.exe"]), Verdict::App(1));
        assert_eq!(console(&["git.exe", "Code.exe", "explorer.exe"]), Verdict::App(1));
        assert_eq!(console(&["cmd.exe", "PowerShell.exe", "steam.exe"]), Verdict::App(2));
    }

    #[test]
    fn console_from_the_scheduler_needs_a_task_name() {
        assert_eq!(console(&["cmd.exe", "svchost.exe", "services.exe"]), Verdict::Task(0));
        assert_eq!(console(&["cmd.exe", "powershell.exe", "svchost.exe"]), Verdict::Task(1));
        assert_eq!(without_task(&chain(&["cmd.exe", "svchost.exe"]), 0), Verdict::Unknown);
        assert_eq!(without_task(&chain(&["updater.exe", "svchost.exe"]), 0), Verdict::App(0));
    }

    #[test]
    fn console_opened_by_the_user_or_a_service_blames_what_was_started() {
        assert_eq!(console(&["cmd.exe", "explorer.exe"]), Verdict::App(0));
        assert_eq!(console(&["cmd.exe", "agent.exe", "services.exe"]), Verdict::App(1));
    }

    #[test]
    fn missing_ancestor_is_never_guessed() {
        assert_eq!(console(&["cmd.exe"]), Verdict::Unknown);
        assert_eq!(console(&["cmd.exe", "powershell.exe"]), Verdict::Unknown);
        assert_eq!(console(&["tool.exe"]), Verdict::App(0));
        assert_eq!(console(&[]), Verdict::Unknown);
    }

    #[test]
    fn sound_and_focus_blame_the_program_itself() {
        assert_eq!(other(&["chrome.exe", "chrome.exe", "explorer.exe"]), Verdict::App(0));
        assert_eq!(other(&["steam.exe", "svchost.exe"]), Verdict::App(0));
    }

    #[test]
    fn embedded_browser_belongs_to_its_app() {
        assert_eq!(other(&["msedgewebview2.exe", "msedgewebview2.exe", "ms-teams.exe"]), Verdict::App(2));
        assert_eq!(other(&["msedgewebview2.exe"]), Verdict::Unknown);
    }

    #[test]
    fn script_making_a_sound_blames_whoever_ran_it() {
        assert_eq!(other(&["powershell.exe", "reminder.exe"]), Verdict::App(1));
        assert_eq!(other(&["powershell.exe", "svchost.exe"]), Verdict::Task(0));
    }

    #[test]
    fn store_app_frame_is_not_a_name() {
        assert_eq!(other(&["ApplicationFrameHost.exe", "svchost.exe"]), Verdict::Unknown);
    }
}
