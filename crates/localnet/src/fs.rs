//! Files on the host.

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
