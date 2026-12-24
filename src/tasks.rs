//! Finds which scheduled task started a program. Read-only.

use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::{IExecAction, ITaskFolder, ITaskService, TaskScheduler};
use windows::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
use windows::Win32::System::Variant::{VARIANT, VariantTimeToSystemTime};
use windows::core::{BSTR, Interface};

/// Task Scheduler stores whole seconds, and the program starts slightly later.
pub const TOLERANCE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct TaskRun {
    pub name: String,
    /// Folder and name, such as `\\Microsoft\\Office\\Updates`.
    pub place: String,
    pub exe: String,
    pub command: String,
    pub last_run: SystemTime,
}

/// `C:\Dir\Cmd.EXE`, quoted or not, becomes `cmd.exe`.
fn file_name(path: &str) -> String {
    let p = path.trim().trim_matches('"');
    p.rsplit(['\\', '/']).next().unwrap_or(p).to_ascii_lowercase()
}

/// Some tasks end in the account's security id. Drop it: it is noise, and it identifies the user.
pub fn tidy_name(name: &str) -> String {
    name.find("S-1-5-").map_or(name, |i| name[..i].trim_end_matches([' ', '-', '_', '{', '('])).to_owned()
}

/// Names a task only when exactly one fits. A wrong name is worse than none.
pub fn pick<'a>(tasks: &'a [TaskRun], exe: &str, started: SystemTime) -> Option<&'a str> {
    let exe = file_name(exe);
    let near = |t: SystemTime| match started.duration_since(t) {
        Ok(d) => d <= TOLERANCE,
        Err(e) => e.duration() <= TOLERANCE,
    };
    let mut fits = tasks.iter().filter(|t| t.exe == exe && near(t.last_run)).map(|t| t.name.as_str());
    let first = fits.next()?;
    fits.all(|n| n == first).then_some(first)
}

fn from_local_date(date: f64) -> Option<SystemTime> {
    unsafe {
        let (mut local, mut utc, mut ft) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
        if VariantTimeToSystemTime(date, &mut local) == 0 {
            return None;
        }
        TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut ft).ok()?;
        let ticks = (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64;
        // 1601 to 1970 in 100 ns units; tasks that never ran report 1999.
        Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(ticks.checked_sub(116_444_736_000_000_000)? * 100))
    }
}

fn walk(folder: &ITaskFolder, out: &mut Vec<TaskRun>) -> windows::core::Result<()> {
    unsafe {
        let tasks = folder.GetTasks(1)?; // include hidden
        for i in 1..=tasks.Count()? {
            let Ok(task) = tasks.get_Item(&VARIANT::from(i)) else { continue };
            let last_run = task.LastRunTime().ok().and_then(from_local_date).unwrap_or(SystemTime::UNIX_EPOCH);
            let Ok(actions) = task.Definition().and_then(|d| d.Actions()) else { continue };
            let mut n = 0;
            let _ = actions.Count(&mut n);
            for k in 1..=n {
                let Ok(exec) = actions.get_Item(k).and_then(|a| a.cast::<IExecAction>()) else { continue };
                let (mut path, mut args) = (BSTR::new(), BSTR::new());
                if exec.Path(&mut path).is_ok() {
                    let _ = exec.Arguments(&mut args);
                    let text = |b: &BSTR| String::from_utf16_lossy(b);
                    let path = text(&path);
                    let quoted = path.trim_matches('"');
                    out.push(TaskRun {
                        name: text(&task.Name()?),
                        place: text(&task.Path()?),
                        exe: file_name(&path),
                        command: format!("\"{quoted}\" {}", text(&args)),
                        last_run,
                    });
                }
            }
        }
        let subs = folder.GetFolders(0)?;
        for i in 1..=subs.Count()? {
            if let Ok(sub) = subs.get_Item(&VARIANT::from(i)) {
                let _ = walk(&sub, out);
            }
        }
    }
    Ok(())
}

/// COM must already be initialised on this thread.
pub fn read_all() -> windows::core::Result<Vec<TaskRun>> {
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        service.Connect(&none, &none, &none, &none)?;
        let mut out = Vec::new();
        walk(&service.GetFolder(&BSTR::from("\\"))?, &mut out)?;
        Ok(out)
    }
}

pub fn find_task(started: SystemTime, exe: &str) -> Option<String> {
    let tasks = read_all().ok()?;
    pick(&tasks, exe, started).map(tidy_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(s)
    }
    fn run(name: &str, exe: &str, s: u64) -> TaskRun {
        TaskRun { name: name.into(), place: name.into(), exe: exe.into(), command: exe.into(), last_run: at(s) }
    }

    #[test]
    fn same_program_is_told_apart_by_time() {
        let t = [run("Old", "cmd.exe", 100), run("New", "cmd.exe", 500)];
        assert_eq!(pick(&t, "CMD.exe", at(502)), Some("New"));
    }

    #[test]
    fn two_candidates_means_no_answer() {
        let t = [run("A", "cmd.exe", 500), run("B", "cmd.exe", 501)];
        assert_eq!(pick(&t, "cmd.exe", at(501)), None);
    }

    #[test]
    fn a_different_program_or_time_is_not_blamed() {
        let t = [run("A", "cmd.exe", 500)];
        assert_eq!(pick(&t, "powershell.exe", at(500)), None);
        assert_eq!(pick(&t, "cmd.exe", at(504)), None);
        assert_eq!(pick(&t, "cmd.exe", at(496)), None);
    }

    #[test]
    fn one_task_with_two_matching_actions_is_still_one_task() {
        let t = [run("A", "cmd.exe", 500), run("A", "cmd.exe", 500)];
        assert_eq!(pick(&t, "cmd.exe", at(500)), Some("A"));
    }

    #[test]
    fn account_ids_are_removed_from_names() {
        assert_eq!(tidy_name("OneDrive Standalone Update Task-S-1-5-21-1-2-3-1001"), "OneDrive Standalone Update Task");
        assert_eq!(tidy_name("Backup"), "Backup");
    }

    #[test]
    fn paths_are_reduced_to_the_file_name() {
        assert_eq!(file_name(r#""%windir%\System32\CMD.EXE""#), "cmd.exe");
        assert_eq!(file_name("cmd.exe"), "cmd.exe");
    }
}
