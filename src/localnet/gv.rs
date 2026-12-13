//! A small Grapevine registration server, enough for Cedar 6.1's
//! GrapevineUser package at login and for its server lookups
//! (GVLocateImpl, GVNamesImpl, GVProtocolImpl):
//!
//! - RSPoll (socket 52b): echoMe (1) is answered with iAmEcho (2), so
//!   GVLocate finds this server;
//! - RSEnquiry (socket 50b, a byte stream): Authenticate, ReadConnect,
//!   ReadMembers, Expand, CheckStamp, IsInList and ReadRemark, in
//!   Grapevine's encoding (an operation word, then RNames as a length, a
//!   maximum length and the characters padded to a word).
//!
//! Its registry is one individual (the user name and password from the
//! settings), the servers' connect sites (`Cyan.pa` -> `5#1#`) and no
//! groups.

use super::bsp::{Closed, Conn, Reader};
use std::collections::HashMap;

const OP_EXPAND: u16 = 1;
const OP_READ_MEMBERS: u16 = 2;
const OP_READ_OWNERS: u16 = 3;
const OP_READ_FRIENDS: u16 = 4;
const OP_CHECK_STAMP: u16 = 6;
const OP_READ_CONNECT: u16 = 7;
const OP_READ_REMARK: u16 = 8;
const OP_AUTHENTICATE: u16 = 9;
const OP_IS_IN_LIST: u16 = 46;

const DONE: u8 = 0;
const BAD_OPERATION: u8 = 4;
const BAD_RNAME: u8 = 6;
const BAD_PASSWORD: u8 = 7;
const GROUP: u8 = 0;
const INDIVIDUAL: u8 = 1;
const NOT_FOUND: u8 = 2;

/// GVBasics.MakeKey: the password folded into four words.
pub fn make_key(password: &str) -> [u16; 4] {
    let mut key = [0u16; 4];
    for (i, ch) in password.chars().enumerate() {
        let c = ch.to_ascii_lowercase() as u32 as u16;
        let j = (i / 2) % 4;
        key[j] ^= c.wrapping_shl(if i % 2 == 0 { 9 } else { 1 });
    }
    key
}

fn rname(r: &mut Reader) -> Result<String, Closed> {
    let n = r.word()? as usize;
    r.word()?;
    let b = r.get(n + (n & 1))?;
    Ok(b[..n].iter().map(|&c| c as char).collect())
}

fn gvstring(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u16).to_be_bytes().to_vec();
    v.extend_from_slice(&(s.len() as u16).to_be_bytes());
    v.extend(s.bytes());
    if s.len() & 1 == 1 {
        v.push(0);
    }
    v
}

pub struct Grapevine {
    pub individuals: HashMap<String, [u16; 4]>,
    pub groups: HashMap<String, Vec<String>>,
    pub connects: HashMap<String, String>,
    /// The timestamp given with group answers: net, host, time.
    pub stamp: [u8; 6],
}

impl Grapevine {
    fn kind(&self, name: &str) -> u8 {
        let n = name.to_ascii_lowercase();
        if self.individuals.contains_key(&n) || self.connects.contains_key(&n) {
            INDIVIDUAL
        } else if self.groups.contains_key(&n) {
            GROUP
        } else {
            NOT_FOUND
        }
    }

    pub fn serve(&self, c: &Conn, log: &dyn Fn(String)) -> Result<(), Closed> {
        let mut r = Reader::new(c);
        loop {
            let op = r.word()?;
            let name = rname(&mut r)?;
            let lname = name.to_ascii_lowercase();
            let k = self.kind(&name);
            let out: Vec<u8> = match op {
                OP_AUTHENTICATE => {
                    let b = r.get(8)?;
                    let key = [0, 2, 4, 6].map(|i| u16::from_be_bytes([b[i], b[i + 1]]));
                    let out = match self.individuals.get(&lname) {
                        None => vec![BAD_RNAME, k],
                        Some(want) if *want != key => vec![BAD_PASSWORD, INDIVIDUAL],
                        Some(_) => vec![DONE, INDIVIDUAL],
                    };
                    log(format!("gv: authenticate {name} -> {}", if out[0] == DONE { "ok" } else { "refused" }));
                    out
                }
                OP_EXPAND | OP_READ_MEMBERS | OP_READ_OWNERS | OP_READ_FRIENDS | OP_CHECK_STAMP => {
                    r.get(6)?;
                    if k == NOT_FOUND {
                        vec![BAD_RNAME, NOT_FOUND]
                    } else if op == OP_CHECK_STAMP {
                        let mut v = vec![DONE, k];
                        v.extend_from_slice(&self.stamp);
                        v
                    } else if k != GROUP {
                        vec![BAD_RNAME, k]
                    } else {
                        let members: &[String] = if matches!(op, OP_EXPAND | OP_READ_MEMBERS) { &self.groups[&lname] } else { &[] };
                        let body: Vec<u8> = members.iter().flat_map(|m| gvstring(m)).collect();
                        let mut v = vec![DONE, GROUP];
                        v.extend_from_slice(&self.stamp);
                        v.extend_from_slice(&((body.len() / 2) as u16).to_be_bytes());
                        v.extend(body);
                        v
                    }
                }
                OP_READ_CONNECT => match self.connects.get(&lname) {
                    Some(site) => {
                        let mut v = vec![DONE, INDIVIDUAL];
                        v.extend(gvstring(site));
                        v
                    }
                    None => vec![BAD_RNAME, k],
                },
                OP_READ_REMARK => {
                    if k == GROUP {
                        let mut v = vec![DONE, GROUP];
                        v.extend(gvstring(""));
                        v
                    } else {
                        vec![BAD_RNAME, k]
                    }
                }
                OP_IS_IN_LIST => {
                    let member = rname(&mut r)?;
                    r.get(3)?;
                    if k == GROUP {
                        let yes = self.groups[&lname].iter().any(|m| m.eq_ignore_ascii_case(&member));
                        vec![DONE, GROUP, yes as u8]
                    } else {
                        vec![BAD_RNAME, k]
                    }
                }
                _ => {
                    log(format!("gv: unhandled operation {op} {name}"));
                    vec![BAD_OPERATION, NOT_FOUND]
                }
            };
            if op != OP_AUTHENTICATE {
                log(format!("gv: operation {op} {name} -> {}", out[0]));
            }
            c.write(&out)?;
            c.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn key() {
        // GVBasics.MakeKey of "cedar": c<<9 ^ ..., e<<1, ...
        let k = super::make_key("cedar");
        assert_eq!(k[0], (b'c' as u16) << 9 ^ (b'e' as u16) << 1);
        assert_eq!(k[1], (b'd' as u16) << 9 ^ (b'a' as u16) << 1);
        assert_eq!(k[2], (b'r' as u16) << 9);
        assert_eq!(super::make_key("CEDAR"), k);
    }
}
