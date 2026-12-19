//! BFT, the Bounty File Server: the PC side of GlobalView's PC File Access.
//!
//! On a real XGV-PC, `DETACH BFTMAIN` in STARTUP.CMD starts BFTMAIN.EXE,
//! which calls BFT.DLL's BftFileServerMainDLL: it waits on stream server
//! ID 1 (STRACCEPT), starts another BFTMAIN for the next client, and serves
//! one session of commands from PC File Access over the stream, then exits.
//! This re-implements a session at the level of STREAMS.DLL's STRGET and
//! STRPUT, over host folders presented as FAT drives (8.3 names).
//!
//! Records from Mesa are commands (first byte), the PC answers with records
//! whose first byte says what they are, and every command ends with the
//! one-byte record 00.  Integers are little-endian.  See the module tests
//! and spec/streams.md for the protocol.

use super::streams::{Get, PcIo, END_OF_STREAM, END_RECORD};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The stream server ID PC File Access connects to.
pub const SERVER_ID: u16 = 1;

/// Mesa time (seconds since 1901-01-01 GMT) of the Unix epoch: BFT's
/// `mktime() - 0x7E36B500`.
const MESA_UNIX: i64 = 2_177_452_800;
/// FAT's first representable time, 1980-01-01.
const FAT_EPOCH: i64 = 315_532_800;
/// FAT's last, 2107-12-31 23:59:58.
const FAT_END: i64 = 4_354_819_198;

// Command codes.
const SET_PATH: u8 = 1;
const PUSH: u8 = 2;
const POP: u8 = 3;
const LIST_FILES: u8 = 4;
const DELETE_FILE: u8 = 5;
const OPEN_READ: u8 = 6;
const READ_DATA: u8 = 7;
const READ_ATTR: u8 = 8;
const OPEN_WRITE: u8 = 9;
const WRITE_DATA: u8 = 10;
const WRITE_ATTR: u8 = 11;
const CLOSE_FILE: u8 = 12;
const END_STREAM: u8 = 0xff;

// Reply codes.
const RSP_DONE: u8 = 0;
const RSP_ROOT: u8 = 1;
const RSP_EXISTS: u8 = 2;
const RSP_RENAMED: u8 = 3;
const RSP_FILE_INFO: u8 = 4;
const RSP_READ: u8 = 5;
const RSP_ERROR: u8 = 0xff;

/// BFTERR.DAT message numbers (also the error codes in replies).
mod msg {
    pub const DISK_FULL: u16 = 10;
    pub const NO_ACCESS: u16 = 11;
    pub const DATE_NOT_SET: u16 = 12;
    pub const NOT_RESIZED: u16 = 13;
    pub const CANNOT_CREATE: u16 = 14;
    pub const WRITE_FAILED: u16 = 15;
    pub const READ_FAILED: u16 = 16;
    pub const ALREADY_OPEN: u16 = 17;
    pub const NO_FILE_OPEN: u16 = 18;
    pub const BAD_DRIVE: u16 = 19;
    pub const INVALID_PATH: u16 = 20;
    pub const NOT_FOUND: u16 = 22;
    pub const SIZE_DIFFERS: u16 = 23;
    pub const DATE_DIFFERS: u16 = 24;
    pub const CANNOT_DELETE: u16 = 27;
    pub const POP_ROOT: u16 = 28;
    pub const DIRECTORY: u16 = 29;
    pub const HIDDEN: u16 = 31;
    pub const CHDIR_FAILED: u16 = 32;
    pub const DRIVE_NOT_ALLOWED: u16 = 33;
    pub const DRIVE_REQUIRED: u16 = 34;
    pub const SYSTEM_ERROR: u16 = 35;
    pub const BAD_COMMAND: u16 = 36;
}

/// BFTERR.DAT's texts from message 10 on.
const MESSAGES: [&str; 27] = [
    "Disk is Full.",
    "No Access to File.",
    "Date Cannot Be Set.",
    "File Cannot Be Resized.",
    "Cannot Create File.",
    "Write Failed.",
    "Read Failed.",
    "File Already Open.",
    "No File Open.",
    "Drive Either Invalid or Inaccessible.",
    "Invalid Path.",
    "Invalid Filename.",
    "File Not Found.",
    "File Size Does Not Match.",
    "Last Modified Date Does Not Match.",
    "File Attributes Do Not Match.",
    "File Types Do Not Match.",
    "Cannot Delete File.",
    "Cannot Pop Root Directory.",
    "Access Denied to Directory File.",
    "Access Denied to System File.",
    "Access Denied to Hidden File.",
    "Change Directory Failed.",
    "Drive May Not Be Specified.",
    "Drive Must Be Specified.",
    "OS/2 System Error.",
    "Invalid Command Received.",
];

/// What DosGetMessage gives for message `n`: E-type messages carry their
/// ID in front.
fn message_text(n: u16) -> String {
    let t = n.checked_sub(10).and_then(|i| MESSAGES.get(i as usize)).copied().unwrap_or("");
    format!("BFT{n:04}: {t}")
}

// OS/2 error codes the file system layer returns.
mod err {
    pub const FILE_NOT_FOUND: u16 = 2;
    pub const PATH_NOT_FOUND: u16 = 3;
    pub const ACCESS_DENIED: u16 = 5;
    pub const INVALID_DRIVE: u16 = 15;
    pub const NO_MORE_FILES: u16 = 18;
    pub const DISK_FULL: u16 = 112;
    pub const INVALID_NAME: u16 = 123;
}

fn os2_error(e: &std::io::Error) -> u16 {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => err::FILE_NOT_FOUND,
        PermissionDenied | ReadOnlyFilesystem | IsADirectory | DirectoryNotEmpty => err::ACCESS_DENIED,
        StorageFull | QuotaExceeded | FileTooLarge => err::DISK_FULL,
        InvalidFilename => err::INVALID_NAME,
        _ => 31, // ERROR_GEN_FAILURE
    }
}

// ---------------------------------------------------------------------------
// Host folders as FAT drives

/// The PC's drives: letter -> host folder.
#[derive(Clone, Debug, Default)]
pub struct Drives(pub BTreeMap<u8, PathBuf>);

impl Drives {
    /// `viewboard.pc_folder` is drive C:; `viewboard.pc_drive_X` any other.
    pub fn from_options(get: impl Fn(&str) -> Option<String>) -> Drives {
        let mut m = BTreeMap::new();
        for l in b'A'..=b'Z' {
            let key = format!("viewboard.pc_drive_{}", (l as char).to_ascii_lowercase());
            if let Some(p) = get(&key).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                m.insert(l, PathBuf::from(p));
            }
        }
        if let Some(p) = get("viewboard.pc_folder").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            m.insert(b'C', PathBuf::from(p));
        }
        Drives(m)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// FAT's characters for names besides letters and digits.
fn fat_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"$%'-_@~`!(){}^#&".contains(&c) || c >= 0x80
}

/// Whether `name` is a FAT 8.3 name (any case).
pub fn valid_83(name: &str) -> bool {
    let b = name.as_bytes();
    let (base, ext) = match name.find('.') {
        Some(i) => (&b[..i], &b[i + 1..]),
        None => (b, &b[..0]),
    };
    (1..=8).contains(&base.len()) && ext.len() <= 3 && base.iter().chain(ext).all(|&c| fat_char(c)) && !ext.contains(&b'.')
}

/// One directory entry as the PC sees it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub host: PathBuf,
    pub dir: bool,
    pub size: u32,
    pub mtime: u32,
    pub read_only: bool,
    pub hidden: bool,
}

impl Entry {
    /// FindFirst's attribute byte: 1 read-only, 2 hidden, 0x10 directory,
    /// 0x20 archive.
    fn attr(&self) -> u8 {
        (self.read_only as u8) | (self.hidden as u8) << 1 | if self.dir { 0x10 } else { 0x20 }
    }
}

/// A host time as a FAT date and time gives it to BFT: two-second steps
/// within FAT's range, as Mesa time.
pub fn mesa_time(t: SystemTime) -> u32 {
    let s = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let s = s.clamp(FAT_EPOCH, FAT_END) & !1;
    (s + MESA_UNIX) as u32
}

fn host_time(mesa: u32) -> SystemTime {
    let s = ((mesa as i64) - MESA_UNIX).clamp(FAT_EPOCH, FAT_END) & !1;
    UNIX_EPOCH + Duration::from_secs(s as u64)
}

fn entry_for(name: String, path: &Path, md: &std::fs::Metadata, hidden: bool) -> Entry {
    Entry {
        name,
        host: path.to_path_buf(),
        dir: md.is_dir(),
        size: if md.is_dir() { 0 } else { md.len().min(u32::MAX as u64) as u32 },
        mtime: mesa_time(md.modified().unwrap_or(UNIX_EPOCH)),
        read_only: md.permissions().readonly() && !md.is_dir(),
        hidden,
    }
}

/// The 8.3 alias of a host name: up to six FAT characters of the base,
/// "~N", and up to three of the extension.
fn alias(host: &str, n: u32) -> String {
    let (base, ext) = match host.rfind('.') {
        Some(i) if i > 0 => (&host[..i], &host[i + 1..]),
        _ => (host, ""),
    };
    let clean = |s: &str, k: usize| s.bytes().filter(|&c| c != b'.' && c != b' ' && c.is_ascii() && fat_char(c)).take(k).map(|c| c.to_ascii_uppercase() as char).collect::<String>();
    let tail = format!("~{n}");
    let mut b = clean(base, 8 - tail.len().min(7));
    if b.is_empty() {
        b.push('_');
    }
    let e = clean(ext, 3);
    if e.is_empty() { format!("{b}{tail}") } else { format!("{b}{tail}.{e}") }
}

/// The PC's view of host folder `dir`: every entry with its 8.3 name.
/// Host names that are 8.3 names keep them (upper case); the others, and
/// names that clash once upper-cased, get aliases.  Dot files are hidden.
pub fn read_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut items: Vec<(String, PathBuf)> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    items.sort();
    let mut taken = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut later = Vec::new();
    for (name, path) in items {
        let hidden = name.starts_with('.');
        let up = name.to_ascii_uppercase();
        if valid_83(&name) && !hidden && taken.insert(up.clone()) {
            if let Ok(md) = std::fs::metadata(&path) {
                out.push(entry_for(up, &path, &md, false));
            }
        } else {
            later.push((name, path, hidden));
        }
    }
    for (name, path, hidden) in later {
        let Ok(md) = std::fs::metadata(&path) else { continue };
        let mut n = 1;
        let a = loop {
            let a = alias(name.trim_start_matches('.'), n);
            if taken.insert(a.clone()) {
                break a;
            }
            n += 1;
        };
        out.push(entry_for(a, &path, &md, hidden));
    }
    Ok(out)
}

/// DOS wildcard match of an 8.3 name: name and extension separately, `*`
/// to the end of the part, `?` any one character.
fn wild_match(pattern: &str, name: &str) -> bool {
    fn part(p: &[u8], n: &[u8]) -> bool {
        let mut i = 0;
        for &c in p {
            match c {
                b'*' => return true,
                b'?' => i += 1,
                c => {
                    if n.get(i).map(|x| x.to_ascii_uppercase()) != Some(c.to_ascii_uppercase()) {
                        return false;
                    }
                    i += 1;
                }
            }
        }
        i >= n.len()
    }
    let split = |s: &str| match s.rfind('.') {
        Some(i) if s != "." && s != ".." => (s[..i].to_string(), s[i + 1..].to_string()),
        _ => (s.to_string(), String::new()),
    };
    let (pb, pe) = split(pattern);
    let (nb, ne) = split(name);
    if pattern == "*" {
        return true;
    }
    part(pb.as_bytes(), nb.as_bytes()) && part(pe.as_bytes(), ne.as_bytes())
}

// ---------------------------------------------------------------------------
// A session

#[derive(Debug)]
enum Op {
    /// In the command loop's STRGET.
    Idle,
    /// WriteDataFile: more of the record to write (`failed`: only skip it).
    Write { failed: bool },
    /// ReadDataFile: sending the file.
    Read { total: u64, first: bool },
    /// The command loop has ended: STRDELETE.
    Closing { eos_sent: bool },
    /// STRDELETE done: the process exits.
    Done,
}

struct OpenFile {
    file: File,
    path: PathBuf,
    /// Created by OpenWriteFile with the read-only attribute.
    make_read_only: bool,
}

/// sessionState bits.
const READING: u16 = 1;
const WRITING: u16 = 2;
const WRITTEN: u16 = 4;

pub struct Session {
    drives: Drives,
    drive: u8,
    /// Each drive's current directory, as 8.3 names.
    cwd: BTreeMap<u8, Vec<String>>,
    state: u16,
    open: Option<OpenFile>,
    last_modified: u32,
    file_size: u32,
    op: Op,
    get: Get,
    trace: bool,
}

impl Session {
    pub fn new(drives: Drives, trace: bool) -> Session {
        // BFTMAIN starts on the boot drive's root.
        let drive = if drives.0.contains_key(&b'C') { b'C' } else { drives.0.keys().next().copied().unwrap_or(b'C') };
        Session { drives, drive, cwd: BTreeMap::new(), state: 0x1000, open: None, last_modified: 0, file_size: 0, op: Op::Idle, get: Get::new(512, 1), trace }
    }

    /// Whether the session wants its stream closed (STRDELETE's StrClose).
    pub fn wants_close(&self) -> bool {
        matches!(self.op, Op::Done)
    }

    /// Run until the session must wait for Mesa; true if it did anything.
    pub fn run(&mut self, io: &mut PcIo) -> bool {
        let mut progress = false;
        loop {
            let step = match self.op {
                Op::Idle => self.command_loop(io),
                Op::Write { failed } => self.write_more(io, failed),
                Op::Read { .. } => self.read_more(io),
                Op::Closing { eos_sent } => self.closing(io, eos_sent),
                Op::Done => false,
            };
            if !step {
                return progress;
            }
            progress = true;
        }
    }

    /// One turn of BftParseStreamCommands: STRGET a command and do it.
    fn command_loop(&mut self, io: &mut PcIo) -> bool {
        let Some(r) = io.get(&mut self.get) else { return false };
        let (rc, comp, data) = r;
        if rc != 0 || comp & 4 != 0 {
            self.op = Op::Closing { eos_sent: false };
            return true;
        }
        if data.is_empty() {
            return true;
        }
        if self.trace {
            eprintln!("  bft: command {:02x} ({} bytes)", data[0], data.len());
        }
        self.dispatch(io, &data, comp);
        true
    }

    fn put(&mut self, io: &mut PcIo, data: &[u8], end_record: bool) {
        if io.put(data, end_record).is_err() {
            // BftPut: a closed stream ends the session.
            self.state |= 0x4000;
        }
    }

    fn reply(&mut self, io: &mut PcIo, code: u8) {
        self.put(io, &[code], true);
    }

    /// BftSendErrorRsp: FF, the code, the length and text of its message.
    fn error(&mut self, io: &mut PcIo, code: u16) {
        if self.trace {
            eprintln!("  bft: error {code}");
        }
        let text = message_text(code);
        let mut r = vec![RSP_ERROR];
        r.extend_from_slice(&code.to_le_bytes());
        r.extend_from_slice(&(text.len() as u16).to_le_bytes());
        r.extend_from_slice(text.as_bytes());
        self.put(io, &r, true);
    }

    fn done(&mut self, io: &mut PcIo) {
        self.reply(io, RSP_DONE);
    }

    fn dispatch(&mut self, io: &mut PcIo, d: &[u8], comp: u8) {
        match d[0] {
            SET_PATH => self.set_path(io, &string_arg(d)),
            PUSH => self.push(io, &string_arg(d)),
            POP => self.pop(io),
            LIST_FILES => self.list_files(io, &string_arg(d)),
            DELETE_FILE => self.delete_file(io, &FileInfo::parse(d)),
            OPEN_READ => self.open_read(io, &FileInfo::parse(d)),
            READ_DATA => self.read_data(io),
            // BftReadFileAttr and BftWriteFileAttr do nothing, not even reply.
            READ_ATTR | WRITE_ATTR => {}
            OPEN_WRITE => self.open_write(io, &FileInfo::parse(d)),
            WRITE_DATA => self.write_data(io, d, comp),
            CLOSE_FILE => self.close_file(io),
            END_STREAM => {
                self.state = 0x4000;
                self.done(io);
            }
            _ => {
                self.error(io, msg::BAD_COMMAND);
                self.done(io);
            }
        }
        if self.state & 0x4000 != 0 && matches!(self.op, Op::Idle) {
            self.op = Op::Closing { eos_sent: false };
        }
    }

    /// STRDELETE: send what is buffered, then an empty end-of-stream
    /// transfer, each once Mesa has taken the one before; then close.
    fn closing(&mut self, io: &mut PcIo, eos_sent: bool) -> bool {
        if io.closed() {
            self.op = Op::Done;
            return true;
        }
        io.flush();
        if io.busy() {
            return false;
        }
        if !eos_sent {
            io.send_flags(END_OF_STREAM);
            self.op = Op::Closing { eos_sent: true };
            return true;
        }
        self.op = Op::Done;
        true
    }

    // -----------------------------------------------------------------
    // Paths

    fn root(&self, drive: u8) -> Option<&PathBuf> {
        self.drives.0.get(&drive)
    }

    fn cwd(&self, drive: u8) -> Vec<String> {
        self.cwd.get(&drive).cloned().unwrap_or_default()
    }

    /// The host folder of a directory given as 8.3 components.
    fn host_dir(&self, drive: u8, comps: &[String]) -> Result<PathBuf, u16> {
        let mut p = self.root(drive).ok_or(err::INVALID_DRIVE)?.clone();
        for c in comps {
            let e = read_dir(&p).map_err(|_| err::PATH_NOT_FOUND)?;
            let f = e.into_iter().find(|e| e.dir && e.name.eq_ignore_ascii_case(c)).ok_or(err::PATH_NOT_FOUND)?;
            p = f.host;
        }
        Ok(p)
    }

    /// Split `path` into a drive, the directory's components (made
    /// absolute) and the last name.
    fn parse(&self, path: &str) -> Result<(u8, Vec<String>, String), u16> {
        let (drive, rest) = match path.as_bytes() {
            [l, b':', ..] if l.is_ascii_alphabetic() => (l.to_ascii_uppercase(), &path[2..]),
            _ => (self.drive, path),
        };
        if self.root(drive).is_none() {
            return Err(err::INVALID_DRIVE);
        }
        let mut comps = if rest.starts_with(['\\', '/']) { Vec::new() } else { self.cwd(drive) };
        let parts: Vec<&str> = rest.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        let (dirs, last) = match parts.split_last() {
            Some((l, d)) => (d, l.to_string()),
            None => (&parts[..], String::new()),
        };
        for p in dirs {
            match *p {
                "." => {}
                ".." => {
                    comps.pop().ok_or(err::PATH_NOT_FOUND)?;
                }
                p => comps.push(p.to_ascii_uppercase()),
            }
        }
        Ok((drive, comps, last))
    }

    /// DosChDir.
    fn chdir(&mut self, path: &str) -> Result<(), u16> {
        let (drive, mut comps, last) = self.parse(path)?;
        match last.as_str() {
            "" | "." => {}
            ".." => {
                comps.pop().ok_or(err::PATH_NOT_FOUND)?;
            }
            l => comps.push(l.to_ascii_uppercase()),
        }
        // Each component must be a directory; keep the names as listed.
        let mut p = self.root(drive).ok_or(err::INVALID_DRIVE)?.clone();
        let mut names = Vec::new();
        for c in &comps {
            let e = read_dir(&p).map_err(|_| err::PATH_NOT_FOUND)?;
            let f = e.into_iter().find(|e| e.dir && e.name.eq_ignore_ascii_case(c)).ok_or(err::PATH_NOT_FOUND)?;
            p = f.host;
            names.push(f.name);
        }
        self.cwd.insert(drive, names);
        Ok(())
    }

    /// The entry a file name refers to, and the folder it is in.
    fn lookup(&self, name: &str) -> Result<(PathBuf, String, Option<Entry>), u16> {
        let (drive, comps, last) = self.parse(name)?;
        let dir = self.host_dir(drive, &comps)?;
        if last.is_empty() {
            return Err(err::FILE_NOT_FOUND);
        }
        let e = read_dir(&dir).map_err(|_| err::PATH_NOT_FOUND)?.into_iter().find(|e| e.name.eq_ignore_ascii_case(&last));
        Ok((dir, last, e))
    }

    fn at_root(&self) -> bool {
        self.cwd(self.drive).is_empty()
    }

    /// Push, Pop and SetPath end alike: 01 if now at the root.
    fn root_reply(&mut self, io: &mut PcIo) {
        if self.at_root() {
            self.reply(io, RSP_ROOT);
        }
    }

    fn chdir_error(&mut self, io: &mut PcIo, e: u16) {
        let code = if e == err::FILE_NOT_FOUND || e == err::PATH_NOT_FOUND { msg::INVALID_PATH } else { msg::CHDIR_FAILED };
        self.error(io, code);
    }

    // -----------------------------------------------------------------
    // Commands

    /// 1: "X:\path": select the drive, change its directory.
    fn set_path(&mut self, io: &mut PcIo, path: &str) {
        let b = path.as_bytes();
        if b.len() < 2 || b[1] != b':' {
            self.error(io, msg::DRIVE_REQUIRED);
        } else {
            let l = b[0].to_ascii_uppercase();
            if !l.is_ascii_uppercase() || self.root(l).is_none() {
                self.error(io, msg::BAD_DRIVE);
            } else {
                self.drive = l;
                match self.chdir(&path[2..]) {
                    Ok(()) => self.root_reply(io),
                    Err(e) => self.chdir_error(io, e),
                }
            }
        }
        self.done(io);
    }

    /// 2: into a directory (no drive).
    fn push(&mut self, io: &mut PcIo, dir: &str) {
        if dir.as_bytes().get(1) == Some(&b':') {
            self.error(io, msg::DRIVE_NOT_ALLOWED);
        } else {
            match self.chdir(dir) {
                Ok(()) => self.root_reply(io),
                Err(e) => self.chdir_error(io, e),
            }
        }
        self.done(io);
    }

    /// 3: to the parent directory.
    fn pop(&mut self, io: &mut PcIo) {
        if self.at_root() {
            self.error(io, msg::POP_ROOT);
        } else if self.chdir("..").is_err() {
            self.error(io, msg::NO_ACCESS);
        } else {
            self.root_reply(io);
        }
        self.done(io);
    }

    /// 4: one 04 record per match (FindFirst attribute 0x31: files and
    /// directories, not hidden or system ones).
    fn list_files(&mut self, io: &mut PcIo, pattern: &str) {
        let pattern = if pattern.is_empty() { "*.*" } else { pattern };
        match self.find(pattern) {
            Ok(list) if list.is_empty() => {}
            Ok(list) => {
                for e in list {
                    let mut r = vec![RSP_FILE_INFO];
                    r.extend_from_slice(&0u32.to_le_bytes());
                    r.extend_from_slice(&e.mtime.to_le_bytes());
                    r.extend_from_slice(&e.size.to_le_bytes());
                    let a = e.attr();
                    r.push((a & 1) | if a & 0x10 != 0 { 8 } else { 0 } | (a & 0x20));
                    let n = e.name.as_bytes();
                    r.push(n.len() as u8);
                    r.extend_from_slice(n);
                    self.put(io, &r, true);
                }
            }
            // BftParseFindRC.
            Err(e) if e == err::FILE_NOT_FOUND || e == err::NO_MORE_FILES => {}
            Err(err::PATH_NOT_FOUND) => self.error(io, msg::INVALID_PATH),
            Err(err::INVALID_DRIVE) => self.error(io, msg::BAD_DRIVE),
            Err(_) => self.error(io, msg::SYSTEM_ERROR),
        }
        self.done(io);
    }

    /// DosFindFirst/Next: FAT lists "." and ".." first in a subdirectory.
    fn find(&self, pattern: &str) -> Result<Vec<Entry>, u16> {
        let (drive, comps, last) = self.parse(pattern)?;
        let dir = self.host_dir(drive, &comps)?;
        let md = std::fs::metadata(&dir).map_err(|_| err::PATH_NOT_FOUND)?;
        let mut all = Vec::new();
        if !comps.is_empty() {
            for n in [".", ".."] {
                all.push(entry_for(n.to_string(), &dir, &md, false));
            }
        }
        all.extend(read_dir(&dir).map_err(|_| err::PATH_NOT_FOUND)?);
        let last = if last.is_empty() { "*.*".to_string() } else { last };
        let list: Vec<Entry> = all.into_iter().filter(|e| !e.hidden && wild_match(&last, &e.name)).collect();
        if list.is_empty() {
            return Err(err::NO_MORE_FILES);
        }
        Ok(list)
    }

    /// DosOpen of an existing file for reading or deleting.
    fn open_existing(&self, name: &str) -> Result<(File, Entry), u16> {
        let (_, _, e) = self.lookup(name)?;
        let e = e.ok_or(err::FILE_NOT_FOUND)?;
        if e.dir {
            return Err(err::ACCESS_DENIED);
        }
        let f = File::open(&e.host).map_err(|e| os2_error(&e))?;
        Ok((f, e))
    }

    /// BftCompareFile: the file must still be what Mesa listed.
    fn compare(info: &FileInfo, e: &Entry) -> u16 {
        if e.mtime != info.last_modified {
            msg::DATE_DIFFERS
        } else if e.size != info.length {
            msg::SIZE_DIFFERS
        } else if e.dir {
            msg::DIRECTORY
        } else if e.hidden {
            msg::HIDDEN
        } else {
            0
        }
    }

    /// 5: delete the file Mesa listed.
    fn delete_file(&mut self, io: &mut PcIo, info: &FileInfo) {
        match self.open_existing(&info.name) {
            Err(e) => self.error(io, if e == err::FILE_NOT_FOUND || e == err::PATH_NOT_FOUND { msg::NOT_FOUND } else if e == err::INVALID_DRIVE { msg::BAD_DRIVE } else { msg::NO_ACCESS }),
            Ok((f, e)) => {
                drop(f);
                match Self::compare(info, &e) {
                    0 => {
                        let mut ok = true;
                        if e.read_only {
                            if let Ok(md) = std::fs::metadata(&e.host) {
                                let mut p = md.permissions();
                                #[expect(clippy::permissions_set_readonly_false, reason = "the guest cleared the file's read-only attribute")]
                                p.set_readonly(false);
                                ok = std::fs::set_permissions(&e.host, p).is_ok();
                            }
                        }
                        if !ok || std::fs::remove_file(&e.host).is_err() {
                            self.error(io, msg::CANNOT_DELETE);
                        }
                    }
                    code => self.error(io, code),
                }
            }
        }
        self.done(io);
    }

    /// 6: open the file Mesa listed for reading.
    fn open_read(&mut self, io: &mut PcIo, info: &FileInfo) {
        if self.state & (READING | WRITING) != 0 {
            self.error(io, msg::ALREADY_OPEN);
        } else {
            match self.open_existing(&info.name) {
                Err(err::INVALID_DRIVE) => self.error(io, msg::BAD_DRIVE),
                Err(_) => self.error(io, msg::NOT_FOUND),
                Ok((f, e)) => match Self::compare(info, &e) {
                    0 => {
                        self.state = (self.state | READING) & !WRITING;
                        self.file_size = e.size;
                        self.open = Some(OpenFile { file: f, path: e.host, make_read_only: false });
                    }
                    code => self.error(io, code),
                },
            }
        }
        self.done(io);
    }

    /// 7: send the file: 05, its size and data, then end the record.
    fn read_data(&mut self, io: &mut PcIo) {
        if self.state & READING == 0 || self.open.is_none() {
            self.error(io, msg::NO_FILE_OPEN);
            self.done(io);
            return;
        }
        self.op = Op::Read { total: 0, first: true };
    }

    /// ReadDataFile's loop, a few transfers at a time.
    fn read_more(&mut self, io: &mut PcIo) -> bool {
        let Op::Read { mut total, mut first } = self.op else { return false };
        if io.queued() >= 2 && !io.closed() {
            return false;
        }
        let size = self.file_size as u64;
        let mut failed = false;
        let mut n = 0;
        if total < size || first {
            let mut buf = vec![0u8; 512];
            let off = if first { 5 } else { 0 };
            let f = &mut self.open.as_mut().unwrap().file;
            match f.read(&mut buf[off..]) {
                Ok(k) => n = k,
                Err(_) => failed = true,
            }
            if n > 0 {
                let mut chunk = if first {
                    buf[0] = RSP_READ;
                    buf[1..5].copy_from_slice(&self.file_size.to_le_bytes());
                    buf
                } else {
                    buf
                };
                chunk.truncate(off + n);
                first = false;
                total += n as u64;
                self.put(io, &chunk, false);
            }
        }
        if !failed && total < size && n != 0 && self.state & 0x4000 == 0 {
            self.op = Op::Read { total, first };
            return true;
        }
        if !first {
            self.put(io, &[], true);
        }
        if total != size {
            self.error(io, msg::SIZE_DIFFERS);
        }
        if failed {
            self.error(io, msg::READ_FAILED);
        }
        self.done(io);
        self.op = if self.state & 0x4000 != 0 { Op::Closing { eos_sent: false } } else { Op::Idle };
        true
    }

    /// 9: open (or create) a file for writing.
    fn open_write(&mut self, io: &mut PcIo, info: &FileInfo) {
        if self.state & (READING | WRITING) != 0 {
            self.error(io, msg::ALREADY_OPEN);
            self.done(io);
            return;
        }
        // BftSetDriveType first: a drive that is not there.
        if self.parse(&info.name).is_err() {
            self.error(io, msg::BAD_DRIVE);
            self.done(io);
            return;
        }
        let mut renamed = None;
        let mut r = self.create(&info.name, info.attribute);
        if r.is_err() {
            match rename_83(&info.name) {
                None => {
                    self.error(io, msg::BAD_DRIVE);
                    self.done(io);
                    return;
                }
                Some(n) => {
                    r = self.create(&n, info.attribute);
                    if r.is_err() {
                        self.error(io, msg::CANNOT_CREATE);
                        self.done(io);
                        return;
                    }
                    renamed = Some(n);
                }
            }
        }
        let (of, existed) = r.unwrap();
        self.last_modified = info.last_modified;
        self.file_size = info.length;
        if let Some(n) = renamed {
            let mut d = vec![RSP_RENAMED];
            d.extend_from_slice(&(n.len() as u16).to_le_bytes());
            d.extend_from_slice(n.as_bytes());
            self.put(io, &d, true);
        }
        if existed {
            self.reply(io, RSP_EXISTS);
        } else {
            self.state |= WRITTEN;
            self.file_size = 0;
        }
        self.state = (self.state | WRITING) & !READING;
        self.open = Some(of);
        self.done(io);
    }

    /// DosOpen(create or open, read/write): the file and whether it existed.
    fn create(&self, name: &str, attr: u8) -> Result<(OpenFile, bool), u16> {
        let (dir, last, e) = self.lookup(name)?;
        if let Some(e) = e {
            if e.dir || e.read_only || e.hidden {
                return Err(err::ACCESS_DENIED);
            }
            let f = OpenOptions::new().read(true).write(true).open(&e.host).map_err(|e| os2_error(&e))?;
            return Ok((OpenFile { file: f, path: e.host, make_read_only: false }, true));
        }
        if !valid_83(&last) {
            return Err(err::INVALID_NAME);
        }
        let path = dir.join(last.to_ascii_uppercase());
        let f = OpenOptions::new().read(true).write(true).create_new(true).open(&path).map_err(|e| os2_error(&e))?;
        Ok((OpenFile { file: f, path, make_read_only: attr & 1 != 0 }, false))
    }

    /// 10: write the record's data (after a 4-byte length).
    fn write_data(&mut self, io: &mut PcIo, d: &[u8], comp: u8) {
        if self.state & WRITING == 0 || self.open.is_none() {
            self.error(io, msg::NO_FILE_OPEN);
            // Skip the rest of the record before answering.
            if comp & END_RECORD == 0 {
                self.op = Op::Write { failed: true };
                return;
            }
            self.done(io);
            return;
        }
        let mut failed = false;
        if self.file_size != 0 {
            // DosNewSize to the length given at open, once.
            let size = self.file_size as u64;
            if let Err(e) = self.open.as_mut().unwrap().file.set_len(size) {
                self.error(io, if os2_error(&e) == err::DISK_FULL { msg::DISK_FULL } else { msg::NOT_RESIZED });
                failed = true;
            }
            self.file_size = 0;
        }
        if !failed {
            self.state |= WRITTEN;
            failed = !self.write_bytes(io, d.get(5..).unwrap_or(&[]));
        }
        if comp & END_RECORD == 0 {
            self.op = Op::Write { failed };
        } else {
            self.done(io);
        }
    }

    fn write_bytes(&mut self, io: &mut PcIo, data: &[u8]) -> bool {
        if self.open.as_mut().unwrap().file.write_all(data).is_err() {
            self.error(io, msg::WRITE_FAILED);
            return false;
        }
        true
    }

    /// WriteDataFile's loop: STRGET the rest of the record.
    fn write_more(&mut self, io: &mut PcIo, failed: bool) -> bool {
        let Some((rc, comp, data)) = io.get(&mut self.get) else { return false };
        if rc != 0 || comp & 4 != 0 {
            self.state |= 0x4000;
            self.done(io);
            self.op = Op::Closing { eos_sent: false };
            return true;
        }
        let failed = failed || !self.write_bytes_if(io, failed, &data);
        if comp & END_RECORD != 0 {
            self.done(io);
            self.op = Op::Idle;
        } else {
            self.op = Op::Write { failed };
        }
        true
    }

    fn write_bytes_if(&mut self, io: &mut PcIo, skip: bool, data: &[u8]) -> bool {
        skip || self.write_bytes(io, data)
    }

    /// 12: close; a written file gets Mesa's date.
    fn close_file(&mut self, io: &mut PcIo) {
        let Some(of) = self.open.take() else {
            self.error(io, msg::NO_FILE_OPEN);
            self.done(io);
            return;
        };
        let mut ok = true;
        if self.state & WRITING != 0 && self.state & WRITTEN != 0 {
            let _ = of.file.sync_all();
            if of.file.set_modified(host_time(self.last_modified)).is_err() {
                self.error(io, msg::DATE_NOT_SET);
                ok = false;
            }
        }
        drop(of.file);
        if ok && of.make_read_only {
            if let Ok(md) = std::fs::metadata(&of.path) {
                let mut p = md.permissions();
                p.set_readonly(true);
                let _ = std::fs::set_permissions(&of.path, p);
            }
        }
        self.last_modified = 0;
        self.file_size = 0;
        self.state &= !(READING | WRITING | WRITTEN | 0x10);
        self.done(io);
    }
}

/// A command's string argument: a 2-byte length, then the text.
fn string_arg(d: &[u8]) -> String {
    let n = d.get(1..3).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).unwrap_or(0);
    let s = d.get(3..).unwrap_or(&[]);
    s[..n.min(s.len())].iter().take_while(|&&c| c != 0).map(|&c| c as char).collect()
}

/// fileInfoCmd: fileType, lastModified, length (u32 each), attribute,
/// name length, name.
#[derive(Debug, Default)]
struct FileInfo {
    last_modified: u32,
    length: u32,
    attribute: u8,
    name: String,
}

impl FileInfo {
    fn parse(d: &[u8]) -> FileInfo {
        let u32_at = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
        let n = d.get(14).copied().unwrap_or(0) as usize;
        let name = d.get(15..).unwrap_or(&[]).iter().take(n).take_while(|&&c| c != 0).map(|&c| c as char).collect();
        FileInfo { last_modified: u32_at(5), length: u32_at(9), attribute: d.get(13).copied().unwrap_or(0), name }
    }
}

/// BftRenameFile for a FAT drive: keep letters, digits and the last
/// period; the last eight characters of the base and three of the
/// extension.  None for an empty result.
pub fn rename_83(name: &str) -> Option<String> {
    let kept: Vec<u8> = name.bytes().filter(|c| c.is_ascii_alphanumeric() || *c == b'.').collect();
    let last = kept.iter().rposition(|&c| c == b'.');
    let mut out: Vec<u8> = kept.iter().enumerate().filter(|&(i, &c)| c != b'.' || Some(i) == last).map(|(_, &c)| c).collect();
    match out.iter().position(|&c| c == b'.') {
        None => {
            if out.len() > 8 {
                out = out[out.len() - 8..].to_vec();
            }
        }
        Some(p) => {
            let (base, ext) = out.split_at(p);
            let base = if base.len() > 8 { &base[base.len() - 8..] } else { base };
            let ext = &ext[1..ext.len().min(4)];
            let mut v = base.to_vec();
            v.push(b'.');
            v.extend_from_slice(ext);
            out = v;
        }
    }
    let s = String::from_utf8(out).ok()?;
    (!s.is_empty() && s != ".").then_some(s)
}
