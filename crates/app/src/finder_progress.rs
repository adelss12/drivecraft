//! The progress bar of a placeholder download in Finder (macOS).
//!
//! macOS lets an app publish the progress of a file (`NSProgress` with a
//! file URL). Finder then shows a progress bar on the icon of that file, as
//! for a download in Safari. DriveCraft publishes one for the placeholder of
//! each download that runs (`Event::Downloads`), and removes it when the
//! download ends: then the placeholder is gone, and the real file is there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2_foundation::{
    NSProgress, NSProgressFileOperationKindDownloading, NSProgressKindFile, NSString, NSURL,
};

#[derive(Default)]
pub struct FinderProgress {
    published: HashMap<PathBuf, Retained<NSProgress>>,
}

impl FinderProgress {
    /// Makes the published progress match `downloads`: the placeholder file,
    /// the bytes that are here, and the size of the file (0 when unknown).
    pub fn update(&mut self, downloads: &[(PathBuf, u64, u64)]) {
        self.published.retain(|path, progress| {
            let running = downloads.iter().any(|(p, _, _)| p == path);
            if !running {
                progress.unpublish();
            }
            running
        });
        for (path, done, total) in downloads {
            let progress = self
                .published
                .entry(path.clone())
                .or_insert_with(|| publish(path, *total));
            progress.setTotalUnitCount(clamp(*total));
            progress.setCompletedUnitCount(clamp(*done));
        }
    }
}

fn clamp(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn publish(path: &Path, total: u64) -> Retained<NSProgress> {
    let progress = NSProgress::progressWithTotalUnitCount(clamp(total));
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: the statics are constant strings of Foundation.
    unsafe {
        progress.setKind(Some(NSProgressKindFile));
        progress.setFileOperationKind(Some(NSProgressFileOperationKindDownloading));
    }
    progress.setFileURL(Some(&url));
    progress.setCancellable(false);
    progress.publish();
    progress
}
