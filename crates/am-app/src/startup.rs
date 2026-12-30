//! The first steps of a launch, written to `startup.log` before anything else can
//! fail. When a launch leaves no `app.log`, the last line here says how far it got,
//! and no line at all says that the program never ran.

use std::io::Write;
use std::path::PathBuf;

/// Past this the file starts again: a launch takes a few hundred bytes.
const LIMIT: u64 = 64 * 1024;

/// Adds a step of this launch to `startup.log`, in the folder of the other logs or,
/// when that one can't be written, in the temporary folder.
pub fn note(step: &str) {
    let logs = am_config::Paths::resolve().ok().map(|paths| paths.log_dir);
    note_in(logs.into_iter().chain([std::env::temp_dir()]), step);
}

/// Writes to the first of `dirs` that takes it.
fn note_in(dirs: impl IntoIterator<Item = PathBuf>, step: &str) -> Option<PathBuf> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let line = format!(
        "unix time {now}, version {}, process {}: {step}\n",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    dirs.into_iter().find_map(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("startup.log");
        let full = std::fs::metadata(&path).is_ok_and(|file| file.len() > LIMIT);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(!full)
            .write(true)
            .truncate(full)
            .open(&path)
            .ok()?;
        file.write_all(line.as_bytes()).ok()?;
        Some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::{note_in, LIMIT};

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("am-startup-{name}-{}", std::process::id()))
    }

    #[test]
    fn steps_add_up_until_the_file_is_full() {
        let dir = folder("steps");
        note_in([dir.clone()], "first step");
        let path = note_in([dir.clone()], "second step").expect("startup.log");
        let log = std::fs::read_to_string(&path).expect("startup.log");
        assert!(
            log.contains("first step") && log.contains("second step"),
            "{log}"
        );

        std::fs::write(&path, vec![b'x'; LIMIT as usize + 1]).expect("fill");
        note_in([dir.clone()], "after the limit");
        let log = std::fs::read_to_string(&path).expect("startup.log");
        std::fs::remove_dir_all(dir).expect("clean up");
        assert!(log.len() < 200 && log.contains("after the limit"), "{log}");
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_passed_over() {
        let dir = folder("fallback");
        std::fs::create_dir_all(&dir).expect("folder");
        // A file where the folder should be: nothing can be created inside.
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, b"").expect("file");
        let path = note_in([blocked, dir.clone()], "step");
        assert_eq!(path, Some(dir.join("startup.log")));
        std::fs::remove_dir_all(dir).expect("clean up");
    }
}
