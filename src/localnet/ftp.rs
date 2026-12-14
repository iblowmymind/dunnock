//! Pup FTP and LookupFile servers over the shared folders (see `store`),
//! written to answer Cedar 6.1's STP (STPImpl.mesa) as an IFS did.

use super::bsp::{Closed, Conn, Token};
use super::store::{now_unix, ftp_date, pup_time, Entry, FileStore, Request};
use super::{Pup, PupNet};
use std::sync::Arc;

const M_RETRIEVE: u8 = 1;
const M_STORE: u8 = 2;
const M_YES: u8 = 3;
const M_NO: u8 = 4;
const M_HERE_IS_FILE: u8 = 5;
const M_EOC: u8 = 6;
const M_COMMENT: u8 = 7;
const M_VERSION: u8 = 0o10;
const M_NEW_STORE: u8 = 0o11;
const M_ENUMERATE: u8 = 0o12;
const M_HERE_IS_PLIST: u8 = 0o13;
const M_NEW_ENUMERATE: u8 = 0o14;
const M_DELETE: u8 = 0o16;

const R_BAD_COMMAND: u8 = 1;
const R_ILLEGAL_DIRECTORY: u8 = 0o12;
const R_FILE_NOT_FOUND: u8 = 0o100;
const R_ACCESS_DENIED: u8 = 0o101;
const R_NOT_COMPLETED: u8 = 0o106;

pub fn parse_plist(b: &[u8]) -> Vec<(String, String)> {
    let s: Vec<char> = b.iter().map(|&c| c as char).collect();
    let mut out = Vec::new();
    let (mut prop, mut val, mut which) = (String::new(), String::new(), 0u8);
    let mut i = 0;
    while i < s.len() {
        let ch = s[i];
        if ch == '\'' && i + 1 < s.len() {
            i += 1;
            match which {
                2 => val.push(s[i]),
                1 => prop.push(s[i]),
                _ => {}
            }
        } else if ch == '(' {
            which = 1;
            prop.clear();
            val.clear();
        } else if ch == ' ' && which == 1 {
            which = 2;
        } else if ch == ')' {
            if which != 0 && !prop.is_empty() {
                out.push((prop.to_ascii_lowercase(), val.clone()));
            }
            which = 0;
        } else if which == 1 {
            prop.push(ch);
        } else if which == 2 {
            val.push(ch);
        }
        i += 1;
    }
    out
}

fn quote(v: &str) -> String {
    v.chars().flat_map(|c| if "()'".contains(c) { vec!['\'', c] } else { vec![c] }).collect()
}

pub(crate) fn plist_for(e: &Entry, desired: &[String]) -> Vec<u8> {
    let items: Vec<(&str, String)> = vec![
        ("Server-Filename", e.full()),
        ("Directory", e.dirs.join(">")),
        ("Name-Body", e.name.clone()),
        ("Version", e.version.to_string()),
        ("Creation-Date", e.date.clone()),
        ("Write-Date", e.date.clone()),
        ("Read-Date", e.date.clone()),
        ("Type", e.file_type().to_string()),
        ("Byte-Size", "8".into()),
        ("Size", e.size.to_string()),
        ("Author", e.author.clone()),
    ];
    let mut s = String::from("(");
    for (k, v) in items {
        if !desired.is_empty() && !desired.iter().any(|d| d.eq_ignore_ascii_case(k)) {
            continue;
        }
        s.push_str(&format!("({k} {})", quote(&v)));
    }
    s.push(')');
    s.into_bytes()
}

/// The FTP server of one host: `server` is the name it serves (None: all
/// shares).
pub struct Ftp {
    pub store: Arc<FileStore>,
    pub server: Option<String>,
    pub herald: String,
    /// Seconds to add to the host clock for dates of stored files without one.
    pub clock_offset: i64,
}

fn prop<'a>(pl: &'a [(String, String)], k: &str) -> Option<&'a str> {
    pl.iter().find(|(p, _)| p == k).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
}

fn read_until_mark(c: &Conn) -> Result<(Vec<u8>, u8), Closed> {
    let mut buf = Vec::new();
    loop {
        match c.next_token()? {
            Token::Mark(m) => return Ok((buf, m)),
            Token::Bytes(b) => buf.extend(b),
        }
    }
}

fn read_mark(c: &Conn) -> Result<u8, Closed> {
    loop {
        if let Token::Mark(m) = c.next_token()? {
            return Ok(m);
        }
    }
}

fn send_cmd(c: &Conn, mark: u8, code: u8, text: &str, eoc: bool) -> Result<(), Closed> {
    c.mark(mark)?;
    let mut b = vec![code];
    b.extend(text.bytes());
    c.write(&b)?;
    if eoc {
        c.mark(M_EOC)?;
    }
    Ok(())
}

impl Ftp {
    fn request(&self, pl: &[(String, String)]) -> Option<Request> {
        let default_dir = prop(pl, "connect-name").or_else(|| prop(pl, "user-name")).map(|u| u.split('.').next().unwrap_or(u).to_string());
        let body = prop(pl, "name-body").or_else(|| prop(pl, "server-filename"))?;
        Request::parse(prop(pl, "directory"), body, prop(pl, "version"), default_dir.as_deref())
    }

    pub fn serve(&self, c: &Conn, log: &dyn Fn(String)) -> Result<(), Closed> {
        log(format!("ftp: connection from {:?}", c.remote));
        loop {
            let mark = read_mark(c)?;
            let (body, _) = if mark == M_EOC { (Vec::new(), M_EOC) } else { read_until_mark(c)? };
            match mark {
                M_VERSION => {
                    log(format!("ftp: version {}", String::from_utf8_lossy(body.get(1..).unwrap_or(&[]))));
                    send_cmd(c, M_VERSION, 1, &self.herald, true)?;
                    c.flush()?;
                }
                M_COMMENT | M_EOC => {}
                M_RETRIEVE | M_NEW_ENUMERATE | M_ENUMERATE | M_DELETE => self.lookup_command(c, mark, &parse_plist(&body), log)?,
                M_NEW_STORE | M_STORE => self.store_command(c, mark, &parse_plist(&body), log)?,
                _ => {
                    log(format!("ftp: unhandled command mark {mark:o}"));
                    send_cmd(c, M_NO, R_BAD_COMMAND, "Unimplemented command", true)?;
                    c.flush()?;
                }
            }
        }
    }

    fn lookup_command(&self, c: &Conn, mark: u8, pl: &[(String, String)], log: &dyn Fn(String)) -> Result<(), Closed> {
        let desired: Vec<String> = pl.iter().filter(|(k, _)| k == "desired-property").map(|(_, v)| v.clone()).collect();
        let req = self.request(pl);
        let files = req.as_ref().map(|r| self.store.lookup(self.server.as_deref(), r)).unwrap_or_default();
        log(format!("ftp: {} {:?} -> {} file(s)", match mark { M_RETRIEVE => "retrieve", M_DELETE => "delete", M_ENUMERATE => "enumerate", _ => "directory" }, req, files.len()));
        if files.is_empty() {
            match &req {
                Some(r) if !self.store.volume_exists(self.server.as_deref(), &r.comps[0]) => {
                    send_cmd(c, M_NO, R_ILLEGAL_DIRECTORY, &format!("Directory \"{}\" does not exist", r.comps[0]), true)?
                }
                _ => send_cmd(c, M_NO, R_FILE_NOT_FOUND, "File not found", true)?,
            }
            return c.flush();
        }
        match mark {
            M_NEW_ENUMERATE => {
                c.mark(M_HERE_IS_PLIST)?;
                for f in &files {
                    c.write(&plist_for(f, &desired))?;
                }
                c.mark(M_EOC)?;
                c.flush()
            }
            M_ENUMERATE => {
                for f in &files {
                    c.mark(M_HERE_IS_PLIST)?;
                    c.write(&plist_for(f, &desired))?;
                }
                c.mark(M_EOC)?;
                c.flush()
            }
            M_DELETE => {
                for f in &files {
                    c.mark(M_HERE_IS_PLIST)?;
                    c.write(&plist_for(f, &[]))?;
                    c.mark(M_EOC)?;
                    c.flush()?;
                    let m = read_mark(c)?;
                    read_until_mark(c)?;
                    if m == M_YES {
                        match self.store.delete(f) {
                            Ok(()) => {
                                log(format!("ftp: deleted {}", f.full()));
                                send_cmd(c, M_YES, 0, "Deleted", false)?
                            }
                            Err(_) => send_cmd(c, M_NO, R_ACCESS_DENIED, "Access denied", false)?,
                        }
                    }
                }
                c.mark(M_EOC)?;
                c.flush()
            }
            _ => {
                for f in &files {
                    c.mark(M_HERE_IS_PLIST)?;
                    c.write(&plist_for(f, &[]))?;
                    c.mark(M_EOC)?;
                    c.flush()?;
                    let m = read_mark(c)?;
                    read_until_mark(c)?;
                    if m == M_YES {
                        match std::fs::read(&f.path) {
                            Ok(bytes) => {
                                log(format!("ftp:   sending {} ({} bytes)", f.full(), bytes.len()));
                                c.mark(M_HERE_IS_FILE)?;
                                c.write(&bytes)?;
                                c.mark(M_YES)?;
                                c.write(b"\0Transfer complete")?;
                            }
                            Err(e) => send_cmd(c, M_NO, R_NOT_COMPLETED, &e.to_string(), false)?,
                        }
                    }
                }
                c.mark(M_EOC)?;
                c.flush()
            }
        }
    }

    fn store_command(&self, c: &Conn, mark: u8, pl: &[(String, String)], log: &dyn Fn(String)) -> Result<(), Closed> {
        let req = self.request(pl);
        let target = req.as_ref().and_then(|r| self.store.store_target(self.server.as_deref(), r));
        let Some((_, mut entry)) = target else {
            log(format!("ftp: store {req:?} refused"));
            send_cmd(c, M_NO, R_ACCESS_DENIED, "Access denied", true)?;
            return c.flush();
        };
        entry.date = prop(pl, "creation-date").map(str::to_string).unwrap_or_else(|| ftp_date(now_unix() + self.clock_offset));
        entry.author = prop(pl, "user-name").unwrap_or("Unknown").to_string();
        let ftype = prop(pl, "type").unwrap_or("Binary");
        entry.ftype = Some(if ftype.eq_ignore_ascii_case("text") { "Text" } else { "Binary" });
        if mark == M_NEW_STORE {
            c.mark(M_HERE_IS_PLIST)?;
            c.write(&plist_for(&entry, &[]))?;
        } else {
            c.mark(M_YES)?;
            c.write(b"\0Ready")?;
        }
        c.mark(M_EOC)?;
        c.flush()?;
        let m = read_mark(c)?;
        if m != M_HERE_IS_FILE {
            read_until_mark(c)?;
            return Ok(());
        }
        let (data, end) = read_until_mark(c)?;
        read_until_mark(c)?; // code and text up to EOC
        if end == M_YES {
            let date = entry.date.clone();
            match self.store.store(entry, &data, &date) {
                Ok(e) => {
                    log(format!("ftp: stored {} ({} bytes)", e.full(), data.len()));
                    send_cmd(c, M_YES, 0, "Transfer complete", true)?;
                }
                Err(e) => send_cmd(c, M_NO, R_NOT_COMPLETED, &e.to_string(), true)?,
            }
        } else {
            send_cmd(c, M_NO, R_NOT_COMPLETED, "Not completed", true)?;
        }
        c.flush()
    }
}

/// Pup LookupFile (socket 61b): fileLookup (200b) is answered by
/// fileLookupReply (201b: version, creation time, length) or
/// fileLookupError (202b).
pub fn lookup_file(net: &Arc<PupNet>, host: u8, store: Arc<FileStore>, server: Option<String>) {
    let net2 = net.clone();
    net.listen(host, 0o61, Arc::new(move |p: &Pup| {
        if p.ptype != 0o200 {
            return;
        }
        let name = String::from_utf8_lossy(&p.data).into_owned();
        let hits = Request::parse(None, &name, None, None).map(|r| store.lookup(server.as_deref(), &r)).unwrap_or_default();
        if hits.len() == 1 {
            let f = &hits[0];
            let mut d = (f.version as u16).to_be_bytes().to_vec();
            d.extend_from_slice(&pup_time(&f.date).to_be_bytes());
            d.extend_from_slice(&(f.size as u32).to_be_bytes());
            net2.send(0o201, p.id, p.src, host, 0o61, &d);
            net2.log(format!("lookupfile: {name} -> {}", f.full()));
        } else {
            let mut d = vec![0, 0];
            d.extend_from_slice(b"File not found");
            net2.send(0o202, p.id, p.src, host, 0o61, &d);
            net2.log(format!("lookupfile: {name} -> not found"));
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_filename_uses_directory_property_when_relative() {
        let ftp = Ftp {
            store: Arc::new(FileStore::new(vec![])),
            server: None,
            herald: String::new(),
            clock_offset: 0,
        };
        let rel = parse_plist(b"((Directory Alto)(Server-Filename Executive.Run))");
        assert_eq!(ftp.request(&rel).unwrap().comps, ["Alto", "Executive.Run"]);
        let sub = parse_plist(b"((Directory <Lisp>Harmony>Basics>)(Server-Filename Lisp.run))");
        assert_eq!(ftp.request(&sub).unwrap().comps, ["Lisp", "Harmony", "Basics", "Lisp.run"]);
        let abs = parse_plist(b"((Directory Alto)(Server-Filename <Lisp>Harmony>Basics>Lisp.run!2))");
        let r = ftp.request(&abs).unwrap();
        assert_eq!(r.comps, ["Lisp", "Harmony", "Basics", "Lisp.run"]);
        assert_eq!(r.version, "2");
    }
}
