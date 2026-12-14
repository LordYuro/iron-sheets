use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG: u64 = 256 * 1024;

pub fn log_panics(file: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let thread = std::thread::current();
        let _ = append(
            &file,
            &format!(
                "unix time {at}, version {}, {}, thread {}\n{info}\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                thread.name().unwrap_or("unnamed"),
            ),
        );
    }));
}

pub fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    let text = payload.downcast_ref::<&str>().copied();
    text.or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("internal error")
        .to_owned()
}

fn append(file: &Path, entry: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let full = std::fs::metadata(file).is_ok_and(|m| m.len() > MAX_LOG);
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!full)
        .truncate(full)
        .open(file)?
        .write_all(entry.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_gives_its_message() {
        let caught = |f: fn()| std::panic::catch_unwind(f).expect_err("panic");
        assert_eq!(panic_text(caught(|| panic!("plain")).as_ref()), "plain");
        let formatted = caught(|| panic!("with {}", std::process::id()));
        assert!(panic_text(formatted.as_ref()).starts_with("with "));
        let other = caught(|| std::panic::panic_any(3));
        assert_eq!(panic_text(other.as_ref()), "internal error");
    }

    #[test]
    fn entries_add_up_until_the_log_is_full_then_it_starts_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("cache").join("crash.log");
        append(&file, "one\n").expect("first");
        append(&file, "two\n").expect("second");
        assert_eq!(std::fs::read_to_string(&file).expect("log"), "one\ntwo\n");
        append(&file, &"x".repeat(MAX_LOG as usize)).expect("fill");
        append(&file, "new\n").expect("restart");
        assert_eq!(std::fs::read_to_string(&file).expect("log"), "new\n");
    }
}
