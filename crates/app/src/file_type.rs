//! The file type of the placeholders of files on demand (`ondemand`):
//! `*.drivecraft`. A double-click on a placeholder starts DriveCraft with
//! the file, and DriveCraft downloads the real file and opens it.
//!
//! - macOS: `CFBundleDocumentTypes` and `UTExportedTypeDeclarations` in
//!   `Info.plist` (scripts/package.sh); the file comes as an Apple Event
//!   (`open_documents`).
//! - Linux: the MIME type in `share/mime/packages` and `MimeType=` in the
//!   desktop file (packaging/linux); the file comes as an argument (`%f`).
//!   The tar.gz and the AppImage install nothing, so DriveCraft writes the
//!   MIME type and a hidden desktop file in `~/.local/share` at each start
//!   (`linux::register`). A Flatpak and a system package have them.
//! - Windows: the keys of the current user in `Software\Classes`, written at
//!   each start (`register`), so that each channel has them, also the zip
//!   and Scoop. The uninstaller removes them. The file comes as an argument.
//!
//! The right-click items "Keep only online" and "Download" (`register_menu`):
//! on macOS, Services in `Info.plist` (`open_documents`); on Windows, verbs
//! in `Software\Classes` of the current user, written again when the
//! accounts change. They are menu items only: Windows starts DriveCraft
//! with `--free-up` or `--download`, and that start gives the files to the
//! running DriveCraft (`instance`). Linux has none: each file manager has
//! its own format.

/// Registers the file type for the current user (Windows). Other systems
/// need nothing at run time.
pub fn register() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::register()
    }
    #[cfg(target_os = "linux")]
    {
        linux::register()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Ok(())
    }
}

/// Writes the right-click items for the folders of the accounts `dirs`
/// (Windows). Other systems need nothing at run time.
pub fn register_menu(dirs: &[std::path::PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::register_menu(dirs)
    }
    #[cfg(not(windows))]
    {
        let _ = dirs;
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use crate::autostart::exe;

    const EXTENSION: &str = r"Software\Classes\.drivecraft";
    const PROG_ID: &str = "DriveCraft.Placeholder";

    fn write(path: &str, name: &str, value: &str) -> Result<(), String> {
        let key = windows_registry::CURRENT_USER
            .create(path)
            .map_err(|e| e.to_string())?;
        if key.get_string(name).is_ok_and(|old| old == value) {
            return Ok(());
        }
        key.set_string(name, value).map_err(|e| e.to_string())
    }

    /// "Keep only online" on files and folders, only in the folders of the
    /// accounts (`AppliesTo`, a search condition of Explorer).
    const FREE_UP: [&str; 2] = [
        r"Software\Classes\*\shell\DriveCraft.FreeUp",
        r"Software\Classes\Directory\shell\DriveCraft.FreeUp",
    ];
    /// "Download" on placeholders.
    const DOWNLOAD: &str = r"Software\Classes\DriveCraft.Placeholder\shell\DriveCraft.Download";

    fn verb(key: &str, text: &str, arg: &str, applies_to: Option<&str>) -> Result<(), String> {
        let exe = exe()?;
        write(key, "MUIVerb", text)?;
        write(key, "Icon", &format!("\"{}\",0", exe.display()))?;
        if let Some(condition) = applies_to {
            write(key, "AppliesTo", condition)?;
        }
        write(
            &format!(r"{key}\command"),
            "",
            &format!("\"{}\" {arg} \"%1\"", exe.display()),
        )
    }

    pub fn register_menu(dirs: &[std::path::PathBuf]) -> Result<(), String> {
        verb(
            DOWNLOAD,
            drivecraft_core::i18n::t("Download"),
            "--download",
            None,
        )?;
        if dirs.is_empty() {
            for key in FREE_UP {
                let _ = windows_registry::CURRENT_USER.remove_tree(key);
            }
            return Ok(());
        }
        // For example: System.ItemPathDisplay:~<"C:\Users\me\DriveCraft\OneDrive\"
        let condition = dirs
            .iter()
            .map(|d| {
                let dir = d.display().to_string();
                let dir = dir.trim_end_matches('\\');
                format!("System.ItemPathDisplay:~<\"{dir}\\\"")
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        for key in FREE_UP {
            verb(
                key,
                drivecraft_core::i18n::t("Keep only online"),
                "--free-up",
                Some(&condition),
            )?;
        }
        Ok(())
    }

    pub fn register() -> Result<(), String> {
        let exe = exe()?;
        let class = format!(r"Software\Classes\{PROG_ID}");
        write(EXTENSION, "", PROG_ID)?;
        write(&class, "", "DriveCraft placeholder")?;
        write(
            &format!(r"{class}\DefaultIcon"),
            "",
            &format!("\"{}\",0", exe.display()),
        )?;
        write(
            &format!(r"{class}\shell\open\command"),
            "",
            &format!("\"{}\" \"%1\"", exe.display()),
        )
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::Path;

    use crate::autostart::exe;

    const MIME: &str = include_str!("../../../packaging/linux/io.github.fballiano.drivecraft.xml");
    const MIME_NAME: &str = "io.github.fballiano.drivecraft.xml";
    /// A hidden desktop file only for the placeholders: the menu entry of
    /// DriveCraft stays the one of the package, or none for the tar.gz.
    const DESKTOP_NAME: &str = "io.github.fballiano.drivecraft-placeholder.desktop";

    /// Writes `content` to `path` when it differs. Returns true when it wrote.
    fn write(path: &Path, content: &str) -> Result<bool, String> {
        if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
            return Ok(false);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        craft_atomic::atomic_write(path, content.as_bytes()).map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn register() -> Result<(), String> {
        // A Flatpak exports its files; a system package installs them.
        if drivecraft_core::flatpak::is_sandboxed()
            || Path::new("/usr/share/mime/packages")
                .join(MIME_NAME)
                .exists()
        {
            return Ok(());
        }
        // The XDG data folder: `$XDG_DATA_HOME`, else `~/.local/share`.
        let data = match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            Some(dir) => std::path::PathBuf::from(dir),
            None => match std::env::var_os("HOME") {
                Some(home) => Path::new(&home).join(".local/share"),
                None => return Ok(()),
            },
        };
        let exe = exe()?;
        let desktop = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=DriveCraft\n\
             Exec=\"{}\" %f\n\
             Icon=io.github.fballiano.drivecraft\n\
             NoDisplay=true\n\
             MimeType=application/x-drivecraft-placeholder;\n",
            exe.display()
        );
        let mime_dir = data.join("mime");
        let apps = data.join("applications");
        if write(&mime_dir.join("packages").join(MIME_NAME), MIME)? {
            let _ = std::process::Command::new("update-mime-database")
                .arg(&mime_dir)
                .status();
        }
        if write(&apps.join(DESKTOP_NAME), &desktop)? {
            let _ = std::process::Command::new("update-desktop-database")
                .arg(&apps)
                .status();
            let _ = std::process::Command::new("xdg-mime")
                .args([
                    "default",
                    DESKTOP_NAME,
                    "application/x-drivecraft-placeholder",
                ])
                .status();
        }
        Ok(())
    }
}
