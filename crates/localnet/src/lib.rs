//! Local network services: the servers a Xerox workstation found on its
//! Ethernet at PARC.  Dunnock uses them as the Ethernet attachment "Local
//! network services", where they take the place of a network and answer
//! the emulated machine directly; nothing here knows about the emulator,
//! so a stand-alone server can use them as they are.  A client hands frames
//! in and takes frames out through [`LocalLink`] (10 Mb Ethernet) or
//! [`Pup3`] (3 Mb Ethernet), with the [`services::Services`] it wants on:
//!
//! - **XNS boot** (Boot protocol SimpleRequest/SimpleData, packet type 9,
//!   socket 10): the Ethernet ("6") boot, sending a boot file by its 48-bit
//!   number in 512-byte pages, germs with their checksum word set as
//!   BootSmash -c does; and its SPP variant (sppRequest), the file in SPP
//!   data packets each pulled by the requester's acknowledgement, as the
//!   XGV-PC (ViewBoard) germ asks for its boot file;
//! - **Pup on the 10 Mb Ethernet**: Pup host numbers for the workstation
//!   (XNS socket 9, as MiniEthernetDriverDLion asks, and 10 Mb Pup address
//!   translation, Ethernet type 1001b); the Pup misc services (socket 4:
//!   time, name lookup, address lookup), gateway information (socket 2) and
//!   the EFTP boot server (bootFileSend, 244b);
//! - **Pup FTP** (socket 3), **Leaf** random-access file service (socket 43b,
//!   packet type 260b, sequenced by Sequin) and **LookupFile** (socket 61b)
//!   over the shared folders, each published as a volume of a named server
//!   (Cyan, Ivy, ...), every server a Pup host of its own;
//! - **Grapevine** (RSPoll 52b, RSEnquiry 50b), authenticating configured
//!   users on both 3 Mb and 10 Mb Ethernet.
//!
//! The protocol behaviour follows the Cedar 6.1 sources these were written
//! against (PupStreamImpl, STPImpl, GVLocateImpl, GVNamesImpl,
//! MiniEthernetDriverDLion) and the IFS and Grapevine servers they talked to.
//!
//! Alongside them are the host pieces they stand on, which the emulator
//! uses too: [`clock::RunClock`] (host time that stops while the client is
//! paused), [`time`] (calendar dates and clock offsets) and
//! [`fs::write_atomic`].

mod boot;
pub mod bsp;
pub mod clock;
pub mod fs;
pub mod time;
pub mod ftp;
pub mod gv;
pub mod leaf;
pub mod services;
pub mod store;

use boot::Boot;
use clock::RunClock;
use time::{ClockOffset, DateTime};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// This server's 48-bit Ethernet address.
pub const SERVER_MAC: [u8; 6] = [0x00, 0x00, 0xaa, 0x00, 0x00, 0x86];
/// The Pup network number of the emulated Ethernet (5, as parcnet's).
pub const PUP_NET: u8 = 0o5;
/// First Pup host number given to workstations.
const CLIENT_BASE: u8 = 0o100;

const ET_PUP: [u8; 2] = [0x02, 0x00];
const ET_PUP_TRANS: [u8; 2] = [0x02, 0x01];
const ET_XNS: [u8; 2] = [0x06, 0x00];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PupAddr {
    pub net: u8,
    pub host: u8,
    pub socket: u32,
}

#[derive(Clone, Debug)]
pub struct Pup {
    pub ptype: u8,
    pub id: u32,
    pub dst: PupAddr,
    pub src: PupAddr,
    pub data: Vec<u8>,
}

pub type Handler = Arc<dyn Fn(&Pup) + Send + Sync>;

fn ones_add(a: u16, b: u16) -> u16 {
    let c = a as u32 + b as u32;
    let c = if c > 0xffff { (c & 0xffff) + 1 } else { c };
    if c == 0xffff { 0 } else { c as u16 }
}

/// The Pup checksum (ones-complement add and left cycle) of words.
pub fn pup_checksum(words: impl Iterator<Item = u16>, mut cs: u16) -> u16 {
    for w in words {
        cs = ones_add(cs, w).rotate_left(1);
    }
    cs
}

fn words(b: &[u8]) -> impl Iterator<Item = u16> + '_ {
    b.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))
}

/// The XNS checksum: ones-complement add and left cycle, 177777 for none.
pub fn xns_checksum(b: &[u8]) -> u16 {
    let mut s: u32 = 0;
    for w in words(b) {
        s += w as u32;
        s = (s & 0xffff) + (s >> 16);
        s = ((s << 1) & 0xffff) | (s >> 15);
    }
    if s == 0xffff { 0 } else { s as u16 }
}

/// BootSmash -c: replace a germ's last word so that its Pup checksum is 0.
pub fn smash_checksum(data: &[u8]) -> Vec<u8> {
    let n = data.len() / 2;
    if n < 2 {
        return data.to_vec();
    }
    let mut w: Vec<u16> = words(&data[..2 * n]).collect();
    let cs = pup_checksum(w.iter().copied(), 0);
    let old = w[n - 1];
    // NewValueToMakeChecksumZero[cs, old, n-1, n]: cycle right by one.
    let new = ones_add(ones_add(0, !cs).rotate_right(1), old);
    w[n - 1] = new;
    debug_assert_eq!(pup_checksum(w.iter().copied(), 0), 0);
    let mut out: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).collect();
    out.extend_from_slice(&data[2 * n..]);
    out
}

pub fn make_pup(p: &Pup) -> Vec<u8> {
    let len = 22 + p.data.len();
    let mut b = Vec::with_capacity(len + 1);
    b.extend_from_slice(&(len as u16).to_be_bytes());
    b.push(0);
    b.push(p.ptype);
    b.extend_from_slice(&p.id.to_be_bytes());
    b.extend_from_slice(&[p.dst.net, p.dst.host]);
    b.extend_from_slice(&p.dst.socket.to_be_bytes());
    b.extend_from_slice(&[p.src.net, p.src.host]);
    b.extend_from_slice(&p.src.socket.to_be_bytes());
    b.extend_from_slice(&p.data);
    if b.len() & 1 == 1 {
        b.push(0);
    }
    let cs = pup_checksum(words(&b), 0);
    b.extend_from_slice(&(if cs == 0xffff { 0 } else { cs }).to_be_bytes());
    b
}

pub fn parse_pup(b: &[u8]) -> Option<Pup> {
    if b.len() < 22 {
        return None;
    }
    let len = u16::from_be_bytes([b[0], b[1]]) as usize;
    if len < 22 || b.len() < len {
        return None;
    }
    let nw = (len - 1) / 2;
    if b.len() < 2 * nw + 2 {
        return None;
    }
    let cs = u16::from_be_bytes([b[2 * nw], b[2 * nw + 1]]);
    if cs != 0xffff && cs != pup_checksum(words(&b[..2 * nw]), 0) {
        return None;
    }
    Some(Pup {
        ptype: b[3],
        id: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        dst: PupAddr { net: b[8], host: b[9], socket: u32::from_be_bytes([b[10], b[11], b[12], b[13]]) },
        src: PupAddr { net: b[14], host: b[15], socket: u32::from_be_bytes([b[16], b[17], b[18], b[19]]) },
        data: b[20..len - 2].to_vec(),
    })
}

#[derive(Default)]
struct NetState {
    hosts: HashMap<[u8; 6], u8>,
    macs: HashMap<u8, [u8; 6]>,
    handlers: HashMap<(u8, u32), Handler>,
}

enum Output {
    Ethernet10(Sender<Vec<u8>>),
    Ethernet3(Sender<Vec<u16>>),
}

/// Local Pup sockets shared by both Ethernet transports.
pub struct PupNet {
    /// The time the servers' timers run on: it stops while the machine is
    /// paused, as the guest's own time does.
    pub clock: RunClock,
    /// The machine's end of the network is gone (it was reset or powered
    /// off): every server thread ends at its next look.
    gone: AtomicBool,
    out: Output,
    pub pup_net: u8,
    /// Host numbers answered here; the first answers broadcasts.
    pub ours: Vec<u8>,
    st: Mutex<NetState>,
    logging: bool,
    /// DUNNOCK_NETLOG=2: every frame.
    trace: bool,
}

impl PupNet {
    pub fn gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    /// The machine let go of its network: stop the servers.  (The
    /// listeners hold references back to the network, hence the clear.)
    fn hang_up(&self) {
        self.gone.store(true, Ordering::Relaxed);
        self.st.lock().unwrap().handlers.clear();
    }

    pub fn log(&self, s: String) {
        if self.logging {
            eprintln!("localnet: {s}");
        }
    }

    pub fn listen(&self, host: u8, socket: u32, h: Handler) {
        self.st.lock().unwrap().handlers.insert((host, socket), h);
    }

    pub fn unlisten(&self, host: u8, socket: u32) {
        self.st.lock().unwrap().handlers.remove(&(host, socket));
    }

    fn frame(&self, dst: [u8; 6], ether_type: [u8; 2], body: &[u8]) {
        let mut f = Vec::with_capacity(14 + body.len());
        f.extend_from_slice(&dst);
        f.extend_from_slice(&SERVER_MAC);
        f.extend_from_slice(&ether_type);
        f.extend_from_slice(body);
        if f.len() < 60 {
            f.resize(60, 0);
        }
        if self.trace {
            self.log(format!("out {} > {} {:02x}{:02x} {} bytes {}", hex(&f[6..12]), hex(&f[0..6]), f[12], f[13], f.len(), hex(&f[14..f.len().min(40)])));
        }
        if let Output::Ethernet10(tx) = &self.out {
            let _ = tx.send(f);
        }
    }

    pub fn send(&self, ptype: u8, id: u32, dst: PupAddr, src_host: u8, src_socket: u32, data: &[u8]) {
        let p = Pup { ptype, id, dst, src: PupAddr { net: self.pup_net, host: src_host, socket: src_socket }, data: data.to_vec() };
        if let Output::Ethernet3(tx) = &self.out {
            let mut frame = vec![u16::from_be_bytes([dst.host, src_host]), u16::from_be_bytes(ET_PUP)];
            frame.extend(words(&make_pup(&p)));
            let _ = tx.send(frame);
            return;
        }
        let mac = if dst.host == 0 { Some([0xff; 6]) } else { self.st.lock().unwrap().macs.get(&dst.host).copied() };
        let Some(mac) = mac else {
            self.log(format!("pup: no route to {:o}#{:o}#", dst.net, dst.host));
            return;
        };
        self.frame(mac, ET_PUP, &make_pup(&p));
    }

    fn host_for(&self, mac: [u8; 6]) -> u8 {
        let mut st = self.st.lock().unwrap();
        if let Some(&h) = st.hosts.get(&mac) {
            return h;
        }
        let h = CLIENT_BASE.wrapping_add(st.hosts.len() as u8);
        st.hosts.insert(mac, h);
        st.macs.insert(h, mac);
        drop(st);
        self.log(format!("pup: {:o}#{h:o}# is {}", self.pup_net, hex(&mac)));
        h
    }

    fn receive(&self, f: &[u8], xns: &dyn Fn(&[u8])) {
        if f.len() < 14 {
            return;
        }
        if self.trace {
            self.log(format!("in  {} > {} {:02x}{:02x} {} bytes {}", hex(&f[6..12]), hex(&f[0..6]), f[12], f[13], f.len(), hex(&f[14..f.len().min(40)])));
        }
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        match [f[12], f[13]] {
            ET_XNS => {
                if !self.xns_translation(f) {
                    xns(f);
                }
            }
            ET_PUP_TRANS => {
                // [10101b, big(3 words), small host, filler]
                if f.len() >= 24 && u16::from_be_bytes([f[14], f[15]]) == 0o10101 {
                    let small = f[22];
                    if self.ours.contains(&small) {
                        let mut b = 0o7070u16.to_be_bytes().to_vec();
                        b.extend_from_slice(&SERVER_MAC);
                        b.extend_from_slice(&[small, 0]);
                        self.frame(src_mac, ET_PUP_TRANS, &b);
                    }
                }
            }
            ET_PUP => {
                let Some(p) = parse_pup(&f[14..]) else {
                    self.log("pup: bad checksum".into());
                    return;
                };
                if p.src.host != 0 {
                    let mut st = self.st.lock().unwrap();
                    st.macs.entry(p.src.host).or_insert(src_mac);
                }
                let host = if p.dst.host == 0 { self.ours[0] } else { p.dst.host };
                if !self.ours.contains(&host) {
                    return;
                }
                let h = self.st.lock().unwrap().handlers.get(&(host, p.dst.socket)).cloned();
                match h {
                    Some(h) => h(&p),
                    None => self.log(format!(
                        "pup: type {:o} to {:o}#{:o}#{:o} from {:o}#{:o}#{:o}: no listener",
                        p.ptype, p.dst.net, p.dst.host, p.dst.socket, p.src.net, p.src.host, p.src.socket
                    )),
                }
            }
            _ => {}
        }
    }

    /// Pup address translation over XNS (socket 9), as the germ's
    /// MiniEthernetDriverDLion.GetEthernet1Address asks for its Pup host.
    fn xns_translation(&self, f: &[u8]) -> bool {
        let idp = &f[14..];
        if idp.len() < 42 || u16::from_be_bytes([idp[16], idp[17]]) != 9 {
            return false;
        }
        let ln = (u16::from_be_bytes([idp[2], idp[3]]) as usize).min(idp.len());
        let payload = &idp[30..ln];
        if payload.len() < 12 || u16::from_be_bytes([payload[4], payload[5]]) != 1 {
            return true;
        }
        let who: [u8; 6] = payload[6..12].try_into().unwrap();
        let host = self.host_for(who);
        let mut body = payload[0..4].to_vec();
        body.extend_from_slice(&2u16.to_be_bytes());
        body.extend_from_slice(&[self.pup_net, host, 0, 0, 0, 0]);
        let mut hdr = vec![0u8; 30];
        hdr[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
        hdr[5] = idp[5];
        hdr[6..18].copy_from_slice(&idp[18..30]);
        hdr[22..28].copy_from_slice(&SERVER_MAC);
        hdr[28..30].copy_from_slice(&9u16.to_be_bytes());
        let mut pkt = hdr;
        pkt.extend(body);
        let cs = xns_checksum(&pkt[2..]);
        pkt[0..2].copy_from_slice(&cs.to_be_bytes());
        self.frame(f[6..12].try_into().unwrap(), ET_XNS, &pkt);
        true
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Where a boot file comes from: a file of a shared folder
/// (`[Cyan]<Cedar6.1>Top>DLion.germ`, highest version unless one is given)
/// or a host path.
#[derive(Clone, Debug, PartialEq)]
pub struct BootFile {
    /// XNS (48-bit boot file number) or Pup (16-bit, EFTP).
    pub xns: bool,
    pub number: u64,
    pub file: String,
}

impl BootFile {
    /// Resolve both direct host paths and versioned IFS names, even when
    /// the volume is available only to the boot server.
    pub fn path(&self, store: &store::FileStore) -> Option<PathBuf> {
        Self::resolve(&self.file, store)
    }

    pub fn resolve(file: &str, store: &store::FileStore) -> Option<PathBuf> {
        if !file.starts_with(['[', '<']) {
            return Some(PathBuf::from(file));
        }
        let server = file.strip_prefix('[').and_then(|r| r.split_once(']')).map(|x| x.0);
        let req = store::Request::parse(None, file, None, None)?;
        Some(store.lookup(server, &req).pop()?.path)
    }

    /// `xns AA000001 FILE` (hexadecimal number) or `pup 5060 FILE` (octal).
    pub fn parse(s: &str) -> Option<BootFile> {
        let mut it = s.split_whitespace();
        let kind = it.next()?.to_ascii_lowercase();
        let num = it.next()?;
        let file = it.collect::<Vec<_>>().join(" ");
        if file.is_empty() {
            return None;
        }
        match kind.as_str() {
            "xns" => Some(BootFile { xns: true, number: u64::from_str_radix(num.trim_end_matches(['h', 'H']), 16).ok()?, file }),
            "pup" => Some(BootFile { xns: false, number: u64::from_str_radix(num.trim_end_matches(['b', 'B']), 8).ok()?, file }),
            _ => None,
        }
    }

    pub fn spec(&self) -> String {
        if self.xns {
            format!("xns {:X} {}", self.number, self.file)
        } else {
            format!("pup {:o} {}", self.number, self.file)
        }
    }
}

pub const PREFIX: &str = "localnet";

/// The emulated network with the local services on it.
pub struct LocalLink {
    net: Arc<PupNet>,
    tx: Sender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
    local: [u8; 6],
}

impl Drop for LocalLink {
    fn drop(&mut self) {
        self.net.hang_up();
    }
}

/// The machine's end of the network: one Ethernet frame each way
/// (destination address first, no preamble or FCS).
impl LocalLink {
    pub fn send(&mut self, frame: &[u8]) {
        self.net.clock.tick();
        let _ = self.tx.send(frame.to_vec());
    }

    pub fn poll(&mut self) -> Option<Vec<u8>> {
        self.net.clock.tick();
        while let Ok(f) = self.rx.try_recv() {
            let dst = &f[0..6];
            if dst == self.local || dst[0] & 1 != 0 {
                return Some(f);
            }
        }
        None
    }
}

/// Seconds since 1901 (the Alto and Pup time base).
const SECONDS_1901_TO_1970: i64 = 2_177_452_800;

/// The Time server's clock as a fixed offset from Unix time: host local
/// time moved by its own configured offset.  This is independent
/// of the emulated machine's time-of-day clock.
pub fn server_clock_offset(offset: ClockOffset) -> i64 {
    offset.apply(DateTime::now().unix_seconds()) - store::now_unix()
}

fn start_pup_services(
    out: Output,
    pup_net: u8,
    s: services::Services,
    clock_offset: i64,
    time_clock_offset: i64,
    handle_boot: bool,
) -> (Arc<PupNet>, Arc<Boot>) {
    let logging = std::env::var_os("DUNNOCK_NETLOG").is_some();
    let files: Vec<_> = if handle_boot {
        s.boot_files.into_iter().filter(|b| if b.xns { s.xns_boot } else { s.pup_boot }).collect()
    } else {
        Vec::new()
    };
    let named_dunnock = s.shares.iter().any(|sh| sh.server.eq_ignore_ascii_case("Dunnock"));
    let store = Arc::new(store::FileStore::new(if s.file_server || !files.is_empty() { s.shares } else { Vec::new() }));
    if logging {
        for l in &store.log {
            eprintln!("localnet: {l}");
        }
    }
    // One Pup host per server name; host 1 is the first (or "Dunnock").
    // Also expose "Dunnock" when file_server is on so callers addressing
    // {DUNNOCK} continue to work alongside named servers (eris, phylum, ...).
    let mut servers = if s.file_server { store.servers() } else { Vec::new() };
    if s.file_server && !servers.iter().any(|x| x.eq_ignore_ascii_case("Dunnock")) {
        servers.push("Dunnock".into());
    }
    if servers.is_empty() {
        servers.push("Dunnock".into());
    }
    let ours: Vec<u8> = (1..=servers.len() as u8).collect();
    let net = Arc::new(PupNet {
        clock: RunClock::default(),
        gone: AtomicBool::new(false),
        out,
        pup_net,
        ours: ours.clone(),
        st: Mutex::new(NetState::default()),
        logging,
        trace: std::env::var("DUNNOCK_NETLOG").is_ok_and(|v| v.trim() == "2"),
    });
    let primary = ours[0];
    let mut names: Vec<(String, u8, u32)> = servers.iter().zip(&ours).map(|(n, &h)| (n.clone(), h, 0)).collect();
    if s.grapevine {
        names.push(("GrapevineRServer".into(), primary, 0o50));
    }
    let client_name = s.client_name.clone();

    // FTP, Leaf and LookupFile on every server host.  FTP and Leaf are
    // alternative clients of the same volumes: FTP transfers whole files
    // sequentially, while Leaf gives Interlisp-D random access to them.
    if s.file_server {
        for (name, &h) in servers.iter().zip(&ours) {
            let server = if name == "Dunnock" && !named_dunnock {
                None
            } else {
                Some(name.clone())
            };
            let ftp = Arc::new(ftp::Ftp {
                store: store.clone(),
                server: server.clone(),
                herald: format!("{name} Pup FTP Server (Dunnock)"),
                clock_offset,
            });
            let net2 = net.clone();
            bsp::listen(&net, h, 3, Arc::new(move |c| ftp.serve(c, &|l| net2.log(l))));
            leaf::listen(&net, h, Arc::new(leaf::Leaf::new(store.clone(), server.clone())));
            ftp::lookup_file(&net, h, store.clone(), server);
        }
    }

    // Grapevine.
    if s.grapevine {
        gv::listen(&net, &s.accounts, servers.iter().zip(&ours).map(|(name, &host)| (name.as_str(), host)));
    }

    // Boot files.
    let boot = Arc::new(Boot { files, store, busy: Mutex::new(Vec::new()), spp: Mutex::new(HashMap::new()) });

    // Gateway information and misc services on every host.
    let time_clock = time_clock_offset;
    let pup_time = s.pup_time;
    for &h in &ours {
        let net2 = net.clone();
        net.listen(h, 2, Arc::new(move |p: &Pup| {
            if p.ptype == 0o200 {
                // Fill in dst.net when the requester doesn't know its net yet:
                // Alto BCPL Pup learns its local network from dPort.net, while
                // Cedar reads sPort.net.
                let mut dst = p.src;
                if dst.net == 0 {
                    dst.net = net2.pup_net;
                }
                net2.send(0o201, p.id, dst, h, 2, &[net2.pup_net, net2.pup_net, h, 0]);
            }
        }));
        let (net2, names, boot, client_name) = (net.clone(), names.clone(), boot.clone(), client_name.clone());
        net.listen(h, 4, Arc::new(move |p: &Pup| misc(&net2, h, p, &names, &client_name, time_clock, pup_time, &boot)));
    }

    (net, boot)
}

const IDP_RIP: u8 = 1;
const IDP_PEX: u8 = 4;
const IDP_OLD_PEX: u8 = 0o173;
const XNS_RIP_SOCKET: u16 = 1;
const XNS_TIME_SOCKET: u16 = 8;
const RIP_REQUEST: u16 = 1;
const RIP_RESPONSE: u16 = 2;
const PEX_CLIENT_TIME: u16 = 1;
const XNS_NET: [u8; 4] = [0, 0, 0, 1];

/// Answer an XNS Routing Information Protocol (socket 1) or XNS Time Protocol
/// v1/v2 (socket 8, PEX client type 1) IDP packet, shared by 10 Mb/s and 3 Mb/s
/// local networks.
pub(crate) fn xns_rip_or_time(idp: &[u8], xns_time: bool, clock_offset: i64, log: &dyn Fn(String)) -> Option<Vec<u8>> {
    if idp.len() < 32 {
        return None;
    }
    let ln = (u16::from_be_bytes([idp[2], idp[3]]) as usize).min(idp.len());
    if ln < 32 {
        return None;
    }
    let ptype = idp[5];
    let dst_socket = u16::from_be_bytes([idp[16], idp[17]]);
    let payload = &idp[30..ln];

    if ptype == IDP_RIP && dst_socket == XNS_RIP_SOCKET && payload.len() >= 2 && u16::from_be_bytes([payload[0], payload[1]]) == RIP_REQUEST {
        let mut body = Vec::with_capacity(8);
        body.extend_from_slice(&RIP_RESPONSE.to_be_bytes());
        body.extend_from_slice(&XNS_NET);
        body.extend_from_slice(&1u16.to_be_bytes());
        let mut pkt = vec![0u8; 30];
        pkt[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
        pkt[5] = IDP_RIP;
        pkt[6..10].copy_from_slice(&XNS_NET);
        pkt[10..18].copy_from_slice(&idp[22..30]);
        pkt[18..22].copy_from_slice(&XNS_NET);
        pkt[22..28].copy_from_slice(&SERVER_MAC);
        pkt[28..30].copy_from_slice(&XNS_RIP_SOCKET.to_be_bytes());
        pkt.extend_from_slice(&body);
        let cs = xns_checksum(&pkt[2..]);
        pkt[0..2].copy_from_slice(&cs.to_be_bytes());
        log("xns: routing response".into());
        return Some(pkt);
    }

    if !xns_time || !matches!(ptype, IDP_PEX | IDP_OLD_PEX) || dst_socket != XNS_TIME_SOCKET || payload.len() < 6 {
        return None;
    }
    let client_type = u16::from_be_bytes([payload[4], payload[5]]);
    let old = ptype == IDP_OLD_PEX && client_type == PEX_CLIENT_TIME;
    if !old
        && (payload.len() < 10
            || client_type != PEX_CLIENT_TIME
            || u16::from_be_bytes([payload[6], payload[7]]) != 2
            || u16::from_be_bytes([payload[8], payload[9]]) != 1)
    {
        return None;
    }

    let t = (store::now_unix() + clock_offset + SECONDS_1901_TO_1970) as u32;
    let mut body = Vec::with_capacity(30);
    body.extend_from_slice(&payload[0..4]); // PEX ID
    body.extend_from_slice(&(if old { 2u16 } else { PEX_CLIENT_TIME }).to_be_bytes());
    if old {
        // TimeServerFormatOld (PupGateway, 1982): time, zone (west 0:00),
        // DST start/end (none), three spare words.
        body.extend_from_slice(&t.to_be_bytes());
        body.extend_from_slice(&[0u8; 12]);
    } else {
        // Time Protocol v2 response: version 2, type 2 (response), time,
        // zone west 0:00, DST none (0, 0), accuracy known (1), tolerance 10 ms.
        for w in [2u16, 2, (t >> 16) as u16, t as u16, 0, 0, 0, 0, 0, 1, 0, 10] {
            body.extend_from_slice(&w.to_be_bytes());
        }
    }
    let mut pkt = vec![0u8; 30];
    pkt[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
    pkt[5] = ptype;
    pkt[6..18].copy_from_slice(&idp[18..30]); // requester net, host, socket
    let src_net = if idp[6..10] == [0, 0, 0, 0] { &XNS_NET } else { &idp[6..10] };
    pkt[18..22].copy_from_slice(src_net);
    pkt[22..28].copy_from_slice(&SERVER_MAC);
    pkt[28..30].copy_from_slice(&XNS_TIME_SOCKET.to_be_bytes());
    pkt.extend_from_slice(&body);
    let cs = xns_checksum(&pkt[2..]);
    pkt[0..2].copy_from_slice(&cs.to_be_bytes());
    log("xns: time response".into());
    Some(pkt)
}

/// Local Pup and XNS Time/RIP services (multi-host FTP, LookupFile, Grapevine,
/// name/time/gateway) bridged onto the 3 Mb/s Ethernet used by Alto, Dolphin
/// and Dorado.
pub struct Pup3 {
    net: Arc<PupNet>,
    pub(crate) replies: Receiver<Vec<u16>>,
    next_poll: u64,
    xns_time: bool,
    time_clock_offset: i64,
}

impl Pup3 {
    pub fn new(pup_net: u8, s: services::Services, clock_offset: i64) -> Self {
        Self::with_time_clock(pup_net, s, clock_offset, clock_offset)
    }

    pub fn with_time_clock(pup_net: u8, s: services::Services, clock_offset: i64, time_clock_offset: i64) -> Self {
        let xns_time = s.xns_time;
        let (tx, replies) = channel();
        let (net, _) = start_pup_services(Output::Ethernet3(tx), pup_net, s, clock_offset, time_clock_offset, false);
        Self { net, replies, next_poll: 0, xns_time, time_clock_offset }
    }

    pub fn has_host(&self, host: u8) -> bool {
        self.net.ours.contains(&host)
    }

    pub fn receive_ns(&mut self, frame: &[u16], now: u64) -> bool {
        self.net.clock.tick();
        let dst = (frame[0] >> 8) as u8;
        if dst != 0 && !self.has_host(dst) {
            return false;
        }
        let idp: Vec<u8> = frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
        let Some(reply) = xns_rip_or_time(&idp, self.xns_time, self.time_clock_offset, &|l| self.net.log(l)) else {
            return false;
        };
        let from = frame[0] as u8;
        let mut out = vec![u16::from_be_bytes([from, self.net.ours[0]]), u16::from_be_bytes(ET_XNS)];
        out.extend(words(&reply));
        self.next_poll = self.next_poll.max(now + 2_000_000);
        if let Output::Ethernet3(tx) = &self.net.out {
            let _ = tx.send(out);
        }
        true
    }

    pub fn receive(&mut self, frame: &[u16], now: u64) -> bool {
        self.net.clock.tick();
        let bytes: Vec<u8> = frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
        let Some(p) = parse_pup(&bytes) else {
            self.net.log("pup: bad checksum".into());
            return false;
        };
        let host = if p.dst.host == 0 { self.net.ours[0] } else { p.dst.host };
        if !self.net.ours.contains(&host) {
            return false;
        }
        let handler = self.net.st.lock().unwrap().handlers.get(&(host, p.dst.socket)).cloned();
        if let Some(h) = handler {
            // Leave a 2 ms turnaround before delivering any reply so the
            // 3 Mb/s Ethernet receiver has re-armed after finishing TX.
            self.next_poll = self.next_poll.max(now + 2_000_000);
            h(&p);
            true
        } else {
            false
        }
    }

    pub fn poll(&mut self, now: u64) -> Option<Vec<u16>> {
        self.net.clock.tick();
        if now < self.next_poll {
            return None;
        }
        let frame = self.replies.try_recv().ok();
        self.next_poll = now + if frame.is_some() { 2_000_000 } else { 1_000_000 };
        frame
    }

    pub fn next_event(&self) -> u64 {
        self.next_poll
    }
}

impl Drop for Pup3 {
    fn drop(&mut self) {
        self.net.hang_up();
    }
}

impl LocalLink {
    pub fn start(s: services::Services, clock_offset: i64, local: [u8; 6]) -> LocalLink {
        Self::start_with_time_clock(s, clock_offset, clock_offset, local)
    }

    pub fn start_with_time_clock(s: services::Services, clock_offset: i64, time_clock_offset: i64, local: [u8; 6]) -> LocalLink {
        let xns_time = s.xns_time;
        let (tx_in, rx_in) = channel::<Vec<u8>>();
        let (tx_out, rx_out) = channel::<Vec<u8>>();
        let (net, boot) = start_pup_services(Output::Ethernet10(tx_out), PUP_NET, s, clock_offset, time_clock_offset, true);
        let link = LocalLink { net: net.clone(), tx: tx_in, rx: rx_out, local };

        std::thread::spawn(move || {
            while let Ok(f) = rx_in.recv() {
                net.receive(&f, &|f| {
                    if let Some(reply) = xns_rip_or_time(&f[14..], xns_time, time_clock_offset, &|l| net.log(l)) {
                        net.frame(f[6..12].try_into().unwrap(), ET_XNS, &reply);
                    } else {
                        boot.xns(&net, f);
                    }
                });
            }
        });
        link
    }
}

fn misc(net: &Arc<PupNet>, h: u8, p: &Pup, names: &[(String, u8, u32)], client_name: &str, clock: i64, pup_time: bool, boot: &Arc<Boot>) {
    match p.ptype {
        0o206 if pup_time => {
            // Time: seconds since 1901 GMT, then the zone (west, 8 hours:
            // Pacific) and the daylight-time days (121-305), as an IFS.
            let t = (store::now_unix() + clock + SECONDS_1901_TO_1970) as u32;
            let mut d = t.to_be_bytes().to_vec();
            d.extend_from_slice(&[8, 0, 0, 121, 1, 49]);
            net.send(0o207, p.id, p.src, h, 4, &d);
            net.log(format!("time to {:o}#{:o}#", p.src.net, p.src.host));
        }
        0o220 => {
            let name = String::from_utf8_lossy(&p.data).into_owned();
            let (base, sock) = match name.split_once('+') {
                Some((b, s)) => (b.to_string(), u32::from_str_radix(s, 8).ok()),
                None => (name.clone(), None),
            };
            let hit = names.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(&base)).map(|&(_, hh, s)| (hh, s));
            let hit = hit.or_else(|| {
                let st = net.st.lock().unwrap();
                client_name.eq_ignore_ascii_case(&base).then(|| st.macs.keys().copied().find(|&k| k >= CLIENT_BASE)).flatten().map(|hh| (hh, 0))
            });
            match hit {
                Some((hh, s)) => {
                    let s = sock.unwrap_or(s);
                    let mut d = vec![net.pup_net, hh];
                    d.extend_from_slice(&s.to_be_bytes());
                    net.send(0o221, p.id, p.src, h, 4, &d);
                    net.log(format!("name lookup {name} -> {:o}#{hh:o}#{s:o}", net.pup_net));
                }
                None => {
                    net.send(0o222, p.id, p.src, h, 4, b"Name not found");
                    net.log(format!("name lookup {name}: not found"));
                }
            }
        }
        0o223 if p.data.len() >= 2 => {
            let host = p.data[1];
            let name = if host >= CLIENT_BASE {
                Some(client_name.to_string())
            } else {
                names.iter().find(|(_, hh, s)| *hh == host && *s == 0).map(|(n, _, _)| n.clone())
            };
            match name {
                Some(n) => net.send(0o224, p.id, p.src, h, 4, n.as_bytes()),
                None => net.send(0o222, p.id, p.src, h, 4, b"Address not found"),
            }
        }
        0o244 => boot.eftp(net, h, p),
        t => net.log(format!("misc: type {t:o} not answered")),
    }
}

#[cfg(test)]
mod tests;
