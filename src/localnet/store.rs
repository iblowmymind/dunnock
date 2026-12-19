//! The files a Pup file server publishes: shared host folders, each a
//! volume (top-level directory) on a named server.
//!
//! A folder is read one of two ways:
//!
//! - **An archive export** has a `MANIFEST.tsv`: one line per file, with
//!   its path under the folder (`top/DLion.germ!9`), type, size, creation
//!   date, author and status, as the Cedar 6.1 mirror of the PARC archive
//!   has.  Directory names on disk are lower case there; their real case
//!   comes from a title-case table, `dircase.tsv` in the folder or
//!   `../dircase/<folder>.tsv` beside it, mapping each directory
//!   (`top`) to its full name (`[Cyan]<Cedar6.1>Top>`).  Such a folder is
//!   served as the archive was: every version, with the recorded dates, and
//!   read-only.
//! - **Any other folder** is served as it is on disk: names keep their
//!   case, `name!3` is version 3 of `name` (a name without `!n` is version
//!   1), and the creation date is the file's modification time.  Files can
//!   be stored (as the next version, `name!n`) and deleted.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A shared folder: published as the volume `<volume>` of the server
/// `server` (empty: the only or default server).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub server: String,
    pub volume: String,
    pub dir: PathBuf,
}

impl Share {
    /// `[SERVER]NAME=folder`, `NAME=folder`, or a bare folder published under
    /// its own name on the default server.
    pub fn parse(spec: &str) -> Option<Share> {
        let spec = spec.trim();
        if spec.is_empty() {
            return None;
        }
        let (server, rest) = match spec.strip_prefix('[') {
            Some(r) => match r.split_once(']') {
                Some((s, tail)) => (s.trim().to_string(), tail.trim()),
                None => (String::new(), spec),
            },
            None => (String::new(), spec),
        };
        match rest.split_once('=') {
            Some((n, d)) if !n.contains(['/', '\\']) && !d.trim().is_empty() => {
                let dir = PathBuf::from(d.trim());
                Some(Share { server, volume: Self::volume_name(n, &dir), dir })
            }
            _ => {
                let dir = PathBuf::from(rest);
                Some(Share { server, volume: Self::default_name(&dir), dir })
            }
        }
    }

    pub fn volume_name(name: &str, dir: &Path) -> String {
        if name.trim().is_empty() { Self::default_name(dir) } else { name.trim().to_string() }
    }

    /// The name a folder is published under when none is given: its own.
    pub fn default_name(dir: &Path) -> String {
        dir.file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty()).unwrap_or("Files").to_string()
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Lower-case server name ("" when the share names none).
    pub server: String,
    /// Directory path: volume first.
    pub dirs: Vec<String>,
    pub name: String,
    pub version: u32,
    pub path: PathBuf,
    pub size: u64,
    /// Creation date as an FTP date string (`02-Jul-86 13:16:20 PDT`).
    pub date: String,
    pub author: String,
    /// "Text" or "Binary" when recorded; otherwise worked out from the bytes.
    pub ftype: Option<&'static str>,
    /// Index of the share; writes are allowed only in plain folders.
    pub share: usize,
}

impl Entry {
    /// `<Vol>sub>name!v`
    pub fn full(&self) -> String {
        format!("<{}>{}!{}", self.dirs.join(">"), self.name, self.version)
    }

    pub fn file_type(&self) -> &'static str {
        if let Some(t) = self.ftype {
            return t;
        }
        match std::fs::read(&self.path) {
            Ok(b) if b.iter().all(|&c| c < 0o200) => "Text",
            _ => "Binary",
        }
    }
}

struct Loaded {
    share: Share,
    archive: bool,
    entries: Vec<Entry>,
    scanned: Option<std::time::Instant>,
}

pub struct FileStore {
    shares: Mutex<Vec<Loaded>>,
    pub log: Vec<String>,
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Days since 1970-01-01 of a civil date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date (year, month, day) of a day since 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7) // 0 = Sunday
}

/// Day (since 1970) of the n-th (1-based) Sunday of a month, or the last
/// one for n = 0.
fn sunday(y: i64, m: u32, n: u32) -> i64 {
    if n == 0 {
        let next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
        let last = next - 1;
        last - weekday(last)
    } else {
        let first = days_from_civil(y, m, 1);
        first + (7 - weekday(first)) % 7 + 7 * (n as i64 - 1)
    }
}

/// US Pacific daylight time in force at this UTC instant, by the rules of
/// its year (to 1986: last Sunday of April; 1987-2006: first Sunday of
/// April, both to the last Sunday of October; since 2007: second Sunday
/// of March to the first Sunday of November; 2 AM local).
pub fn pacific_dst(unix: i64) -> bool {
    let local = unix - 8 * 3600;
    let (y, _, _) = civil_from_days(local.div_euclid(86_400));
    let (start, end) = if y >= 2007 {
        (sunday(y, 3, 2), sunday(y, 11, 1))
    } else if y >= 1987 {
        (sunday(y, 4, 1), sunday(y, 10, 0))
    } else {
        (sunday(y, 4, 0), sunday(y, 10, 0))
    };
    let t = local;
    t >= start * 86_400 + 2 * 3600 && t < end * 86_400 + 3600
}

/// An FTP date in Pacific time, as an IFS gives it.
pub fn ftp_date(unix: i64) -> String {
    let dst = pacific_dst(unix);
    let local = unix - if dst { 7 } else { 8 } * 3600;
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let r = local.rem_euclid(86_400);
    format!("{:02}-{}-{:02} {:02}:{:02}:{:02} {}", d, MONTHS[m as usize - 1], y.rem_euclid(100), r / 3600, r / 60 % 60, r % 60, if dst { "PDT" } else { "PST" })
}

/// Seconds since 1970 of an FTP or archive date (`02-Jul-86 13:16:20 PDT`,
/// `02-Jul-1986 ...`); zone names as an IFS knows them, Pacific if none.
pub fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split_whitespace();
    let dmy = it.next()?;
    let hms = it.next()?;
    let zone = it.next().unwrap_or("PST");
    let mut p = dmy.split('-');
    let d: u32 = p.next()?.parse().ok()?;
    let mon = p.next()?;
    // (A guest sends these; nothing says the bytes are a date, or ASCII.)
    let m = MONTHS.iter().position(|x| mon.get(..3).is_some_and(|mon| x.eq_ignore_ascii_case(mon)))? as u32 + 1;
    let mut y: i64 = p.next()?.parse().ok()?;
    if y < 100 {
        y += 1900;
    }
    if !(1..=31).contains(&d) || !(0..=9999).contains(&y) {
        return None;
    }
    let mut t = hms.split(':');
    let field = |v: Option<&str>| v.unwrap_or("0").parse::<u8>().ok().map(i64::from);
    let (hh, mm, ss) = (field(Some(t.next()?))?, field(Some(t.next()?))?, field(t.next())?);
    let off = match zone.to_ascii_uppercase().as_str() {
        "PST" => -8,
        "PDT" | "MST" => -7,
        "MDT" | "CST" => -6,
        "CDT" | "EST" => -5,
        "EDT" => -4,
        "GMT" | "UT" | "UTC" => 0,
        _ => -8,
    };
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss - off * 3600)
}

/// A date from an archive manifest.  The CHM listings (four-digit years)
/// give PST times an hour early outside the 1987-2006 daylight-time
/// window; dates taken from DF files (two-digit years) are true.
fn manifest_date(s: &str) -> String {
    let four = s.split('-').nth(2).is_some_and(|y| y.split(' ').next().is_some_and(|y| y.len() == 4));
    let Some(mut t) = parse_date(s) else { return s.to_string() };
    if four && s.trim_end().ends_with("PST") {
        // Local clock time as written.
        let local = t - 8 * 3600;
        let (y, _, _) = civil_from_days(local.div_euclid(86_400));
        let start = sunday(y, 4, 1) * 86_400 + 2 * 3600;
        let end = sunday(y, 10, 0) * 86_400 + 3600;
        if !(start <= local && local < end) {
            t += 3600;
            let local = t - 8 * 3600;
            let (y, m, d) = civil_from_days(local.div_euclid(86_400));
            let r = local.rem_euclid(86_400);
            return format!("{:02}-{}-{:02} {:02}:{:02}:{:02} PST", d, MONTHS[m as usize - 1], y.rem_euclid(100), r / 3600, r / 60 % 60, r % 60);
        }
    }
    // Same instant, IFS form (two-digit year), zone as written.
    let mut p = s.splitn(3, '-');
    let (d, mon, rest) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
    let (y, tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let y = if y.len() == 4 { &y[2..] } else { y };
    let _ = &mut t;
    format!("{:02}-{}-{} {}", d.parse::<u32>().unwrap_or(0), mon, y, tail)
}

/// `[Cyan]<Cedar6.1>Top>` -> ("Cyan", ["Cedar6.1", "Top"])
fn parse_title(t: &str) -> (String, Vec<String>) {
    let t = t.trim();
    let (server, rest) = match t.strip_prefix('[') {
        Some(r) => r.split_once(']').map_or(("", r), |(s, r)| (s, r)),
        None => ("", t),
    };
    let rest = rest.trim_start_matches('<').trim_end_matches('>');
    (server.to_string(), rest.split('>').filter(|c| !c.is_empty()).map(str::to_string).collect())
}

/// The title-case table for an archive folder.
fn dircase_for(dir: &Path) -> BTreeMap<String, (String, Vec<String>)> {
    let mut cands = vec![dir.join("dircase.tsv"), dir.join("DIRCASE.tsv")];
    if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
        cands.push(parent.join("dircase").join(format!("{}.tsv", name.to_string_lossy())));
    }
    let mut out = BTreeMap::new();
    for c in cands {
        let Ok(text) = std::fs::read_to_string(&c) else { continue };
        for line in text.lines() {
            if let Some((rel, title)) = line.split_once('\t') {
                out.insert(rel.trim().to_string(), parse_title(title));
            }
        }
        break;
    }
    out
}

fn split_version(leaf: &str) -> (String, u32) {
    if let Some((n, v)) = leaf.rsplit_once('!') {
        if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
            return (n.to_string(), v.parse().unwrap_or(1));
        }
    }
    (leaf.to_string(), 1)
}

fn mtime(p: &Path) -> i64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

impl Loaded {
    fn load(share: Share, k: usize) -> Loaded {
        let manifest = share.dir.join("MANIFEST.tsv");
        let mut l = Loaded { share, archive: manifest.is_file(), entries: Vec::new(), scanned: None };
        if l.archive {
            l.load_archive(k, &manifest);
        } else {
            l.scan(k);
        }
        l
    }

    fn load_archive(&mut self, k: usize, manifest: &Path) {
        let case = dircase_for(&self.share.dir);
        // The volume the table gives the folder itself, which the share's
        // own volume name replaces.
        let root = case.get("").and_then(|(_, d)| d.first().cloned());
        let server = self.share.server.to_ascii_lowercase();
        let Ok(text) = std::fs::read_to_string(manifest) else { return };
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 7 || f[6] != "ok" {
                continue;
            }
            let (d, leaf) = f[0].rsplit_once('/').unwrap_or(("", f[0]));
            let (name, version) = split_version(leaf);
            let (srv, mut dirs) = match case.get(d) {
                Some((s, dirs)) => (s.to_ascii_lowercase(), dirs.clone()),
                None => {
                    let mut v = vec![root.clone().unwrap_or_else(|| self.share.volume.clone())];
                    v.extend(d.split('/').filter(|c| !c.is_empty()).map(str::to_string));
                    (String::new(), v)
                }
            };
            if !self.share.volume.is_empty() {
                match (&root, dirs.first()) {
                    (Some(r), Some(first)) if first.eq_ignore_ascii_case(r) => dirs[0] = self.share.volume.clone(),
                    (None, _) if case.is_empty() => dirs[0] = self.share.volume.clone(),
                    _ => {}
                }
            }
            let ftype = match f[1] {
                "Text" => Some("Text"),
                "Binary" | "Tioga" => Some("Binary"),
                _ => None,
            };
            self.entries.push(Entry {
                server: if server.is_empty() { srv } else { server.clone() },
                dirs,
                name,
                version,
                path: self.share.dir.join(f[0]),
                size: f[2].parse().unwrap_or(0),
                date: manifest_date(f[3]),
                author: f[4].to_string(),
                ftype,
                share: k,
            });
        }
    }

    fn scan(&mut self, k: usize) {
        self.entries.clear();
        let server = self.share.server.to_ascii_lowercase();
        let mut stack = vec![(self.share.dir.clone(), vec![self.share.volume.clone()])];
        while let Some((dir, dirs)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let Some(n) = e.file_name().to_str().map(str::to_string) else { continue };
                if n.starts_with('.') {
                    continue;
                }
                let p = e.path();
                if p.is_dir() {
                    let mut d = dirs.clone();
                    d.push(n);
                    stack.push((p, d));
                } else if p.is_file() {
                    let (name, version) = split_version(&n);
                    let size = e.metadata().map_or(0, |m| m.len());
                    self.entries.push(Entry { server: server.clone(), dirs: dirs.clone(), name, version, date: ftp_date(mtime(&p)), path: p, size, author: String::new(), ftype: None, share: k });
                }
            }
        }
        self.scanned = Some(std::time::Instant::now());
    }
}

/// A file name as a request gives it: directory components (volume first),
/// with `*` and `#` patterns allowed, and the version wanted
/// (`H`, `L`, `*`, a number, or empty for the highest).
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub comps: Vec<String>,
    pub version: String,
}

impl Request {
    /// From `[server]<dir>sub>name!ver` (the server part is dropped), or
    /// from a directory and a name body.  A name with no directory is in
    /// `default_dir` (connect or login directory) when one is given.
    pub fn parse(dir: Option<&str>, body: &str, version: Option<&str>, default_dir: Option<&str>) -> Option<Request> {
        let split = |s: &str| -> Vec<String> { s.trim_start_matches('<').trim_end_matches('>').split('>').map(str::to_string).collect() };
        let body = match body.strip_prefix('[') {
            Some(r) => r.split_once(']').map_or(r, |x| x.1),
            None => body,
        };
        let mut comps = match (dir.filter(|d| !d.trim().is_empty()), body.starts_with('<')) {
            (_, true) => split(body),
            (Some(d), false) => {
                let mut v = split(d);
                v.extend(body.split('>').map(str::to_string));
                v
            }
            (None, false) => {
                let mut v = split(default_dir?);
                v.extend(body.split('>').map(str::to_string));
                v
            }
        };
        let last = comps.last_mut()?;
        let mut ver = version.unwrap_or("").to_string();
        if let Some((n, v)) = last.clone().split_once(['!', ';']) {
            *last = n.to_string();
            if ver.is_empty() {
                ver = v.to_string();
            }
        }
        let bad = |c: &String| c.is_empty() || c == "." || c == ".." || c.contains(['/', '\\', ':', '\0']);
        if comps.len() < 2 || comps.iter().any(bad) {
            return None;
        }
        Some(Request { comps, version: ver.trim().to_ascii_uppercase() })
    }
}

/// IFS pattern match: `*` any run (across `>`), `#` any one character;
/// case is ignored.
pub fn pattern(pat: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some(b'*') => (0..=n.len()).any(|k| go(&p[1..], &n[k..])),
            Some(b'#') => !n.is_empty() && go(&p[1..], &n[1..]),
            Some(&c) => n.first().is_some_and(|&d| d.eq_ignore_ascii_case(&c)) && go(&p[1..], &n[1..]),
        }
    }
    go(pat.as_bytes(), name.as_bytes())
}

impl FileStore {
    pub fn new(shares: Vec<Share>) -> FileStore {
        let mut log = Vec::new();
        let loaded: Vec<Loaded> = shares.into_iter().enumerate().map(|(k, s)| Loaded::load(s, k)).collect();
        for l in &loaded {
            log.push(format!(
                "ftp: [{}]<{}> = {} ({} files{})",
                l.share.server,
                l.share.volume,
                l.share.dir.display(),
                l.entries.len(),
                if l.archive { ", archive export" } else { "" }
            ));
        }
        FileStore { shares: Mutex::new(loaded), log }
    }

    /// The servers named by the shares, in order, without repeats (as given).
    pub fn servers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in self.shares.lock().unwrap().iter() {
            let mut names = vec![l.share.server.clone()];
            if l.archive && l.share.server.is_empty() {
                names = l.entries.iter().map(|e| e.server.clone()).collect();
            }
            for n in names {
                if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
                    out.push(n);
                }
            }
        }
        out
    }

    fn refresh(&self) {
        let mut sh = self.shares.lock().unwrap();
        for (k, l) in sh.iter_mut().enumerate() {
            if !l.archive && l.scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                l.scan(k);
            }
        }
    }

    /// Files matching a request on `server` (None: any server), each name's
    /// versions chosen as the request says.
    pub fn lookup(&self, server: Option<&str>, req: &Request) -> Vec<Entry> {
        self.refresh();
        let pat = req.comps.join(">");
        let server = server.map(str::to_ascii_lowercase);
        let sh = self.shares.lock().unwrap();
        let mut groups: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        for l in sh.iter() {
            for e in &l.entries {
                if let Some(s) = &server {
                    if !e.server.is_empty() && e.server != *s {
                        continue;
                    }
                }
                let full = format!("{}>{}", e.dirs.join(">"), e.name);
                if pattern(&pat, &full) {
                    groups.entry(full.to_ascii_lowercase()).or_default().push(e.clone());
                }
            }
        }
        let mut out = Vec::new();
        for (_, mut g) in groups {
            g.sort_by_key(|e| e.version);
            match req.version.as_str() {
                "" | "H" | "N" | "0" => out.push(g.pop().unwrap()),
                "L" | "-" => out.push(g.swap_remove(0)),
                "*" => out.extend(g),
                v => {
                    if let Ok(n) = v.parse::<u32>() {
                        out.extend(g.into_iter().filter(|e| e.version == n));
                    }
                }
            }
        }
        out
    }

    /// Whether the top-level directory exists on `server`.
    pub fn volume_exists(&self, server: Option<&str>, vol: &str) -> bool {
        let server = server.map(str::to_ascii_lowercase);
        self.shares.lock().unwrap().iter().any(|l| {
            l.entries.iter().any(|e| e.dirs[0].eq_ignore_ascii_case(vol) && server.as_ref().is_none_or(|s| e.server.is_empty() || e.server == *s))
                || (!l.archive && l.share.volume.eq_ignore_ascii_case(vol) && server.as_ref().is_none_or(|s| l.share.server.is_empty() || l.share.server.eq_ignore_ascii_case(s)))
        })
    }

    /// Where a stored file goes and the version it becomes: in a plain
    /// folder whose volume the name starts with, through existing
    /// subfolders (matched without regard to case), as the next version.
    pub fn store_target(&self, server: Option<&str>, req: &Request) -> Option<(PathBuf, Entry)> {
        if req.comps.iter().any(|c| c.contains(['*', '#'])) {
            return None;
        }
        self.refresh();
        let sh = self.shares.lock().unwrap();
        let (k, l) = sh.iter().enumerate().find(|(_, l)| {
            !l.archive && l.share.volume.eq_ignore_ascii_case(&req.comps[0]) && server.is_none_or(|s| l.share.server.is_empty() || l.share.server.eq_ignore_ascii_case(s))
        })?;
        let mut p = l.share.dir.clone();
        let mut dirs = vec![l.share.volume.clone()];
        for d in &req.comps[1..req.comps.len() - 1] {
            let existing = std::fs::read_dir(&p).ok().and_then(|rd| {
                rd.flatten().map(|e| e.path()).find(|q| q.is_dir() && q.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(d)))
            });
            p = existing.unwrap_or_else(|| p.join(d));
            dirs.push(p.file_name().unwrap().to_string_lossy().into_owned());
        }
        let name = req.comps.last().unwrap();
        let same: Vec<&Entry> = l.entries.iter().filter(|e| e.name.eq_ignore_ascii_case(name) && e.dirs.len() == dirs.len() && e.dirs.iter().zip(&dirs).all(|(a, b)| a.eq_ignore_ascii_case(b))).collect();
        let version = same.iter().map(|e| e.version).max().unwrap_or(0) + 1;
        let name = same.first().map_or(name.clone(), |e| e.name.clone());
        let path = p.join(format!("{name}!{version}"));
        let e = Entry { server: l.share.server.to_ascii_lowercase(), dirs, name, version, path: path.clone(), size: 0, date: String::new(), author: String::new(), ftype: None, share: k };
        Some((path, e))
    }

    /// Write a stored file and record it.
    ///
    /// The version `store_target` proposed may have been taken while the
    /// file was in transit (another connection storing the same name), so
    /// it is settled here, under the lock: the first one still free.
    pub fn store(&self, mut e: Entry, data: &[u8], date: &str) -> std::io::Result<Entry> {
        let mut sh = self.shares.lock().unwrap();
        let known = |e: &Entry| sh.get(e.share).is_some_and(|l| l.entries.iter().any(|x| x.path == e.path));
        while known(&e) || e.path.exists() {
            e.version += 1;
            e.path.set_file_name(format!("{}!{}", e.name, e.version));
        }
        if let Some(d) = e.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::host::media::write_atomic(&e.path, data)?;
        if let Some(t) = parse_date(date) {
            if let Ok(f) = std::fs::File::options().write(true).open(&e.path) {
                let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(t.max(0) as u64));
            }
        }
        e.size = data.len() as u64;
        e.date = date.to_string();
        if let Some(l) = sh.get_mut(e.share) {
            l.entries.push(e.clone());
            l.scanned = Some(std::time::Instant::now());
        }
        Ok(e)
    }

    /// Whether a file may be deleted (only in plain folders).
    pub fn writable(&self, e: &Entry) -> bool {
        self.shares.lock().unwrap().get(e.share).is_some_and(|l| !l.archive)
    }

    pub fn delete(&self, e: &Entry) -> std::io::Result<()> {
        if !self.writable(e) {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "Access denied"));
        }
        std::fs::remove_file(&e.path)?;
        let mut sh = self.shares.lock().unwrap();
        if let Some(l) = sh.get_mut(e.share) {
            l.entries.retain(|x| x.path != e.path);
        }
        Ok(())
    }
}

/// Seconds since 1901-01-01 GMT (the Pup and Alto time base) of an FTP date.
pub fn pup_time(date: &str) -> u32 {
    parse_date(date).map_or(0, |t| (t + 2_177_452_800) as u32)
}

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(parse_date("02-Jul-86 13:16:20 PDT"), Some(520_719_380));
        assert_eq!(ftp_date(520_719_380), "02-Jul-86 13:16:20 PDT");
        assert_eq!(ftp_date(533_000_000), "21-Nov-86 15:33:20 PST");
        // CHM listings: an hour early outside the 1987-2006 window.
        assert_eq!(manifest_date("28-Feb-1985 01:29:27 PST"), "28-Feb-85 02:29:27 PST");
        assert_eq!(manifest_date("26-Aug-1986 15:07:17 PDT"), "26-Aug-86 15:07:17 PDT");
        // Inside the window (in April 1986 the old rule still had PST).
        assert_eq!(manifest_date("10-Apr-1986 12:00:00 PST"), "10-Apr-86 12:00:00 PST");
        // DF dates are true.
        assert_eq!(manifest_date("18-Jun-85 15:47:08 PDT"), "18-Jun-85 15:47:08 PDT");
        assert_eq!(pup_time("01-Jan-01 00:00:00 GMT"), 0);
        // What a guest sends as a date need not be one (this one panicked).
        for not_a_date in ["5-4@\u{e9}\u{df}y 1:2", "1-Jan-99999999999 0:0", "1-Jan-86 999:0:0", "99-Jan-86 0:0", ""] {
            assert_eq!(parse_date(not_a_date), None, "{not_a_date}");
        }
    }

    #[test]
    fn requests() {
        let r = Request::parse(None, "[Cyan]<Cedar6.1>Top>DLion.germ!9", None, None).unwrap();
        assert_eq!(r.comps, ["Cedar6.1", "Top", "DLion.germ"]);
        assert_eq!(r.version, "9");
        let r = Request::parse(Some("<CedarUser>6.1"), "CedarUser.profile", Some("H"), None).unwrap();
        assert_eq!(r.comps, ["CedarUser", "6.1", "CedarUser.profile"]);
        assert!(Request::parse(None, "x.txt", None, None).is_none());
        assert_eq!(Request::parse(None, "x.txt", None, Some("Me")).unwrap().comps, ["Me", "x.txt"]);
        assert!(pattern("cedar6.1>top>*.df", "Cedar6.1>Top>BootEssentials.df"));
        assert!(pattern("a>#.c", "A>b.c"));
    }

    #[test]
    fn archive_and_plain_folders() {
        let base = std::env::temp_dir().join(format!("dunnock-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let arch = base.join("cedar6.1");
        std::fs::create_dir_all(arch.join("top")).unwrap();
        std::fs::create_dir_all(base.join("dircase")).unwrap();
        std::fs::write(arch.join("top").join("DLion.germ!8"), b"old").unwrap();
        std::fs::write(arch.join("top").join("DLion.germ!9"), b"new!").unwrap();
        std::fs::write(
            arch.join("MANIFEST.tsv"),
            "top/DLion.germ!8\tBinary\t3\t01-Jun-1986 10:00:00 PDT\tA.pa\t3\tok\ntop/DLion.germ!9\tBinary\t4\t13-Jun-1986 17:55:50 PDT\tAtkinson.pa\t4\tok\n",
        )
        .unwrap();
        std::fs::write(base.join("dircase").join("cedar6.1.tsv"), "\t[Cyan]<Cedar6.1>\ntop\t[Cyan]<Cedar6.1>Top>\n").unwrap();
        let plain = base.join("user");
        std::fs::create_dir_all(plain.join("Sub")).unwrap();
        std::fs::write(plain.join("Sub").join("Notes.txt"), b"hi").unwrap();
        let s = FileStore::new(vec![
            Share { server: "Cyan".into(), volume: "Cedar6.1".into(), dir: arch.clone() },
            Share { server: "Ivy".into(), volume: "CedarUser".into(), dir: plain.clone() },
        ]);
        assert_eq!(s.servers(), ["Cyan", "Ivy"]);
        let r = |n: &str| Request::parse(None, n, None, None).unwrap();
        let hits = s.lookup(Some("cyan"), &r("<cedar6.1>top>dlion.germ"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].full(), "<Cedar6.1>Top>DLion.germ!9");
        assert_eq!(hits[0].author, "Atkinson.pa");
        assert_eq!(s.lookup(Some("cyan"), &r("<Cedar6.1>Top>DLion.germ!*")).len(), 2);
        assert_eq!(s.lookup(Some("cyan"), &r("<Cedar6.1>Top>DLion.germ!L"))[0].version, 8);
        assert!(s.lookup(Some("ivy"), &r("<Cedar6.1>Top>DLion.germ")).is_empty());
        // A renamed volume replaces the table's.
        let s2 = FileStore::new(vec![Share { server: "Cyan".into(), volume: "Release".into(), dir: arch.clone() }]);
        assert_eq!(s2.lookup(None, &r("<Release>Top>*"))[0].dirs, ["Release", "Top"]);
        // Plain folders keep the file system's case; stores add versions.
        let hits = s.lookup(Some("ivy"), &r("<cedaruser>sub>notes.txt"));
        assert_eq!(hits[0].full(), "<CedarUser>Sub>Notes.txt!1");
        let (p, e) = s.store_target(Some("ivy"), &r("<CedarUser>sub>Notes.txt")).unwrap();
        assert_eq!(p, plain.join("Sub").join("Notes.txt!2"));
        s.store(e, b"two", "02-Jul-86 13:16:20 PDT").unwrap();
        let hits = s.lookup(Some("ivy"), &r("<CedarUser>Sub>Notes.txt"));
        assert_eq!((hits[0].version, hits[0].date.as_str()), (2, "02-Jul-86 13:16:20 PDT"));
        assert!(s.store_target(Some("cyan"), &r("<Cedar6.1>Top>x")).is_none());
        let _ = std::fs::remove_dir_all(base);
    }

    /// Two connections storing one name are both told the same next
    /// version; the second to finish used to overwrite the first.
    #[test]
    fn stores_in_transit_together_get_versions_of_their_own() {
        let dir = std::env::temp_dir().join(format!("dunnock-store-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = FileStore::new(vec![Share { server: "Ivy".into(), volume: "User".into(), dir: dir.clone() }]);
        let r = Request::parse(None, "<User>Notes.txt", None, None).unwrap();
        let (_, first) = s.store_target(None, &r).unwrap();
        let (_, second) = s.store_target(None, &r).unwrap();
        assert_eq!((first.version, second.version), (1, 1));
        let first = s.store(first, b"first", "").unwrap();
        let second = s.store(second, b"second", "").unwrap();
        assert_eq!((first.version, second.version), (1, 2));
        assert_eq!(std::fs::read(dir.join("Notes.txt!1")).unwrap(), b"first");
        assert_eq!(std::fs::read(dir.join("Notes.txt!2")).unwrap(), b"second");
        let all = s.lookup(None, &Request::parse(None, "<User>Notes.txt!*", None, None).unwrap());
        assert_eq!(all.iter().map(|e| e.version).collect::<Vec<_>>(), [1, 2]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
