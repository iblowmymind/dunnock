//! Removable and fixed media formats.
pub mod floppy;

use std::io;
use std::path::Path;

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

#[cfg(test)]
mod tests {
    use super::*;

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
