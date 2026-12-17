//! Only one DriveCraft runs at a time.
//!
//! Two instances would share the rclone session file: the second one stops
//! the rclone of the first one (`stop_previous`), also during a sync. So the
//! first instance holds a lock on `instance.lock` in the settings folder
//! until it exits. A second start only asks the first instance to show its
//! window (the file `show-window`), and then exits. A second start with
//! files to open (a double-click on a placeholder, `ondemand`) gives them to
//! the first instance instead (the folder `open-requests`), and the window
//! stays as it is. The right-click items "Free up space" and "Download"
//! (`FileAction`) go the same way.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What a later start asks for a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    /// A double-click on a placeholder: download the file and open it.
    Open,
    /// "Free up space" (`--free-up`).
    FreeUp,
    /// "Download" (`--download`): download, but do not open.
    Download,
}

impl FileAction {
    /// The command-line argument before the files of this action.
    pub fn arg(self) -> &'static str {
        match self {
            FileAction::Open => "--open",
            FileAction::FreeUp => "--free-up",
            FileAction::Download => "--download",
        }
    }

    fn code(self) -> u8 {
        match self {
            FileAction::Open => b'o',
            FileAction::FreeUp => b'f',
            FileAction::Download => b'd',
        }
    }

    fn from_code(code: u8) -> Option<FileAction> {
        [FileAction::Open, FileAction::FreeUp, FileAction::Download]
            .into_iter()
            .find(|a| a.code() == code)
    }
}

/// The files and their actions on the command line: each file has the
/// action of the last action argument before it (`FileAction::arg`), or
/// `Open`. Other arguments that start with "--" do not count.
pub fn files_of_args(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Vec<(FileAction, PathBuf)> {
    let mut action = FileAction::Open;
    let mut out = Vec::new();
    for arg in args {
        let text = arg.to_string_lossy();
        if let Some(a) = [FileAction::Open, FileAction::FreeUp, FileAction::Download]
            .into_iter()
            .find(|a| a.arg() == text)
        {
            action = a;
        } else if !text.starts_with("--") {
            out.push((action, PathBuf::from(arg)));
        }
    }
    out
}

/// Holds the lock while it exists.
pub struct Guard {
    _file: File,
}

/// The requests of later starts to show the window or to open files.
pub struct ShowRequest {
    path: PathBuf,
    open_dir: PathBuf,
    last_check: Option<Instant>,
}

pub enum Start {
    /// This is the only instance.
    First(Guard, ShowRequest),
    /// Another instance runs. It got the request to show its window.
    Other,
}

/// Takes the lock in `dir`, or asks the instance that has it to show its
/// window, or to do the actions of `files`.
pub fn start(dir: &Path, files: &[(FileAction, PathBuf)]) -> io::Result<Start> {
    drivecraft_core::settings::create_private_dir(dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))?;
    let show_request = dir.join("show-window");
    let open_dir = dir.join("open-requests");
    match file.try_lock() {
        Ok(()) => {
            // A request from before this start is old.
            let _ = std::fs::remove_file(&show_request);
            let _ = std::fs::remove_dir_all(&open_dir);
            Ok(Start::First(
                Guard { _file: file },
                ShowRequest {
                    path: show_request,
                    open_dir,
                    last_check: None,
                },
            ))
        }
        Err(TryLockError::WouldBlock) if !files.is_empty() => {
            std::fs::create_dir_all(&open_dir)?;
            for (n, (action, path)) in files.iter().enumerate() {
                // One file for each path: the code of the action, then the
                // path. A temporary name first, so that the first instance
                // never reads half a path.
                let name = format!("{}-{n}", std::process::id());
                let temp = open_dir.join(format!(".{name}"));
                let mut bytes = vec![action.code()];
                bytes.extend_from_slice(path.as_os_str().as_encoded_bytes());
                std::fs::write(&temp, bytes)?;
                std::fs::rename(&temp, open_dir.join(name))?;
            }
            Ok(Start::Other)
        }
        Err(TryLockError::WouldBlock) => {
            File::create(&show_request)?;
            Ok(Start::Other)
        }
        Err(TryLockError::Error(e)) => Err(e),
    }
}

impl ShowRequest {
    /// True once for each request of a second start to show the window.
    /// It looks at the file at most once each second.
    pub fn take(&mut self) -> bool {
        if self
            .last_check
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return false;
        }
        self.last_check = Some(Instant::now());
        std::fs::remove_file(&self.path).is_ok()
    }

    /// The files that later starts gave this instance, with their actions.
    /// Each one counts once.
    pub fn take_open(&mut self) -> Vec<(FileAction, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(&self.open_dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue; // Not complete yet.
            }
            if let Ok(bytes) = std::fs::read(entry.path())
                && std::fs::remove_file(entry.path()).is_ok()
                && let Some((&code, path)) = bytes.split_first()
                && let Some(action) = FileAction::from_code(code)
            {
                // SAFETY: the bytes come from `as_encoded_bytes` of a later
                // start of the same program on the same system.
                out.push((
                    action,
                    PathBuf::from(unsafe {
                        std::ffi::OsString::from_encoded_bytes_unchecked(path.to_vec())
                    }),
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_asks_the_first_to_show_its_window() {
        let dir = std::env::temp_dir().join(format!("drivecraft-instance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let Start::First(guard, mut request) = start(&dir, &[]).unwrap() else {
            panic!("the first start must get the lock");
        };
        assert!(!request.take(), "no request yet");

        assert!(matches!(start(&dir, &[]).unwrap(), Start::Other));
        request.last_check = None;
        assert!(request.take());
        request.last_check = None;
        assert!(!request.take(), "each request counts once");

        let file = PathBuf::from("/home/me/DriveCraft/OneDrive/a è.jpg.drivecraft");
        let files = vec![
            (FileAction::Open, file.clone()),
            (FileAction::FreeUp, file.with_extension("")),
        ];
        assert!(matches!(start(&dir, &files).unwrap(), Start::Other));
        request.last_check = None;
        assert!(!request.take(), "a file to open does not show the window");
        let mut taken = request.take_open();
        taken.sort_by_key(|(a, _)| *a == FileAction::FreeUp);
        assert_eq!(taken, files);
        assert!(request.take_open().is_empty(), "each file counts once");

        drop(guard);
        assert!(
            matches!(start(&dir, &[]).unwrap(), Start::First(..)),
            "the lock ends with the first instance"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arguments_give_files_and_their_actions() {
        let args = [
            "--autostart",
            "a",
            "--free-up",
            "b",
            "c",
            "--download",
            "d",
            "--open",
            "e",
        ];
        assert_eq!(
            files_of_args(args.map(std::ffi::OsString::from)),
            vec![
                (FileAction::Open, PathBuf::from("a")),
                (FileAction::FreeUp, PathBuf::from("b")),
                (FileAction::FreeUp, PathBuf::from("c")),
                (FileAction::Download, PathBuf::from("d")),
                (FileAction::Open, PathBuf::from("e")),
            ]
        );
    }
}
