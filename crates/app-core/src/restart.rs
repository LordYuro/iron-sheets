use crate::command::Command;
use crate::i18n::{fill, tr};
use crate::state::AppState;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;

pub(crate) static RESTART: Mutex<Option<(PathBuf, Vec<OsString>)>> = Mutex::new(None);

pub fn restart_if_requested() {
    let next = RESTART.lock().ok().and_then(|mut g| g.take());
    if let Some((exe, args)) = next
        && let Err(e) = std::process::Command::new(&exe).args(&args).spawn()
    {
        eprintln!("iron-sheets: cannot start {}: {e}", exe.display());
    }
}

pub(crate) fn request<U>(st: &mut AppState<U>, exe: PathBuf, args: Vec<OsString>) {
    if let Ok(mut g) = RESTART.lock() {
        *g = Some((exe, args));
    }
    st.restarting = true;
    st.commands.push(Command::Quit);
}

pub fn execute<U>(st: &mut AppState<U>, cmd: Command) -> Option<Command> {
    let Command::Restart = cmd else {
        return Some(cmd);
    };
    match std::env::current_exe().map(existing) {
        Ok(Some(exe)) => request(st, exe, again(std::env::args_os().skip(1))),
        Ok(None) => st
            .status
            .error(tr("Cannot restart: the program file is gone")),
        Err(e) => st.status.error(fill(
            tr("Cannot restart: {error}"),
            &[("error", &e.to_string())],
        )),
    }
    None
}

fn again(args: impl Iterator<Item = OsString>) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        if a == iron_sheets_core::applink::OPEN_ARG {
            args.next();
        } else {
            out.push(a);
        }
    }
    out
}

pub(crate) fn existing(exe: PathBuf) -> Option<PathBuf> {
    if exe.is_file() {
        return Some(exe);
    }
    let replaced = PathBuf::from(exe.to_str()?.strip_suffix(" (deleted)")?);
    replaced.is_file().then_some(replaced)
}

pub fn poll<U>(st: &mut AppState<U>) {
    if st.restarting
        && !st.quit_ok
        && st.dialogs.current.is_none()
        && !st.dialogs.picking
        && st.commands.is_empty()
    {
        st.restarting = false;
        if let Ok(mut g) = RESTART.lock() {
            *g = None;
        }
    }
}

#[cfg(test)]
pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::state_with;

    #[test]
    fn restart_quits_then_starts_this_program_with_its_arguments() {
        let _serial = SERIAL.lock();
        let (_dir, mut st) = state_with(&[]);
        assert!(execute(&mut st, Command::Restart).is_none());
        assert!(matches!(st.commands.pop(), Some(Command::Quit)));
        poll(&mut st);
        assert_eq!(*RESTART.lock().unwrap(), None, "a cancelled quit drops it");
        assert!(execute(&mut st, Command::Restart).is_none());
        st.commands.clear();
        st.dialogs.picking = true;
        poll(&mut st);
        assert!(st.restarting, "a save picker of the quit keeps the restart");
        st.dialogs.picking = false;
        st.quit_ok = true;
        poll(&mut st);
        let exe = std::env::current_exe().unwrap();
        let args = again(std::env::args_os().skip(1));
        assert_eq!(RESTART.lock().unwrap().take(), Some((exe, args)));
    }

    #[test]
    fn the_link_argument_is_not_opened_again() {
        let a = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            again(a(&["--open-link", "iron-sheets://open?root=A&path=b.md"]).into_iter()),
            a(&[])
        );
        assert_eq!(
            again(a(&["notes", "--workspace", "W"]).into_iter()),
            a(&["notes", "--workspace", "W"])
        );
    }

    #[test]
    fn a_replaced_program_file_is_found_under_its_old_name() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("iron-sheets");
        std::fs::write(&exe, "").unwrap();
        assert_eq!(existing(exe.clone()), Some(exe.clone()));
        let deleted = PathBuf::from(format!("{} (deleted)", exe.display()));
        assert_eq!(existing(deleted), Some(exe));
        assert_eq!(existing(dir.path().join("gone")), None);
    }
}
