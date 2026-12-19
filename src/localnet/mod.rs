//! Local network services: the servers a 10 Mb Xerox workstation found on
//! its Ethernet at PARC, built into the emulator.  Chosen as the Ethernet
//! attachment ("Local network services"), they take the place of a network
//! and answer the emulated machine directly:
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

pub mod bsp;
pub mod ftp;
pub mod gv;
pub mod leaf;
pub mod services;
pub mod store;
pub mod presets;

use crate::config::{ClockOffset, Config, DateTime};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

fn make_pup(p: &Pup) -> Vec<u8> {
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

fn parse_pup(b: &[u8]) -> Option<Pup> {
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

/// The time the servers' timers run on: wall-clock time that passes only
/// while the machine is using its network.  The servers run on threads of
/// their own while the guest runs in emulated time, which stops when the
/// machine is paused; on the host's clock a pause would time connections
/// out and fill the wire with retransmissions nobody is there to hear.
pub struct Clock(Mutex<(Instant, Duration)>);

impl Clock {
    /// The longest one visit from the machine counts for: a pause shows as
    /// a gap between visits.
    const MAX_STEP: Duration = Duration::from_millis(100);

    fn new() -> Clock {
        Clock(Mutex::new((Instant::now(), Duration::ZERO)))
    }

    /// The machine sent a frame or looked for one.
    fn tick(&self) {
        let (last, time) = &mut *self.0.lock().unwrap();
        let now = Instant::now();
        *time += now.duration_since(*last).min(Self::MAX_STEP);
        *last = now;
    }

    pub fn now(&self) -> Duration {
        self.0.lock().unwrap().1
    }
}

/// Local Pup sockets shared by both Ethernet transports.
pub struct PupNet {
    pub clock: Clock,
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
    pub(crate) fn path(&self, store: &store::FileStore) -> Option<PathBuf> {
        Self::resolve(&self.file, store)
    }

    pub(crate) fn resolve(file: &str, store: &store::FileStore) -> Option<PathBuf> {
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

impl crate::net::PacketLink for LocalLink {
    fn send(&mut self, frame: &[u8]) {
        self.net.clock.tick();
        let _ = self.tx.send(frame.to_vec());
    }

    fn poll(&mut self) -> Option<Vec<u8>> {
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
pub(crate) fn server_clock_offset(offset: ClockOffset) -> i64 {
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
        clock: Clock::new(),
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
    /// The services `cfg`'s machine sees, on its Ethernet address.
    pub fn for_machine(cfg: &Config, local: [u8; 6]) -> LocalLink {
        let services = services::Services::for_machine(cfg);
        let clock_offset = cfg.tod_start_unix() - store::now_unix();
        let time_clock_offset = server_clock_offset(services.time_offset);
        LocalLink::start_with_time_clock(services, clock_offset, time_clock_offset, local)
    }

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

struct Boot {
    files: Vec<BootFile>,
    store: Arc<store::FileStore>,
    busy: Mutex<Vec<([u8; 6], u64)>>,
    /// SPP boot transfers in progress, by requester and its connection ID.
    spp: Mutex<HashMap<([u8; 6], u16), SppBoot>>,
}

/// An SPP-variant boot transfer (BootServerPacket sppRequest, type 3): the
/// file in 512-byte data packets numbered from 0, each sent when the
/// requester's acknowledgement asks for it, then a close request.
struct SppBoot {
    name: String,
    data: Vec<u8>,
    /// Our connection ID.
    mine: u16,
    /// Pages sent so far: the next one to send.
    sent: usize,
}

const SPP_SYSTEM: u8 = 0x80;
const SPP_SEND_ACK: u8 = 0x40;
const SST_CLOSE_REQUEST: u8 = 254;
const SST_CLOSE_CONFIRM: u8 = 255;

/// An SPP packet in reply to `req` (an IDP packet): to its source, from
/// this server on the network and socket it was sent to.
fn spp_reply(req: &[u8], cc: u8, sst: u8, ids: (u16, u16), seq: u16, ack: u16, data: &[u8]) -> Vec<u8> {
    let mut pkt = vec![0u8; 42];
    pkt[2..4].copy_from_slice(&((42 + data.len()) as u16).to_be_bytes());
    pkt[5] = 5;
    pkt[6..18].copy_from_slice(&req[18..30]);
    pkt[18..22].copy_from_slice(&req[6..10]);
    pkt[22..28].copy_from_slice(&SERVER_MAC);
    pkt[28..30].copy_from_slice(&req[16..18]);
    pkt[30] = cc;
    pkt[31] = sst;
    pkt[32..34].copy_from_slice(&ids.0.to_be_bytes());
    pkt[34..36].copy_from_slice(&ids.1.to_be_bytes());
    pkt[36..38].copy_from_slice(&seq.to_be_bytes());
    pkt[38..40].copy_from_slice(&ack.to_be_bytes());
    pkt.extend_from_slice(data);
    let cs = xns_checksum(&pkt[2..]);
    pkt[0..2].copy_from_slice(&cs.to_be_bytes());
    pkt
}

impl Boot {
    /// A boot file's bytes: a shared folder's file by its server name, or a
    /// host file.  Archive folders serve here whether or not the file
    /// server is on.
    fn read(&self, xns: bool, number: u64) -> Option<(String, Vec<u8>)> {
        let bf = self.files.iter().find(|b| b.xns == xns && b.number == number)?;
        let path = bf.path(&self.store)?;
        let data = std::fs::read(&path).ok()?;
        let germ = bf.file.to_ascii_lowercase().split('!').next().is_some_and(|n| n.ends_with(".germ"));
        Some((bf.file.clone(), if germ && xns { smash_checksum(&data) } else { data }))
    }

    /// XNS Boot SimpleRequest (packet type 9): send the file in SimpleData
    /// packets of 512 bytes, numbered from 1, the last one short (possibly
    /// empty), from the socket the request went to.
    fn xns(self: &Arc<Self>, net: &Arc<PupNet>, f: &[u8]) {
        let idp = &f[14..];
        if idp.len() >= 42 && idp[5] == 5 {
            self.spp_packet(net, f);
            return;
        }
        if idp.len() < 38 || idp[5] != 9 {
            return;
        }
        let ln = (u16::from_be_bytes([idp[2], idp[3]]) as usize).min(idp.len());
        let payload = &idp[30..ln];
        if payload.len() < 8 {
            return;
        }
        let bfn = payload[2..8].iter().fold(0u64, |a, &b| a << 8 | b as u64);
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        match u16::from_be_bytes([payload[0], payload[1]]) {
            1 => {}
            3 if payload.len() >= 10 => {
                let theirs = u16::from_be_bytes([payload[8], payload[9]]);
                self.spp_request(net, f, bfn, theirs);
                return;
            }
            t => {
                net.log(format!("xns boot: request type {t} from {} not answered", hex(&src_mac)));
                return;
            }
        }
        net.log(format!("xns boot: request for {bfn:012X} from {}", hex(&src_mac)));
        let Some((name, data)) = self.read(true, bfn) else {
            net.log("xns boot: no such boot file".into());
            return;
        };
        {
            let mut busy = self.busy.lock().unwrap();
            if busy.contains(&(src_mac, bfn)) {
                return;
            }
            busy.push((src_mac, bfn));
        }
        let (me, net, idp) = (self.clone(), net.clone(), idp.to_vec());
        std::thread::spawn(move || {
            net.log(format!("xns boot: sending {name} ({} bytes)", data.len()));
            let mut offs: Vec<usize> = (0..data.len()).step_by(512).collect();
            offs.push(data.len());
            for (k, off) in offs.into_iter().enumerate() {
                let chunk = &data[off..(off + 512).min(data.len())];
                let mut body = 2u16.to_be_bytes().to_vec();
                body.extend_from_slice(&((bfn >> 32) as u16).to_be_bytes());
                body.extend_from_slice(&((bfn >> 16) as u16).to_be_bytes());
                body.extend_from_slice(&(bfn as u16).to_be_bytes());
                body.extend_from_slice(&((k + 1) as u16).to_be_bytes());
                body.extend_from_slice(chunk);
                let mut pkt = vec![0u8; 30];
                pkt[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
                pkt[5] = 9;
                pkt[6..18].copy_from_slice(&idp[18..30]);
                pkt[18..22].copy_from_slice(&idp[6..10]);
                pkt[22..28].copy_from_slice(&SERVER_MAC);
                pkt[28..30].copy_from_slice(&idp[16..18]);
                pkt.extend(body);
                let cs = xns_checksum(&pkt[2..]);
                pkt[0..2].copy_from_slice(&cs.to_be_bytes());
                net.frame(src_mac, ET_XNS, &pkt);
                std::thread::sleep(Duration::from_millis(40));
            }
            net.log(format!("xns boot: sent {name}"));
            std::thread::sleep(Duration::from_secs(2));
            me.busy.lock().unwrap().retain(|x| *x != (src_mac, bfn));
        });
    }

    /// XNS Boot sppRequest (BootServerPacket type 3: file number, the
    /// requester's connection ID): open the connection with a system
    /// packet and send page 0 at once, as Dodo's BootResponder does; the
    /// requester's acknowledgements then pull the following pages.
    fn spp_request(self: &Arc<Self>, net: &Arc<PupNet>, f: &[u8], bfn: u64, theirs: u16) {
        let idp = &f[14..];
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        net.log(format!("xns boot: SPP request for {bfn:012X} from {} connection {theirs:04X}", hex(&src_mac)));
        let mut spp = self.spp.lock().unwrap();
        // A repeated request (its first reply lost) starts over.
        if !spp.contains_key(&(src_mac, theirs)) {
            // A requester boots one file at a time: a transfer it began on
            // another connection was abandoned (a reset part-way).
            spp.retain(|(mac, _), _| *mac != src_mac);
            let Some((name, data)) = self.read(true, bfn) else {
                net.log("xns boot: no such boot file".into());
                return;
            };
            net.log(format!("xns boot: sending {name} ({} bytes) over SPP", data.len()));
            let mine = (store::now_unix() as u16 ^ theirs).wrapping_mul(0x9e37) | 1;
            spp.insert((src_mac, theirs), SppBoot { name, data, mine, sent: 0 });
        }
        let s = spp.get_mut(&(src_mac, theirs)).unwrap();
        s.sent = 0;
        let ids = (s.mine, theirs);
        net.frame(src_mac, ET_XNS, &spp_reply(idp, SPP_SYSTEM, 0, ids, 0, 0, &[]));
        let page = &s.data[..s.data.len().min(512)];
        net.frame(src_mac, ET_XNS, &spp_reply(idp, SPP_SEND_ACK, 0, ids, 0, 0, page));
        s.sent = 1;
    }

    /// An SPP packet of a boot transfer: an acknowledgement asks for the
    /// page it names (the next one, or the last one again); past the end
    /// of the file a close request follows, and a close request or
    /// confirmation from the requester is confirmed and ends the transfer.
    fn spp_packet(self: &Arc<Self>, net: &Arc<PupNet>, f: &[u8]) {
        let idp = &f[14..];
        let src_mac: [u8; 6] = f[6..12].try_into().unwrap();
        let rd = |i: usize| u16::from_be_bytes([idp[i], idp[i + 1]]);
        let (sst, theirs, mine, ack) = (idp[31], rd(32), rd(34), rd(38));
        let mut spp = self.spp.lock().unwrap();
        let Some(s) = spp.get_mut(&(src_mac, theirs)).filter(|s| s.mine == mine) else {
            return;
        };
        let ids = (mine, theirs);
        let pages = s.data.len().div_ceil(512);
        match sst {
            0 => {
                // The page asked for: the next one, or the last one again.
                let want = (ack as usize).min(s.sent);
                let want = if want + 1 < s.sent { s.sent - 1 } else { want };
                std::thread::sleep(Duration::from_millis(2));
                let reply = if want < pages {
                    let page = &s.data[want * 512..((want + 1) * 512).min(s.data.len())];
                    s.sent = want + 1;
                    spp_reply(idp, SPP_SEND_ACK, 0, ids, want as u16, 0, page)
                } else {
                    spp_reply(idp, 0, SST_CLOSE_REQUEST, ids, want as u16, 0, &[])
                };
                net.frame(src_mac, ET_XNS, &reply);
            }
            SST_CLOSE_REQUEST | SST_CLOSE_CONFIRM => {
                net.frame(src_mac, ET_XNS, &spp_reply(idp, 0, SST_CLOSE_CONFIRM, ids, ack, 0, &[]));
                net.log(format!("xns boot: sent {} over SPP", s.name));
                spp.remove(&(src_mac, theirs));
            }
            _ => {}
        }
    }

    /// Pup bootFileSend (244b, boot file number in the low half of the
    /// ID): EFTP the file to the requester in 512-byte EFTPData packets
    /// (30b), each acknowledged (31b), then EFTPEnd (32b).
    fn eftp(self: &Arc<Self>, net: &Arc<PupNet>, h: u8, p: &Pup) {
        let bfn = (p.id & 0xffff) as u64;
        net.log(format!("eftp boot: bootFileSend {bfn:o} from {:o}#{:o}#", p.src.net, p.src.host));
        let Some((name, data)) = self.read(false, bfn) else {
            net.log("eftp boot: no such boot file".into());
            return;
        };
        let key = ([0, 0, 0, 0, p.src.host, 0], bfn | (p.src.socket as u64) << 16);
        {
            let mut busy = self.busy.lock().unwrap();
            if busy.contains(&key) {
                return;
            }
            busy.push(key);
        }
        let (me, net, him) = (self.clone(), net.clone(), p.src);
        std::thread::spawn(move || {
            let mysock = 0o40000 + (him.socket & 0o7777);
            let (tx, rx) = channel::<(u8, u32)>();
            let tx = Mutex::new(tx);
            let net3 = net.clone();
            net.listen(h, mysock, Arc::new(move |p: &Pup| {
                if net3.logging && p.ptype != 0o31 {
                    net3.log(format!("eftp boot: type {:o} id {} from {:o}#{:o}#{:o}", p.ptype, p.id, p.src.net, p.src.host, p.src.socket));
                }
                if p.src.host == him.host && p.src.socket == him.socket {
                    let _ = tx.lock().unwrap().send((p.ptype, p.id));
                }
            }));
            // The next page goes a few milliseconds after the last one's
            // acknowledgement, as across a real wire and gateway: the
            // requester's Ethernet takes that long to be listening again,
            // and a page sent sooner is lost and waits for its retry.
            let xfer = |ptype: u8, seq: u32, chunk: &[u8]| -> bool {
                std::thread::sleep(Duration::from_millis(3));
                for _ in 0..80 {
                    net.send(ptype, seq, him, h, mysock, chunk);
                    // A quarter second of the network's time, which stands
                    // still while the machine is paused.
                    let deadline = net.clock.now() + Duration::from_millis(250);
                    while net.clock.now() < deadline {
                        match rx.recv_timeout(Duration::from_millis(10)) {
                            Ok((0o31, id)) if id == seq => return true,
                            Ok((0o33, _)) | Err(RecvTimeoutError::Disconnected) => return false,
                            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                        }
                        if net.gone() {
                            return false;
                        }
                    }
                }
                net.log(format!("eftp boot: no acknowledgement for {seq}"));
                false
            };
            net.log(format!("eftp boot: sending {name} ({} bytes)", data.len()));
            let pages: Vec<&[u8]> = data.chunks(512).collect();
            let mut ok = true;
            for (seq, chunk) in pages.iter().enumerate() {
                if !xfer(0o30, seq as u32, chunk) {
                    ok = false;
                    break;
                }
            }
            if ok {
                xfer(0o32, pages.len() as u32, &[]);
                net.send(0o32, pages.len() as u32, him, h, mysock, &[]);
                net.log(format!("eftp boot: sent {name}"));
            }
            net.unlisten(h, mysock);
            std::thread::sleep(Duration::from_secs(2));
            me.busy.lock().unwrap().retain(|x| *x != key);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn germ_smash_zeroes_checksum() {
        let data: Vec<u8> = (0..2048u32).map(|k| (k * 31 + 7) as u8).collect();
        let s = smash_checksum(&data);
        assert_eq!(pup_checksum(words(&s), 0), 0);
        assert_eq!(&s[..2046], &data[..2046]);
    }

    #[test]
    fn pup_round_trip() {
        let p = Pup { ptype: 0o220, id: 7, dst: PupAddr { net: 5, host: 1, socket: 4 }, src: PupAddr { net: 5, host: 0o100, socket: 0o1234 }, data: b"Cyan".to_vec() };
        let q = parse_pup(&make_pup(&p)).unwrap();
        assert_eq!((q.ptype, q.id, q.dst, q.src, q.data), (p.ptype, p.id, p.dst, p.src, p.data));
    }

    #[test]
    fn boot_specs() {
        let b = BootFile::parse("xns AA000010 [Cyan]<Cedar6.1>Top>DLion.germ").unwrap();
        assert_eq!((b.xns, b.number), (true, 0xAA00_0010));
        assert_eq!(BootFile::parse(&b.spec()), Some(b));
        let b = BootFile::parse("pup 5060 /tmp/x.pb").unwrap();
        assert_eq!((b.xns, b.number, b.spec().as_str()), (false, 0o5060, "pup 5060 /tmp/x.pb"));
    }

    /// Name lookup and the time over the 10 Mb Ethernet, as Cedar asks.
    /// The SPP variant of the XNS boot protocol, as the XGV-PC germ asks
    /// for a boot file: a broadcast sppRequest opens the connection, each
    /// acknowledgement pulls the next page (or the last one again), and a
    /// close request ends the file.
    #[test]
    fn xns_boot_over_spp() {
        use crate::net::PacketLink;
        let dir = std::env::temp_dir().join(format!("dunnock-sppboot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Test.boot");
        let data: Vec<u8> = (0..1300u32).map(|i| (i * 7) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let bf = BootFile::parse(&format!("xns AA000E20 {}", path.display())).unwrap();
        let s = services::Services { xns_boot: true, boot_files: vec![bf], ..Default::default() };
        let me = [0, 0, 0xaa, 1, 2, 3];
        let mut l = LocalLink::start(s, 0, me);
        let idp = |dst: [u8; 6], ptype: u8, body: &[u8]| -> Vec<u8> {
            let mut f = dst.to_vec();
            f.extend_from_slice(&me);
            f.extend_from_slice(&ET_XNS);
            let mut p = vec![0u8; 30];
            p[0..2].copy_from_slice(&[0xff, 0xff]);
            p[2..4].copy_from_slice(&((30 + body.len()) as u16).to_be_bytes());
            p[5] = ptype;
            p[10..16].copy_from_slice(&dst);
            p[16..18].copy_from_slice(&10u16.to_be_bytes());
            p[22..28].copy_from_slice(&me);
            p[28..30].copy_from_slice(&0x1234u16.to_be_bytes());
            p.extend_from_slice(body);
            f.extend(p);
            f
        };
        let recv = |l: &mut LocalLink| -> Vec<u8> {
            for _ in 0..200 {
                if let Some(r) = l.poll() {
                    return r[14..].to_vec();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no answer");
        };
        let rd = |p: &[u8], i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
        let check = |p: &[u8]| {
            assert_eq!(xns_checksum(&p[2..rd(p, 2) as usize]), rd(p, 0));
            assert_eq!(p[5], 5);
            assert_eq!(&p[10..18], &[0, 0, 0xaa, 1, 2, 3, 0x12, 0x34]);
            assert_eq!(&p[22..30], &[0, 0, 0xaa, 0, 0, 0x86, 0, 10]);
        };
        let req = [0u16, 3, 0, 0xAA00, 0x0E20, 0x4321, 0];
        let req: Vec<u8> = req[1..].iter().flat_map(|w| w.to_be_bytes()).collect();
        l.send(&idp([0xff; 6], 9, &req));
        let open = recv(&mut l);
        check(&open);
        assert_eq!((open[30], open[31], rd(&open, 34), rd(&open, 36)), (SPP_SYSTEM, 0, 0x4321, 0));
        let mine = rd(&open, 32);
        let mut got = Vec::new();
        let mut page = recv(&mut l);
        let ack = |seq: u16| -> Vec<u8> {
            let body: Vec<u8> = [0x8000u16, 0x4321, mine, 0, seq, 4].iter().flat_map(|w| w.to_be_bytes()).collect();
            idp(SERVER_MAC, 5, &body)
        };
        for seq in 0..3u16 {
            check(&page);
            assert_eq!((page[30] & SPP_SEND_ACK, page[31], rd(&page, 36)), (SPP_SEND_ACK, 0, seq));
            let body = page[42..rd(&page, 2) as usize].to_vec();
            if seq == 1 {
                // A lost page: acknowledging the last one again resends it.
                l.send(&ack(seq));
                let again = recv(&mut l);
                assert_eq!((rd(&again, 36), &again[42..rd(&again, 2) as usize]), (seq, &body[..]));
            }
            got.extend(body);
            l.send(&ack(seq + 1));
            page = recv(&mut l);
        }
        assert_eq!(got, data);
        check(&page);
        assert_eq!((page[31], rd(&page, 36), rd(&page, 2)), (SST_CLOSE_REQUEST, 3, 42));
        let mut close = ack(4);
        close[14 + 31] = SST_CLOSE_CONFIRM;
        l.send(&close);
        assert_eq!(recv(&mut l)[31], SST_CLOSE_CONFIRM);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The servers' clock counts a pause (no visit from the machine) as
    /// one short step, and a server waiting on a connection ends as soon
    /// as the machine lets go of its network instead of two minutes later.
    #[test]
    fn servers_keep_the_machines_time_and_stop_with_it() {
        let clock = Clock::new();
        clock.tick();
        let before = clock.now();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(clock.now(), before, "no time passes between visits");
        clock.tick();
        assert_eq!(clock.now() - before, Clock::MAX_STEP);

        let (tx, _rx) = channel();
        let (net, _) = start_pup_services(Output::Ethernet3(tx), PUP_NET, services::Services::default(), 0, 0, false);
        let (done_tx, done) = channel();
        let done_tx = Mutex::new(done_tx);
        bsp::listen(&net, 1, 0o777, Arc::new(move |c: &bsp::Conn| {
            let token = c.next_token().map(drop);
            let _ = done_tx.lock().unwrap().send(token.is_err());
            token
        }));
        let rfc = Pup { ptype: bsp::RFC, id: 7, dst: PupAddr { net: 0, host: 1, socket: 0o777 }, src: PupAddr { net: 0, host: 0o100, socket: 0o4000 }, data: Vec::new() };
        let handler = net.st.lock().unwrap().handlers.get(&(1, 0o777)).cloned().unwrap();
        handler(&rfc);
        assert!(done.recv_timeout(Duration::from_millis(300)).is_err(), "the server waits for the user");
        net.hang_up();
        assert_eq!(done.recv_timeout(Duration::from_secs(2)), Ok(true));
    }

    /// Each boot a requester abandoned (a reset part-way) used to stay in
    /// the table, with its copy of the boot file, for good.
    #[test]
    fn an_abandoned_spp_boot_is_forgotten_when_the_requester_starts_another() {
        let dir = std::env::temp_dir().join(format!("dunnock-sppleak-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Test.boot");
        std::fs::write(&path, [7u8; 2000]).unwrap();
        let bf = BootFile::parse(&format!("xns AA000E20 {}", path.display())).unwrap();
        let s = services::Services { xns_boot: true, boot_files: vec![bf], ..Default::default() };
        let (tx, _rx) = channel();
        let (net, boot) = start_pup_services(Output::Ethernet10(tx), PUP_NET, s, 0, 0, true);
        let request = |connection: u16| {
            let mut f = vec![0xff; 6];
            f.extend_from_slice(&[0, 0, 0xaa, 1, 2, 3]);
            f.extend_from_slice(&ET_XNS);
            let mut idp = vec![0u8; 30];
            idp[2..4].copy_from_slice(&42u16.to_be_bytes());
            idp[5] = 9;
            f.extend(idp);
            f.extend([3u16, 0, 0xAA00, 0x0E20, connection, 0].iter().flat_map(|w| w.to_be_bytes()));
            f
        };
        for connection in [0x4321, 0x4322, 0x4323] {
            boot.xns(&net, &request(connection));
        }
        let spp = boot.spp.lock().unwrap();
        assert_eq!(spp.keys().map(|k| k.1).collect::<Vec<_>>(), [0x4323]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn names_and_time() {
        let s = services::Services { grapevine: true, client_name: "Workstation".into(), ..Default::default() };
        let me = [0, 0, 0xaa, 1, 2, 3];
        let mut l = LocalLink::start(s, 0, me);
        use crate::net::PacketLink;
        let p = Pup { ptype: 0o220, id: 9, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: b"GrapevineRServer".to_vec() };
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&me);
        f.extend_from_slice(&ET_PUP);
        f.extend(make_pup(&p));
        l.send(&f);
        let mut got = None;
        for _ in 0..100 {
            if let Some(r) = l.poll() {
                got = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let r = got.expect("an answer");
        assert_eq!(&r[0..6], &me);
        let q = parse_pup(&r[14..]).unwrap();
        assert_eq!(q.ptype, 0o221);
        assert_eq!(q.data, [PUP_NET, 1, 0, 0, 0, 0o50]);
    }

    #[test]
    fn pup_time_uses_the_time_servers_own_offset() {
        let s = services::Services { pup_time: true, ..Default::default() };
        let me = [0, 0, 0xaa, 1, 2, 3];
        let mut link = LocalLink::start_with_time_clock(s, -40 * 365 * 86_400, 3600, me);
        use crate::net::PacketLink;
        let p = Pup { ptype: 0o206, id: 10, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: Vec::new() };
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&me);
        f.extend_from_slice(&ET_PUP);
        f.extend(make_pup(&p));
        link.send(&f);
        let mut got = None;
        for _ in 0..100 {
            if let Some(r) = link.poll() {
                got = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let reply = parse_pup(&got.expect("a time answer")[14..]).unwrap();
        assert_eq!(reply.ptype, 0o207);
        let served = u32::from_be_bytes(reply.data[0..4].try_into().unwrap()) as i64;
        let expected = store::now_unix() + 3600 + SECONDS_1901_TO_1970;
        assert!((served - expected).abs() < 5, "served {served}, expected about {expected}");
    }

    /// Multi-host Pup FTP over the 3 Mb/s Ethernet bridge: two servers sharing
    /// the same volume name (`eris` and `phylum` both publishing `<Lisp>`) get
    /// distinct Pup hosts and serve their own files.
    #[test]
    fn multihost_ftp_over_three_megabit_ethernet() {
        let base = std::env::temp_dir().join(format!("dunnock-pup3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let eris_dir = base.join("eris-lisp");
        let phylum_dir = base.join("phylum-lisp");
        std::fs::create_dir_all(&eris_dir).unwrap();
        std::fs::create_dir_all(&phylum_dir).unwrap();
        std::fs::write(eris_dir.join("Harmony.txt"), b"from-eris").unwrap();
        std::fs::write(phylum_dir.join("Lyric.txt"), b"from-phylum").unwrap();

        let s = services::Services {
            file_server: true,
            shares: vec![
                store::Share { server: "eris".into(), volume: "Lisp".into(), dir: eris_dir },
                store::Share { server: "phylum".into(), volume: "Lisp".into(), dir: phylum_dir },
            ],
            ..Default::default()
        };
        let mut pup3 = Pup3::new(1, s, 0);
        let send_3mb = |pup3: &mut Pup3, dst_host: u8, socket: u32, ptype: u8, id: u32, data: Vec<u8>| {
            let p = Pup {
                ptype, id, data,
                dst: PupAddr { net: 1, host: dst_host, socket },
                src: PupAddr { net: 1, host: 0o100, socket: 0o777 },
            };
            let mut frame = vec![u16::from_be_bytes([dst_host, 0o100]), u16::from_be_bytes(ET_PUP)];
            frame.extend(words(&make_pup(&p)));
            assert!(pup3.receive(&frame, 10_000_000));
        };
        let recv_pup = |pup3: &Pup3| {
            let frame = pup3.replies.recv_timeout(Duration::from_secs(2)).unwrap();
            let bytes: Vec<u8> = frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
            parse_pup(&bytes).unwrap()
        };

        // Gateway reply fills in dst.net (for Alto BCPL Pup) and src.net (for Cedar),
        // and is held for the 2 ms 3 Mb/s turnaround before poll() delivers it.
        let gw_req = Pup {
            ptype: 0o200, id: 0, data: Vec::new(),
            dst: PupAddr { net: 0, host: 0, socket: 2 },
            src: PupAddr { net: 0, host: 0o100, socket: 2 },
        };
        let mut gw_req_frame = vec![u16::from_be_bytes([0, 0o100]), u16::from_be_bytes(ET_PUP)];
        gw_req_frame.extend(words(&make_pup(&gw_req)));
        assert!(pup3.receive(&gw_req_frame, 10_000_000));
        assert!(pup3.poll(10_000_000).is_none());
        let gw_frame = pup3.poll(12_000_000).expect("gateway reply after 2 ms");
        let gw_bytes: Vec<u8> = gw_frame[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
        let gw = parse_pup(&gw_bytes).unwrap();
        assert_eq!(gw.ptype, 0o201);
        assert_eq!(gw.src.net, 1);
        assert_eq!(gw.dst.net, 1);

        // Name lookup resolves eris and phylum to distinct hosts.
        send_3mb(&mut pup3, 0, 4, 0o220, 1, b"eris".to_vec());
        let eris_addr = recv_pup(&pup3);
        assert_eq!(eris_addr.ptype, 0o221);
        let eris_host = eris_addr.data[1];

        send_3mb(&mut pup3, 0, 4, 0o220, 2, b"phylum".to_vec());
        let phylum_addr = recv_pup(&pup3);
        assert_eq!(phylum_addr.ptype, 0o221);
        let phylum_host = phylum_addr.data[1];
        assert_ne!(eris_host, phylum_host);

        // Retrieve Lyric.txt from phylum over BSP using (Directory Lisp)(Server-Filename Lyric.txt).
        // Like Alto FTP.run, send M_VERSION without an initial ACK first.
        send_3mb(&mut pup3, phylum_host, 3, bsp::RFC, 100, vec![1, 0o100, 0, 0, 0o3, 0o77]);
        let rfc = recv_pup(&pup3);
        assert_eq!(rfc.ptype, bsp::RFC);
        assert_eq!(rfc.src.host, phylum_host);
        let conn_sock = u32::from_be_bytes(rfc.data[2..6].try_into().unwrap());
        // Send M_VERSION (0o10) + version 1 + M_EOC (6) without sending ACK first.
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::MARK, 100, vec![0o10]);
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::DATA, 101, b"\x01Alto FTP".to_vec());
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::AMARK, 110, vec![6]);
        // Server must reply with M_VERSION herald (AMARK 0o10) even before client ACKs.
        let mut saw_version = false;
        for _ in 0..10 {
            let p = recv_pup(&pup3);
            if matches!(p.ptype, bsp::MARK | bsp::AMARK) && p.data == [0o10] {
                saw_version = true;
                let next = p.id.wrapping_add(p.data.len() as u32);
                send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, next, vec![2, 0, 0, 4, 4, 0]);
                break;
            }
        }
        assert!(saw_version);
        // Drain herald text + EOC, ACKing as requested.
        for _ in 0..10 {
            let p = recv_pup(&pup3);
            if matches!(p.ptype, bsp::ADATA | bsp::AMARK) {
                let next = p.id.wrapping_add(p.data.len() as u32);
                send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, next, vec![2, 0, 0, 4, 4, 0]);
            }
            if matches!(p.ptype, bsp::MARK | bsp::AMARK) && p.data == [6] {
                break;
            }
        }
        // Send M_RETRIEVE mark (1) + plist + M_EOC mark (6).
        let plist = b"((Directory Lisp)(Server-Filename Lyric.txt))";
        let base_id = 111u32;
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::MARK, base_id, vec![1]);
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::DATA, base_id + 1, plist.to_vec());
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::AMARK, base_id + 1 + plist.len() as u32, vec![6]);

        // Wait for Here-Is-Property-List (0o13) + EOC (6), then send M_YES (3).
        let mut saw_plist = false;
        for _ in 0..20 {
            let p = recv_pup(&pup3);
            if matches!(p.ptype, bsp::DATA | bsp::ADATA | bsp::MARK | bsp::AMARK) {
                let ack_pos = p.id.wrapping_add(p.data.len() as u32);
                if p.ptype == bsp::MARK || p.ptype == bsp::AMARK {
                    if p.data == [0o13] {
                        saw_plist = true;
                    }
                    if p.data == [6] && saw_plist {
                        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, ack_pos, vec![2, 0, 0, 4, 4, 0]);
                        break;
                    }
                }
                if matches!(p.ptype, bsp::ADATA | bsp::AMARK) {
                    send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, ack_pos, vec![2, 0, 0, 4, 4, 0]);
                }
            }
        }
        assert!(saw_plist);

        let pos = base_id + 2 + plist.len() as u32;
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::MARK, pos, vec![3]);
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::DATA, pos + 1, vec![0]);
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::AMARK, pos + 2, vec![6]);

        let mut body = Vec::new();
        let mut in_file = false;
        for _ in 0..20 {
            let p = recv_pup(&pup3);
            if matches!(p.ptype, bsp::MARK | bsp::AMARK) {
                if p.data == [5] {
                    in_file = true;
                } else if p.data == [3] && in_file {
                    break;
                }
            } else if matches!(p.ptype, bsp::DATA | bsp::ADATA) && in_file {
                body.extend_from_slice(&p.data);
            }
            if matches!(p.ptype, bsp::ADATA | bsp::AMARK) {
                let next = p.id.wrapping_add(p.data.len() as u32);
                send_3mb(&mut pup3, phylum_host, conn_sock, bsp::ACK, next, vec![2, 0, 0, 4, 4, 0]);
            }
        }
        assert_eq!(body, b"from-phylum");
        send_3mb(&mut pup3, phylum_host, conn_sock, bsp::END, 100, Vec::new());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn xns_rip_and_time_v1_v2_responses() {
        // RIP request on socket 1
        let mut rip = vec![0u8; 32];
        rip[2..4].copy_from_slice(&32u16.to_be_bytes());
        rip[5] = IDP_RIP;
        rip[16..18].copy_from_slice(&XNS_RIP_SOCKET.to_be_bytes());
        rip[22..28].copy_from_slice(&[0x00, 0x00, 0xaa, 0x11, 0x22, 0x33]);
        rip[28..30].copy_from_slice(&0x4000u16.to_be_bytes());
        rip[30..32].copy_from_slice(&RIP_REQUEST.to_be_bytes());
        let reply = xns_rip_or_time(&rip, false, 0, &|_| {}).expect("RIP should reply even with xns_time off");
        assert_eq!(reply[5], IDP_RIP);
        assert_eq!(u16::from_be_bytes([reply[30], reply[31]]), RIP_RESPONSE);
        assert_eq!(u16::from_be_bytes([reply[0], reply[1]]), xns_checksum(&reply[2..]));

        // XNS Time v2 request on socket 8 (PEX client type 1, version 2, type 1)
        let mut t2 = vec![0u8; 40];
        t2[2..4].copy_from_slice(&40u16.to_be_bytes());
        t2[5] = IDP_PEX;
        t2[16..18].copy_from_slice(&XNS_TIME_SOCKET.to_be_bytes());
        t2[22..28].copy_from_slice(&[0x00, 0x00, 0xaa, 0x11, 0x22, 0x33]);
        t2[28..30].copy_from_slice(&0x4001u16.to_be_bytes());
        t2[30..34].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        t2[34..36].copy_from_slice(&PEX_CLIENT_TIME.to_be_bytes());
        t2[36..38].copy_from_slice(&2u16.to_be_bytes());
        t2[38..40].copy_from_slice(&1u16.to_be_bytes());
        assert!(xns_rip_or_time(&t2, false, 0, &|_| {}).is_none());
        let reply = xns_rip_or_time(&t2, true, 0, &|_| {}).expect("XNS Time v2 should reply");
        assert_eq!(reply.len(), 30 + 6 + 24);
        assert_eq!(u16::from_be_bytes([reply[34], reply[35]]), PEX_CLIENT_TIME);
        assert_eq!(u16::from_be_bytes([reply[36], reply[37]]), 2);
        assert_eq!(u16::from_be_bytes([reply[38], reply[39]]), 2);
        assert_eq!(u16::from_be_bytes([reply[0], reply[1]]), xns_checksum(&reply[2..]));

        // Legacy Pilot 10 Time v1 request (IDP_OLD_PEX)
        let mut t1 = vec![0u8; 36];
        t1[2..4].copy_from_slice(&36u16.to_be_bytes());
        t1[5] = IDP_OLD_PEX;
        t1[16..18].copy_from_slice(&XNS_TIME_SOCKET.to_be_bytes());
        t1[34..36].copy_from_slice(&PEX_CLIENT_TIME.to_be_bytes());
        let reply = xns_rip_or_time(&t1, true, 0, &|_| {}).expect("XNS Time v1 should reply");
        assert_eq!(reply.len(), 30 + 6 + 16);
        assert_eq!(u16::from_be_bytes([reply[34], reply[35]]), 2);
    }
}
