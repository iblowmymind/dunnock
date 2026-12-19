//! Removable and fixed media formats.
pub mod floppy;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Replace `path` with `bytes` in one step: the new contents go to a
/// temporary file beside it, which is then renamed over it.  A full disk,
/// a crash or a kill part-way leaves the old file whole.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = Path::new(&tmp);
    std::fs::write(tmp, bytes).and_then(|()| std::fs::rename(tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(tmp);
    })
}

/// When unsaved writes are next written back to their file: every so
/// often while there are any, and, once a write-back has failed (a full
/// disk), more slowly until one works.  `done` hands back a failure the
/// first time it is seen, to be reported once and not at every try.
pub struct WriteBack {
    every: Duration,
    next: Instant,
    failing: bool,
}

impl WriteBack {
    /// How long to leave a write-back that failed before trying it again.
    const RETRY: Duration = Duration::from_secs(10);

    pub fn every(every: Duration) -> WriteBack {
        WriteBack { every, next: Instant::now() + every, failing: false }
    }

    /// Whether to write back now, given whether anything is unsaved.
    pub fn due(&mut self, unsaved: bool) -> bool {
        let now = Instant::now();
        if !unsaved || now < self.next {
            return false;
        }
        self.next = now + self.every;
        true
    }

    /// How the write-back went.  Returns the error if this is the first
    /// failure since the last one that worked.
    pub fn done<E: std::fmt::Display>(&mut self, result: Result<(), E>) -> Option<String> {
        let first_failure = result.as_ref().err().filter(|_| !self.failing).map(|e| e.to_string());
        self.failing = result.is_err();
        if self.failing {
            self.next = Instant::now() + self.every.max(Self::RETRY);
        }
        first_failure
    }
}

/// One running machine's hold on its disk images.  Two machines writing
/// one image (two library entries naming the same disk, or the window and
/// a headless run) would each save over the other's sectors.
///
/// The hold is an operating-system lock on a hidden file beside each
/// image, `.NAME.lock`: it works between processes, ends with the process
/// whatever happens to it, and leaves the image itself free to be replaced
/// by `write_atomic`.  Dropping this lets go.
#[derive(Debug, Default)]
pub struct ImageLocks(Vec<(PathBuf, std::fs::File)>);

impl ImageLocks {
    /// Take every image in `images`, or none: the error names the one
    /// another machine is using.  An image whose folder cannot hold the
    /// lock file (read-only media) is used unlocked.
    pub fn acquire(images: impl IntoIterator<Item = PathBuf>) -> Result<ImageLocks, String> {
        let mut locks = ImageLocks::default();
        for image in images {
            let image = image.canonicalize().unwrap_or(image);
            let Some(name) = image.file_name() else { continue };
            let mut hidden = std::ffi::OsString::from(".");
            hidden.push(name);
            hidden.push(".lock");
            let sidecar = image.with_file_name(hidden);
            if locks.0.iter().any(|(held, _)| *held == sidecar) {
                continue;
            }
            let Ok(file) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&sidecar) else { continue };
            match file.try_lock() {
                Ok(()) => locks.0.push((sidecar, file)),
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(format!("{} is in use by another running machine", name.to_string_lossy()));
                }
                // A file system without locks: as before, unguarded.
                Err(std::fs::TryLockError::Error(_)) => {}
            }
        }
        Ok(locks)
    }
}

impl Drop for ImageLocks {
    fn drop(&mut self) {
        for (sidecar, _) in &self.0 {
            let _ = std::fs::remove_file(sidecar);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_back_is_reported_once_and_tried_again_more_slowly() {
        let mut write_back = WriteBack::every(Duration::ZERO);
        assert!(!write_back.due(false), "nothing to write");
        assert!(write_back.due(true));
        assert_eq!(write_back.done(Err::<(), _>("disk full")), Some("disk full".into()));
        assert!(!write_back.due(true), "not again at once");
        assert_eq!(write_back.done(Err::<(), _>("disk full")), None, "said once");
        assert_eq!(write_back.done(Ok::<(), String>(())), None);
        assert_eq!(write_back.done(Err::<(), _>("again")), Some("again".into()));
    }

    /// Two machines could run on one disk image, each saving over the
    /// other's writes.
    #[test]
    fn an_image_belongs_to_one_running_machine_at_a_time() {
        let dir = std::env::temp_dir().join(format!("dunnock-locks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.dsk"), dir.join("b.dsk"));
        std::fs::write(&a, b"a").unwrap();
        // The same image twice in one machine is one hold; a missing
        // image (made at first save) is held all the same.
        let first = ImageLocks::acquire([a.clone(), dir.join(".").join("a.dsk"), b.clone()]).unwrap();
        let refused = ImageLocks::acquire([b.clone(), a.clone()]).unwrap_err();
        assert_eq!(refused, "b.dsk is in use by another running machine");
        drop(first);
        let again = ImageLocks::acquire([a, b]).unwrap();
        drop(again);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "the lock files are gone");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_save_keeps_the_old_file() {
        let dir = std::env::temp_dir().join(format!("dunnock-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pack.dsk");
        write_atomic(&file, b"old").unwrap();
        // The temporary file cannot be written: its name is a folder.
        std::fs::create_dir(dir.join("pack.dsk.tmp")).unwrap();
        assert!(write_atomic(&file, b"new").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        std::fs::remove_dir(dir.join("pack.dsk.tmp")).unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
