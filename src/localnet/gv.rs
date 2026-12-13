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
//! Its registry holds the enabled accounts and the servers' connect
//! sites (`Cyan.pa` -> `5#1#`), with no groups.

use super::bsp::{Closed, Conn, Reader};
use super::services::Account;
use super::{bsp, PupNet};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) const ENQUIRY: u32 = 0o50;
const POLL: u32 = 0o52;

pub(super) fn listen<'a>(net: &Arc<PupNet>, accounts: &[Account], sites: impl Iterator<Item = (&'a str, u8)>) {
    let primary = net.ours[0];
    let network = net.pup_net;
    let mut individuals = HashMap::new();
    for account in accounts.iter().filter(|r| r.on && !r.user.trim().is_empty()) {
        individuals.entry(account.user.trim().to_ascii_lowercase()).or_insert_with(|| make_key(&account.password));
    }
    let connects = sites.map(|(name, host)| (format!("{}.pa", name.to_ascii_lowercase()), format!("{network:o}#{host:o}#"))).collect();
    let registry = Grapevine { individuals, groups: HashMap::new(), connects, stamp: [network, primary, 0x7f, 0, 0, 0] };
    let logger = net.clone();
    bsp::listen(net, primary, ENQUIRY, Arc::new(move |c| registry.serve(c, &|l| logger.log(l))));
    let reply = net.clone();
    net.listen(primary, POLL, Arc::new(move |p| {
        if p.ptype == 1 {
            reply.send(2, p.id, p.src, primary, POLL, &p.data);
        }
    }));
}

/// On the 3 Mb wire all the file server names address the same host.
/// BSP workers can send asynchronously, so poll at 1 ms of guest time.
pub(crate) struct Registration3 {
    net: Arc<PupNet>,
    replies: std::sync::mpsc::Receiver<Vec<u16>>,
    pub next_poll: u64,
}

impl Registration3 {
    pub fn new(network: u8, host: u8, services: &super::services::Services) -> Self {
        let (tx, replies) = std::sync::mpsc::channel();
        let net = Arc::new(PupNet {
            out: super::Output::Ethernet3(tx),
            pup_net: network,
            ours: vec![host],
            st: Default::default(),
            logging: std::env::var_os("DUNNOCK_NETLOG").is_some(),
            trace: false,
        });
        let sites = services.shares.iter()
            .filter(|s| services.file_server && !s.server.is_empty())
            .map(|s| (s.server.as_str(), host))
            .chain(std::iter::once(("Dunnock", host)));
        listen(&net, &services.accounts, sites);
        Self { net, replies, next_poll: 0 }
    }

    pub fn receive(&self, frame: &[u16]) -> bool {
        // Check the socket before decoding so boot and FTP stay on their
        // existing paths. The caller has already checked the Ethernet host.
        let socket = (frame[7] as u32) << 16 | frame[8] as u32;
        if !matches!(socket, POLL | ENQUIRY) && socket >> 16 != ENQUIRY {
            return false;
        }
        let host = self.net.ours[0];
        let handler = self.net.st.lock().unwrap().handlers.get(&(host, socket)).cloned();
        if let Some(handle) = handler {
            let bytes: Vec<_> = frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
            if let Some(p) = super::parse_pup(&bytes) {
                if p.dst.host == host || p.dst.host == 0 {
                    handle(&p);
                }
            }
        }
        true
    }

    pub fn poll(&mut self, now: u64) -> Option<Vec<u16>> {
        if now < self.next_poll {
            return None;
        }
        self.next_poll = now + 1_000_000;
        self.replies.try_recv().ok()
    }
}

impl Drop for Registration3 {
    fn drop(&mut self) {
        // The BSP listeners hold references back to the network.
        self.net.st.lock().unwrap().handlers.clear();
    }
}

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
    use super::*;
    use crate::localnet::{make_pup, parse_pup, words, Pup, PupAddr};
    use crate::machine::dolphin::ether3::{BootServer, Ether3Node};

    fn request(socket: u32, ptype: u8, data: Vec<u8>) -> Vec<u16> {
        let p = Pup {
            ptype, id: 42, data,
            dst: PupAddr { net: 1, host: 1, socket },
            src: PupAddr { net: 1, host: 0o105, socket: 0o777 },
        };
        let mut frame = vec![0x0145, 0o1000];
        frame.extend(words(&make_pup(&p)));
        frame
    }

    #[test]
    fn registration_without_boot_or_ftp_on_three_megabit_machines() {
        use crate::config::{Config, NetInterface};
        use crate::machine::Model;
        for model in [Model::Alto, Model::Dolphin, Model::Dorado] {
            let mut cfg = Config { model, net_interface: NetInterface::Local, ..Config::default() };
            let poll = request(POLL, 1, vec![1, 2, 3]);
            let mut off = BootServer::for_machine(&cfg, Default::default());
            off.receive(&poll, 0);
            assert!(off.poll(2_000_000).is_none());
            cfg.options.insert("localnet.grapevine".into(), "true".into());
            let mut server = BootServer::for_machine(&cfg, Default::default());
            server.receive(&request(4, 0o220, b"GrapevineRServer".to_vec()), 0);
            let name = server.poll(2_000_000).unwrap();
            assert_eq!(&name[12..15], &[0x101, 0, ENQUIRY as u16]);
            server.receive(&poll, 3_000_000);
            let reply = server.poll(4_000_000).unwrap();
            assert_eq!(reply[0], 0x4501);
            let bytes: Vec<_> = reply[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
            let p = parse_pup(&bytes).unwrap();
            assert_eq!((p.ptype, p.id, p.src.socket, p.data), (2, 42, POLL, vec![1, 2, 3]));
        }
    }

    #[test]
    fn registration_serves_the_first_enabled_matching_account_over_bsp() {
        use crate::localnet::services::Services;
        let services = Services {
            accounts: vec![
                Account { on: false, user: "Second.pa".into(), password: "disabled".into() },
                Account { on: true, user: "First.pa".into(), password: "first".into() },
                Account { on: true, user: "Second.pa".into(), password: "second".into() },
                Account { on: true, user: "SECOND.PA".into(), password: "duplicate".into() },
            ],
            ..Default::default()
        };
        let server = Registration3::new(1, 1, &services);
        let reply = |kind| loop {
            let frame = server.replies.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
            let bytes: Vec<_> = frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
            let p = parse_pup(&bytes).unwrap();
            if p.ptype == kind {
                break p;
            }
        };
        server.receive(&request(ENQUIRY, bsp::RFC, Vec::new()));
        let rfc = reply(bsp::RFC);
        let socket = u32::from_be_bytes(rfc.data[2..].try_into().unwrap());
        server.receive(&request(socket, bsp::ACK, vec![2, 0, 0, 1, 2, 0]));
        let mut auth = OP_AUTHENTICATE.to_be_bytes().to_vec();
        auth.extend(gvstring("second.PA"));
        auth.extend(make_key("second").into_iter().flat_map(u16::to_be_bytes));
        server.receive(&request(socket, bsp::DATA, auth));
        assert_eq!(reply(bsp::ADATA).data, [DONE, INDIVIDUAL]);
        server.receive(&request(socket, bsp::END, Vec::new()));
    }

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
