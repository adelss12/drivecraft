//! The files of bisync: the file lists of each account (`*.path1.lst`,
//! `*.path2.lst`, their backups) and the lock file.
//!
//! DriveCraft gives bisync its own folder (`workdir`, `Settings::bisync_dir`).
//! Before, bisync used the default cache folder of rclone, which the user's
//! own rclone shares, and an uninstall could not remove the files.
//! `move_old_listings` moves the files of the DriveCraft accounts once.
//! Without them, bisync stops and asks for a resync, and for a provider
//! without modification times (`computer_wins`), a resync lets the local
//! copy win.

use std::fs;
use std::path::Path;

/// The base name of the bisync files of one account, as rclone makes it
/// (`bilib.SessionName`): the canonical local path, "..", and the canonical
/// remote (`Account::remote_fs`, for example "onedrive:" or
/// "s3:bucket/folder"). Example: `Users_me_DriveCraft_OneDrive..onedrive_`.
pub fn session_name(local_dir: &Path, remote_fs: &str) -> String {
    let local = local_dir.to_string_lossy();
    // rclone gives a Windows network folder \\server\share as \\?\UNC\server\share.
    let local = match local.strip_prefix(r"\\?\") {
        Some(rest) => rest.to_string(),
        None => match local.strip_prefix(r"\\") {
            Some(share) => format!(r"UNC\{share}"),
            None => local.to_string(),
        },
    };
    format!(
        "{}..{}",
        without_braces(canonical(&local)),
        without_braces(canonical(remote_fs))
    )
}

/// rclone's `bilib.StripHexString`: if the first `}` comes after the first
/// `{`, it removes the text from that `{` to that `}`.
fn without_braces(name: String) -> String {
    match (name.find('{'), name.find('}')) {
        (Some(open), Some(close)) if close > open => {
            format!("{}{}", &name[..open], &name[close + 1..])
        }
        _ => name,
    }
}

/// rclone's `bilib.CanonicalPath`: no separator at the start or the end, and
/// `_` for each white space, separator, `:`, `?`, and `*`.
fn canonical(path: &str) -> String {
    path.trim_matches(['\\', '/'])
        .chars()
        .map(|c| {
            if c.is_ascii_whitespace() || matches!(c, '\\' | '/' | ':' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// True when a bisync of `session` stopped with a critical error and left no
/// usable file lists. Then rclone renamed the lists to `*.lst-err` (rclone
/// v1.76 `cmd/bisync/operations.go`), and the next bisync stops with "must
/// run --resync". With backups (`*.lst-old`), `recover` uses them instead.
/// The files stay on disk, so this is also true after a restart.
pub fn aborted(dir: &Path, session: &str) -> bool {
    let file = |side: &str, ext: &str| dir.join(format!("{session}.{side}.{ext}"));
    let err = file("path1", "lst-err").exists() || file("path2", "lst-err").exists();
    let usable = |side: &str| file(side, "lst").exists() || file(side, "lst-old").exists();
    err && !(usable("path1") && usable("path2"))
}

/// True when the bisync of `session` has a lock file: a job runs, or a
/// job stopped without its end (`Engine::release_stale_lock`). A lock file
/// that DriveCraft cannot check counts as a lock.
pub fn locked(dir: &Path, session: &str) -> bool {
    !matches!(dir.join(format!("{session}.lck")).try_exists(), Ok(false))
}

/// The line of a file in a bisync file list, as rclone v1.76 writes it
/// (`cmd/bisync/listing.go`: `"%s %8d %s %s %s %q"`, the time in UTC with
/// nanoseconds). No hash: DriveCraft never compares by checksum, so rclone
/// ignores the hashes of the lists. None for a name that needs more than
/// `\"` and `\\` in Go quoting (control characters, white space other than
/// the space, invisible format characters): such a file keeps rclone's own
/// comparison.
pub fn listing_line(size: u64, time: jiff::Timestamp, path: &str) -> Option<String> {
    let unusual = |c: char| {
        c.is_control()
            || (c.is_whitespace() && c != ' ')
            || matches!(
                c,
                '\u{ad}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}'
                    | '\u{e000}'..='\u{f8ff}'
                    | '\u{feff}'
                    | '\u{fff0}'..='\u{ffff}'
            )
    };
    if path.is_empty() || path.chars().any(unusual) {
        return None;
    }
    let quoted = path.replace('\\', "\\\\").replace('"', "\\\"");
    Some(format!(
        "- {size:>8} - - {}.{:09}+0000 \"{quoted}\"",
        time.strftime("%Y-%m-%dT%H:%M:%S"),
        time.subsec_nanosecond()
    ))
}

/// Adds `lines` (from `listing_line`) to the bisync file list `file`. A path
/// that the list has already keeps its line. Writes nothing when the list
/// does not exist. Returns the number of added lines.
pub fn add_lines(file: &Path, lines: &[String]) -> std::io::Result<usize> {
    let text = fs::read_to_string(file)?;
    // The quoted path is the end of each line.
    let name = |line: &str| line.find(" \"").map(|i| line[i + 1..].to_string());
    let known: std::collections::HashSet<String> = text.lines().filter_map(name).collect();
    let mut out = text.clone();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let mut added = 0;
    for line in lines {
        if name(line).is_some_and(|n| !known.contains(&n)) {
            out.push_str(line);
            out.push('\n');
            added += 1;
        }
    }
    if added > 0 {
        craft_atomic::atomic_write(file, out.as_bytes())?;
    }
    Ok(added)
}

/// The size and modification time of `path` in the bisync file list `file`
/// (a name in either Unicode form). None when the list or the line does not
/// exist, or when DriveCraft cannot read the line: a name with a Go escape
/// other than `\"` and `\\` is skipped.
pub fn entry(file: &Path, path: &str) -> Option<(u64, jiff::Timestamp)> {
    let text = fs::read_to_string(file).ok()?;
    let key = crate::settings::nfc(path);
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|line| {
            let (fields, quoted) = line.split_once(" \"")?;
            let name = unquote(quoted.strip_suffix('"')?)?;
            if crate::settings::nfc(&name) != key {
                return None;
            }
            let fields: Vec<&str> = fields.split_whitespace().collect();
            let [flags, size, _hash, _id, time] = fields.as_slice() else {
                return None;
            };
            if *flags != "-" {
                return None;
            }
            // "2014-11-08T02:50:31.000000000+0000": jiff needs "+00:00".
            let (stamp, offset) = time.split_at_checked(time.len().checked_sub(5)?)?;
            let time = format!("{stamp}{}:{}", &offset[..3], &offset[3..]);
            Some((size.parse().ok()?, time.parse().ok()?))
        })
}

/// The name of a Go-quoted name without its quotes: only `\"` and `\\`.
fn unquote(quoted: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = quoted.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                c @ ('"' | '\\') => out.push(c),
                _ => return None,
            },
            '"' => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

/// True if `file` is a file of the session `session`.
fn belongs_to(file: &str, session: &str) -> bool {
    file.strip_prefix(session)
        .is_some_and(|rest| rest.starts_with('.'))
}

/// Moves the files of the sessions `sessions` from the bisync folder `old` to
/// the bisync folder `new`. The files of other sessions (the user's own
/// rclone) stay. Then `old` and its parent are removed if they are empty.
/// Returns the number of moved files.
pub fn move_old_listings(old: &Path, new: &Path, sessions: &[String]) -> usize {
    let Ok(entries) = fs::read_dir(old) else {
        return 0;
    };
    let mut moved = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !sessions.iter().any(|s| belongs_to(name, s)) {
            continue;
        }
        let target = new.join(name);
        if target.exists() {
            continue;
        }
        // A rename fails across disks. Then copy and remove.
        let ok = fs::rename(entry.path(), &target).is_ok()
            || (fs::copy(entry.path(), &target).is_ok() && fs::remove_file(entry.path()).is_ok());
        if ok {
            moved += 1;
        }
    }
    // remove_dir removes only an empty folder.
    if fs::remove_dir(old).is_ok()
        && let Some(parent) = old.parent()
    {
        let _ = fs::remove_dir(parent);
    }
    moved
}

/// Removes the files of the session `session` from the bisync folder `dir`.
pub fn remove_listings(dir: &Path, session: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| belongs_to(name, session))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_lines_match_the_format_of_rclone() {
        // Lines from a real MEGA list of rclone v1.76.0.
        let time: jiff::Timestamp = "2013-04-08T14:48:31Z".parse().unwrap();
        assert_eq!(
            listing_line(185038746, time, "HEAVENLY FORCE - COLLAPSE STUDIO.zip").unwrap(),
            r#"- 185038746 - - 2013-04-08T14:48:31.000000000+0000 "HEAVENLY FORCE - COLLAPSE STUDIO.zip""#
        );
        let time: jiff::Timestamp = "2014-07-31T21:40:50.5+02:00".parse().unwrap();
        assert_eq!(
            listing_line(23755, time, "dehumanrise-domination/rise/DRUM.mid").unwrap(),
            r#"-    23755 - - 2014-07-31T19:40:50.500000000+0000 "dehumanrise-domination/rise/DRUM.mid""#
        );
        assert_eq!(
            listing_line(1, time, r#"a "b" \ c.txt"#).unwrap(),
            r#"-        1 - - 2014-07-31T19:40:50.500000000+0000 "a \"b\" \\ c.txt""#
        );
        assert!(listing_line(1, time, "café/Ünïcode ✓.txt").is_some());
        assert_eq!(listing_line(1, time, "tab\there"), None);
        assert_eq!(listing_line(1, time, "nbsp\u{a0}here"), None);
        assert_eq!(listing_line(1, time, "zero\u{200b}width"), None);
        assert_eq!(listing_line(1, time, ""), None);
    }

    #[test]
    fn lines_are_added_once_and_only_to_a_list_that_exists() {
        let dir = std::env::temp_dir().join(format!("drivecraft-lines-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.path1.lst");
        let time: jiff::Timestamp = "2014-11-08T02:50:31Z".parse().unwrap();
        let line = |p: &str| listing_line(10, time, p).unwrap();
        assert!(
            add_lines(&file, &[line("a.zip")]).is_err(),
            "no list, no file"
        );
        assert!(!file.exists());
        let header = "# bisync listing v1 from 2026-12-15T15:28:52.815944000+0000\n";
        fs::write(&file, format!("{header}{}\n", line("old.zip"))).unwrap();
        assert_eq!(
            add_lines(&file, &[line("old.zip"), line("a.zip")]).unwrap(),
            1
        );
        assert_eq!(add_lines(&file, &[line("a.zip")]).unwrap(), 0);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("{header}{}\n{}\n", line("old.zip"), line("a.zip"))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn entries_are_read_from_a_list() {
        let dir = std::env::temp_dir().join(format!("drivecraft-entry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.path2.lst");
        fs::write(
            &file,
            "# bisync listing v1 from 2026-12-15T15:28:52.815944000+0000\n\
             - 185038746 - - 2013-04-08T14:48:31.000000000+0000 \"HEAVENLY FORCE - COLLAPSE STUDIO.zip\"\n\
             -    23755 md5:abc - 2014-07-31T19:40:50.500000000+0000 \"rise/a \\\"b\\\".mid\"\n\
             -        5 - - 2014-07-31T19:40:50.000000000+0000 \"Cafe\u{301}.txt\"\n\
             -        1 - - 2014-07-31T19:40:50.000000000+0000 \"tab\\there\"\n",
        )
        .unwrap();
        let time = |s: &str| s.parse::<jiff::Timestamp>().unwrap();
        assert_eq!(
            entry(&file, "HEAVENLY FORCE - COLLAPSE STUDIO.zip"),
            Some((185038746, time("2013-04-08T14:48:31Z")))
        );
        assert_eq!(
            entry(&file, "rise/a \"b\".mid"),
            Some((23755, time("2014-07-31T19:40:50.5Z")))
        );
        assert_eq!(
            entry(&file, "Caf\u{e9}.txt").map(|e| e.0),
            Some(5),
            "NFD in the list"
        );
        assert_eq!(
            entry(&file, "tab\there"),
            None,
            "an escape that DriveCraft skips"
        );
        assert_eq!(entry(&file, "missing.zip"), None);
        assert_eq!(entry(&dir.join("none.lst"), "a"), None);
        // A line that DriveCraft writes, it reads back.
        let line = listing_line(7, time("2020-01-02T03:04:05.123456789Z"), "x/y z.txt").unwrap();
        fs::write(&file, format!("{line}\n")).unwrap();
        assert_eq!(
            entry(&file, "x/y z.txt"),
            Some((7, time("2020-01-02T03:04:05.123456789Z")))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn aborted_lists_are_found() {
        let dir = std::env::temp_dir().join(format!("dc-aborted-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let touch = |name: &str| fs::write(dir.join(format!("s.{name}")), "").unwrap();
        let clear = || {
            for e in fs::read_dir(&dir).unwrap() {
                fs::remove_file(e.unwrap().path()).unwrap();
            }
        };
        // Normal lists.
        touch("path1.lst");
        touch("path2.lst");
        assert!(!aborted(&dir, "s"));
        // A critical error after the first sync: no backups.
        clear();
        touch("path1.lst-err");
        touch("path2.lst-err");
        assert!(aborted(&dir, "s"));
        assert!(!aborted(&dir, "other"));
        // With backups, `recover` uses them.
        touch("path1.lst-old");
        touch("path2.lst-old");
        assert!(!aborted(&dir, "s"));
        // A lock file: a job can still run.
        assert!(!locked(&dir, "s"));
        fs::write(dir.join("s.lck"), "").unwrap();
        assert!(locked(&dir, "s"));
        assert!(!locked(&dir, "other"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_session_name_is_the_one_of_rclone() {
        // Names from the bisync folder of rclone v1.76.0.
        assert_eq!(
            session_name(Path::new("/Users/fab/DriveCraft/OneDrive"), "onedrive:"),
            "Users_fab_DriveCraft_OneDrive..onedrive_"
        );
        assert_eq!(
            session_name(
                Path::new("/Users/fab/DriveCraft/iCloud Drive"),
                "iclouddrive:"
            ),
            "Users_fab_DriveCraft_iCloud_Drive..iclouddrive_"
        );
        // rclone gives the local root of Windows as \\?\C:\..., and removes
        // the prefix.
        assert_eq!(
            session_name(Path::new(r"C:\Users\me\DriveCraft\OneDrive"), "onedrive-2:"),
            "C__Users_me_DriveCraft_OneDrive..onedrive-2_"
        );
        assert_eq!(
            session_name(
                Path::new(r"\\?\C:\Users\me\DriveCraft\OneDrive"),
                "onedrive-2:"
            ),
            "C__Users_me_DriveCraft_OneDrive..onedrive-2_"
        );
        // rclone gives a network folder as \\?\UNC\nas\home\..., and removes
        // only \\?\.
        assert_eq!(
            session_name(Path::new(r"\\nas\home\DriveCraft\OneDrive"), "onedrive:"),
            "UNC_nas_home_DriveCraft_OneDrive..onedrive_"
        );
        // Names from the bundled rclone v1.76.0: it removes the first {...}.
        assert_eq!(
            session_name(Path::new("/Users/me/DriveCraft/a{x}b}c"), "mega:"),
            "Users_me_DriveCraft_ab}c..mega_"
        );
        assert_eq!(
            session_name(Path::new("/Users/me/DriveCraft/two{1}m{2}n"), "mega:"),
            "Users_me_DriveCraft_twom{2}n..mega_"
        );
        assert_eq!(
            session_name(Path::new("/Users/me/DriveCraft/a}b{c}d"), "mega:"),
            "Users_me_DriveCraft_a}b{c}d..mega_"
        );
        // An S3 account syncs a bucket or a folder in it (rclone v1.76.0).
        assert_eq!(
            session_name(Path::new("/Users/me/DriveCraft/S3"), "s3:dc-bucket/sub"),
            "Users_me_DriveCraft_S3..s3_dc-bucket_sub"
        );
    }

    fn touch(dir: &Path, names: &[&str]) {
        for name in names {
            fs::write(dir.join(name), name).unwrap();
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn only_the_files_of_drivecraft_move() {
        let base = std::env::temp_dir().join("drivecraft-listings-move");
        let _ = fs::remove_dir_all(&base);
        let old = base.join("rclone/bisync");
        let new = base.join("drivecraft/rclone/bisync");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        let ours = "Users_me_DriveCraft_OneDrive..onedrive_";
        touch(
            &old,
            &[
                &format!("{ours}.path1.lst"),
                &format!("{ours}.path2.lst-old"),
                &format!("{ours}.lck"),
                // A different remote with the same start.
                "Users_me_DriveCraft_OneDrive..onedrive_2_.path1.lst",
                // The user's own rclone.
                "Users_me_Documents..mydrive_.path1.lst",
            ],
        );
        let moved = move_old_listings(&old, &new, &[ours.to_string()]);
        assert_eq!(moved, 3);
        assert_eq!(
            names(&new),
            vec![
                format!("{ours}.lck"),
                format!("{ours}.path1.lst"),
                format!("{ours}.path2.lst-old"),
            ]
        );
        assert_eq!(
            names(&old),
            vec![
                "Users_me_Documents..mydrive_.path1.lst",
                "Users_me_DriveCraft_OneDrive..onedrive_2_.path1.lst",
            ]
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn an_empty_old_folder_is_removed() {
        let base = std::env::temp_dir().join("drivecraft-listings-empty");
        let _ = fs::remove_dir_all(&base);
        let old = base.join("rclone/bisync");
        let new = base.join("new");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        let ours = "home_me_DriveCraft_Dropbox..dropbox_";
        touch(&old, &[&format!("{ours}.path1.lst")]);
        assert_eq!(move_old_listings(&old, &new, &[ours.to_string()]), 1);
        assert!(!base.join("rclone").exists());
        // A file in the new folder is newer: it stays, the old one too.
        fs::create_dir_all(&old).unwrap();
        touch(&old, &[&format!("{ours}.path1.lst")]);
        assert_eq!(move_old_listings(&old, &new, &[ours.to_string()]), 0);
        assert!(old.join(format!("{ours}.path1.lst")).exists());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_sign_out_removes_only_its_files() {
        let dir = std::env::temp_dir().join("drivecraft-listings-remove");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ours = "home_me_DriveCraft_MEGA..mega_";
        touch(
            &dir,
            &[
                &format!("{ours}.path1.lst"),
                &format!("{ours}.path2.lst"),
                "home_me_DriveCraft_MEGA..mega_2_.path1.lst",
            ],
        );
        remove_listings(&dir, ours);
        assert_eq!(
            names(&dir),
            vec!["home_me_DriveCraft_MEGA..mega_2_.path1.lst"]
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
