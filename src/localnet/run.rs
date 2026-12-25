//! The Drongo servers this process runs for its machines: one per prefix
//! folder, started the first time a machine on that prefix asks, on a
//! thread of its own so that nothing waits on the emulation thread.
//!
//! A 10 Mb machine joins the server's network as a station
//! (`Server::attach`): on a NetHub the server hosts, it is a station in
//! this process and also meets the hub's other stations.  A 3 Mb machine
//! (Alto, Dolphin, Dorado) joins the same way, its packets carried in 10 Mb
//! frames (`host::net::ether3`).
//!
//! A new prefix has no server name or network number until genesis sets
//! it up, which the Drongo Manager does over the setup API.  Until then machines on the prefix wait off the emulation
//! thread, quiet, and join once it is set up.

use crate::config::Config;
use crate::host::net::PacketLink;
use drongo::api::setup::Setup;
use drongo::catalog::Service;
use drongo::server::Server;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// A prefix's server as the rest of Dunnock sees it.
#[derive(Clone)]
pub enum Started {
    Running(Arc<Server>),
    /// Not set up: the setup API is waiting for the Drongo Manager.
    SettingUp,
    /// It could not start; tried again the next time a machine asks.
    Failed(String),
}

/// What this process holds for a prefix.
enum Entry {
    Running(Arc<Server>),
    /// The setup API of a prefix genesis has not set up.
    SettingUp(Setup),
    Failed(String),
}

/// The servers, by prefix folder.  Machines on one prefix share its
/// server, as they share its databases and its NetHub; this is the one
/// piece of process-wide state the network services keep.
static SERVERS: Mutex<BTreeMap<PathBuf, Entry>> = Mutex::new(BTreeMap::new());

fn lock() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, Entry>> {
    SERVERS.lock().unwrap_or_else(|p| p.into_inner())
}

/// The prefix folder `cfg`'s machine uses: its own (`localnet.prefix`),
/// or the one Dunnock keeps in its data folder.
pub fn prefix_for(cfg: &Config) -> PathBuf {
    match cfg.option("localnet.prefix").map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => crate::library::data_dir().join("drongo"),
    }
}

/// The server on `prefix`, started now if it is not running (closing
/// the setup API, whose address its management API takes).  This opens
/// databases and listens on ports: call it on a thread of its own.
pub fn server(prefix: &Path) -> Result<Arc<Server>, String> {
    start(&mut lock(), prefix)
}

fn start(servers: &mut BTreeMap<PathBuf, Entry>, prefix: &Path) -> Result<Arc<Server>, String> {
    match servers.remove(prefix) {
        Some(Entry::Running(server)) => {
            servers.insert(prefix.to_path_buf(), Entry::Running(server.clone()));
            return Ok(server);
        }
        Some(Entry::SettingUp(setup)) => {
            setup.finish();
            drop(setup);
        }
        Some(Entry::Failed(_)) | None => {}
    }
    let started = drongo::prefix::Prefix::open(prefix)
        .and_then(Server::start)
        .map_err(|e| format!("Drongo on {}: {e}", prefix.display()));
    let entry = match &started {
        Ok(s) => {
            if let Err(e) = s.serve_executives() {
                s.log("Executive", &format!("not listening at {}: {e}", s.profile(drongo::prefix::profile::SERVER, "Executive Address")));
            }
            Entry::Running(s.clone())
        }
        Err(e) => Entry::Failed(e.clone()),
    };
    servers.insert(prefix.to_path_buf(), entry);
    started
}

/// The state of the server on `prefix`, if anything has asked for it.
pub fn status(prefix: &Path) -> Option<Started> {
    lock().get(prefix).map(|e| match e {
        Entry::Running(server) => Started::Running(server.clone()),
        Entry::SettingUp(_) => Started::SettingUp,
        Entry::Failed(e) => Started::Failed(e.clone()),
    })
}

/// Where the Drongo Manager reaches a prefix's server, and its session
/// there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Management {
    /// `host:port` of the management API.
    pub address: String,
    /// An administrator's for a set-up prefix; for one genesis has not set
    /// up, the setup API's (the Manager then runs genesis, and the
    /// administrator it makes logs on).
    pub session: String,
}

/// Whose sessions these are, as the server lists them.
const PROGRAM: &str = "Dunnock";

/// The management API of the server on `prefix` and a session with it,
/// starting the server, or for a prefix that is not set up the setup
/// API.  Once genesis is done through it, the server starts in its
/// place.  This opens databases and listens: call it off the UI thread.
pub fn management(prefix: &Path) -> Result<Management, String> {
    let failed = |e: &dyn std::fmt::Display| format!("Drongo on {}: {e}", prefix.display());
    let setting_up = |s: &Setup| Ok(Management { address: s.addr.to_string(), session: s.session(PROGRAM).map_err(|e| failed(&e))? });
    let mut servers = lock();
    if let Some(Entry::SettingUp(setup)) = servers.get(prefix) {
        return setting_up(setup);
    }
    let p = drongo::prefix::Prefix::open(prefix).map_err(|e| failed(&e))?;
    if !drongo::genesis::done(&p) {
        let setup = drongo::api::setup::serve(prefix).map_err(|e| failed(&e))?;
        let m = setting_up(&setup);
        servers.insert(prefix.to_path_buf(), Entry::SettingUp(setup));
        let prefix = prefix.to_path_buf();
        // Genesis may also be done at the Executive window or a machine
        // may start the server first; either way the setup API goes.
        let _ = std::thread::Builder::new().name("drongo setup".into()).spawn(move || loop {
            std::thread::sleep(SETUP_POLL);
            let mut servers = lock();
            let Some(Entry::SettingUp(setup)) = servers.get(&prefix) else { return };
            if setup.done() || drongo::prefix::Prefix::open(&prefix).is_ok_and(|p| drongo::genesis::done(&p)) {
                let _ = start(&mut servers, &prefix);
                return;
            }
        });
        return m;
    }
    let server = start(&mut servers, prefix)?;
    // Whoever stopped the Manager Service has it back by opening the
    // Manager here.
    let _ = server.run_service(Service::Manager);
    let _ = server.start_service(Service::Manager);
    let address = drongo::api::reached(&server).map_err(|e| failed(&format!("the Manager Service is not reached: {e}")))?.to_string();
    let session = drongo::api::session(&server, PROGRAM, drongo::api::caller::Scope::Admin).map_err(|e| failed(&e))?;
    Ok(Management { address, session })
}

/// Something made on a thread of its own and taken when it is ready.
/// The thread can tell when nobody wants it any more (the `Pending` was
/// dropped) and give up.
pub struct Pending<T> {
    state: State<T>,
    _wanted: Arc<()>,
}

enum State<T> {
    Waiting(Receiver<Result<T, String>>),
    Ready(T),
    /// It could not be made, and why.
    Failed(String),
}

impl<T: Send + 'static> Pending<T> {
    pub fn spawn(make: impl FnOnce(&Weak<()>) -> Result<T, String> + Send + 'static) -> Pending<T> {
        let wanted = Arc::new(());
        let weak = Arc::downgrade(&wanted);
        let (tx, rx) = channel();
        let made = std::thread::Builder::new().name("drongo start".into()).spawn(move || {
            let _ = tx.send(make(&weak));
        });
        let state = match made {
            Ok(_) => State::Waiting(rx),
            Err(e) => State::Failed(e.to_string()),
        };
        Pending { state, _wanted: wanted }
    }

    /// The thing, if it was ready when last asked for.
    pub fn ready(&self) -> Option<&T> {
        match &self.state {
            State::Ready(t) => Some(t),
            State::Waiting(_) | State::Failed(_) => None,
        }
    }

    /// Why it could not be made, once that is known.
    pub fn failure(&self) -> Option<&str> {
        match &self.state {
            State::Failed(e) => Some(e),
            State::Waiting(_) | State::Ready(_) => None,
        }
    }

    /// The thing, once it is ready.
    pub fn get(&mut self) -> Option<&mut T> {
        if let State::Waiting(rx) = &self.state {
            self.state = match rx.try_recv() {
                Ok(Ok(t)) => State::Ready(t),
                Ok(Err(e)) => State::Failed(e),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => State::Failed("the start thread ended".into()),
            };
        }
        match &mut self.state {
            State::Ready(t) => Some(t),
            State::Waiting(_) | State::Failed(_) => None,
        }
    }
}

/// How often a machine waiting for its prefix's genesis looks again.
const SETUP_POLL: Duration = Duration::from_secs(1);

/// The server on `prefix` once genesis has set the prefix up, waiting
/// for that as long as someone `wanted` it.
fn server_when_set_up(prefix: &Path, wanted: &Weak<()>) -> Result<Arc<Server>, String> {
    let p = drongo::prefix::Prefix::open(prefix).map_err(|e| format!("Drongo on {}: {e}", prefix.display()))?;
    while !drongo::genesis::done(&p) {
        if wanted.strong_count() == 0 {
            return Err("no longer wanted".into());
        }
        std::thread::sleep(SETUP_POLL);
    }
    server(prefix)
}

impl PacketLink for drongo::net::Station {
    fn send(&mut self, frame: &[u8]) {
        drongo::net::Station::send(self, frame);
    }
    fn poll(&mut self) -> Option<Vec<u8>> {
        drongo::net::Station::poll(self)
    }
}

/// A machine's Ethernet on its prefix's server.  What the machine sends
/// before the server is up, such as the boot request of its power-on, goes
/// out once it has joined the network.
pub struct Link {
    station: Pending<Box<dyn PacketLink>>,
    early: VecDeque<Vec<u8>>,
}

/// How many frames wait for the server; the oldest go first.
const EARLY_FRAMES: usize = 16;

impl Link {
    pub fn new(cfg: &Config, local: [u8; 6]) -> Link {
        let prefix = prefix_for(cfg);
        let name = cfg.display_name();
        let station = Pending::spawn(move |wanted| join(&*server_when_set_up(&prefix, wanted)?, &name, local));
        Link { station, early: VecDeque::new() }
    }

    fn station(&mut self) -> Option<&mut Box<dyn PacketLink>> {
        let station = self.station.get()?;
        for f in self.early.drain(..) {
            station.send(&f);
        }
        Some(station)
    }
}

/// Put the station `local` on `server`'s network.  When the services are
/// on a host Ethernet adapter, which one process can't share with itself,
/// the machine goes on that adapter beside them.
fn join(server: &Server, name: &str, local: [u8; 6]) -> Result<Box<dyn PacketLink>, String> {
    use drongo::prefix::profile::NETWORK;
    match server.attach(name, local) {
        Ok(station) => Ok(Box::new(station)),
        Err(e) if server.profile(NETWORK, "Attachment") == "Ethernet Adapter" => {
            let adapter = server.profile(NETWORK, "Ethernet Adapter");
            crate::host::net::pcap::PcapLink::open(&adapter, local)
                .map(|l| Box::new(l) as Box<dyn PacketLink>)
                .map_err(|p| format!("{e}; adapter {adapter}: {p}"))
        }
        Err(e) => Err(e),
    }
}

impl PacketLink for Link {
    fn send(&mut self, frame: &[u8]) {
        if let Some(l) = self.station() {
            l.send(frame);
        } else if self.station.failure().is_none() {
            if self.early.len() == EARLY_FRAMES {
                self.early.pop_front();
            }
            self.early.push_back(frame.to_vec());
        }
    }
    fn poll(&mut self) -> Option<Vec<u8>> {
        self.station()?.poll()
    }
}

/// How far a prefix is from serving its machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    /// Genesis has not named the server: it cannot start.
    NeedsSetup,
    /// Set up, but no service runs (a new prefix runs none until told).
    NoServices,
    Serving,
}

/// How far `prefix` is from serving its machines.  A prefix folder not
/// made yet needs setting up; this never makes one.
pub fn readiness(prefix: &Path) -> Readiness {
    let services = match status(prefix) {
        Some(Started::Running(s)) => s.contexts(),
        Some(Started::SettingUp) => return Readiness::NeedsSetup,
        Some(Started::Failed(_)) | None => {
            if !prefix.join("config.db").exists() {
                return Readiness::NeedsSetup;
            }
            let Ok(p) = drongo::prefix::Prefix::open(prefix) else { return Readiness::Serving };
            if !drongo::genesis::done(&p) {
                return Readiness::NeedsSetup;
            }
            p.active()
        }
    };
    if services.is_empty() {
        Readiness::NoServices
    } else {
        Readiness::Serving
    }
}

/// What genesis is told for a test prefix.
#[cfg(test)]
fn test_genesis() -> drongo::genesis::Genesis {
    use drongo::genesis::{Admin, Genesis};
    Genesis {
        network: 1,
        server: "Dunnock:Test:Xerox".into(),
        description: String::new(),
        admin: Admin { name: "Admin".into(), password: "testpass".into(), description: String::new() },
        file_service: "Files".into(),
    }
}

/// A new prefix in a folder of its own, set up by genesis and running the
/// Clearinghouse, Time, Boot and Pup services, whose NetHub and Executive listen
/// on ports the system picks, so tests run side by side and beside a
/// running Dunnock or Drongo.
#[cfg(test)]
pub fn test_prefix(name: &str) -> PathBuf {
    let dir = new_test_prefix(name);
    let p = drongo::prefix::Prefix::open(&dir).unwrap();
    drongo::genesis::run(&p, &test_genesis()).unwrap();
    // A new prefix runs no service until it is told to.
    use drongo::catalog::Service;
    for s in [Service::Clearinghouse, Service::Time, Service::Boot, Service::Pup] {
        p.set_active(s, true).unwrap();
    }
    dir
}

/// What `f` gives once it gives something.  A server's first start waits for
/// the disk, which tests running side by side share: it has half a minute.
#[cfg(test)]
pub fn until<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let made = f();
        if made.is_some() || std::time::Instant::now() >= end {
            return made;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A test prefix genesis has not set up yet.
#[cfg(test)]
pub fn new_test_prefix(name: &str) -> PathBuf {
    use drongo::prefix::profile::{ADDRESSES, MANAGER, NETWORK, SERVER};
    let dir = std::env::temp_dir().join(format!("dunnock-drongo-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = drongo::prefix::Prefix::open(&dir).unwrap();
    for (section, entry) in [(NETWORK, "NetHub Address"), (SERVER, "Executive Address"), (MANAGER, ADDRESSES)] {
        p.set(section, entry, "127.0.0.1:0").unwrap();
    }
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NetInterface;
    use crate::machine::Model;
    use drongo::{make_pup, parse_pup, Pup, PupAddr};

    /// A ten-megabit machine's Ethernet on `prefix`, and a Pup name
    /// lookup frame it sends.
    fn ten_megabit_machine(prefix: &Path) -> (Box<dyn PacketLink>, Vec<u8>) {
        let mut cfg = Config { model: Model::Daybreak, net_interface: NetInterface::Local, ..Config::default() };
        cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
        let me = [0, 0, 0xaa, 1, 2, 3];
        let link = crate::host::net::link_for(&cfg, me);
        let p = Pup { ptype: 0o220, id: 9, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: b"GrapevineRServer".to_vec() };
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&me);
        f.extend_from_slice(&[0x02, 0x00]);
        f.extend(make_pup(&p));
        (link, f)
    }

    #[test]
    fn a_machine_on_a_new_prefix_waits_quietly_and_joins_once_genesis_sets_it_up() {
        let prefix = new_test_prefix("genesis-wait");
        let (mut link, f) = ten_megabit_machine(&prefix);
        for _ in 0..30 {
            link.send(&f);
            assert!(link.poll().is_none(), "no services before genesis");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(status(&prefix).is_none(), "nothing tried to start the server");
        drongo::genesis::run(&drongo::prefix::Prefix::open(&prefix).unwrap(), &test_genesis()).unwrap();
        let reply = until(|| {
            link.send(&f);
            link.poll()
        });
        assert!(reply.is_some(), "an answer once the prefix is set up");
    }

    #[test]
    fn a_ten_megabit_machine_on_local_network_services_finds_its_prefixs_name_server() {
        let prefix = test_prefix("tenmb");
        let me = [0, 0, 0xaa, 1, 2, 3];
        let (mut link, f) = ten_megabit_machine(&prefix);
        // The server's own broadcasts can come before the answer.
        let reply = until(|| {
            link.send(&f);
            link.poll().filter(|r| r.starts_with(&me))
        })
        .expect("an answer from the prefix's server");
        assert_eq!(parse_pup(&reply[14..]).unwrap().ptype, 0o221);
        assert!(matches!(status(&prefix), Some(Started::Running(_))));
    }

    /// What the management API answers a call made with `session`.
    fn called(at: &Management, session: &str, method: &str) -> String {
        use std::io::{Read, Write};
        let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}"}}"#);
        let mut s = std::net::TcpStream::connect(&at.address).expect("the API listens");
        write!(s, "POST /rpc HTTP/1.1\r\nHost: {}\r\nCookie: {}={session}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", at.address, drongo::api::COOKIE, body.len()).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn the_manager_gets_an_administrators_session_with_a_set_up_prefixs_server() {
        let prefix = test_prefix("manager");
        let first = management(&prefix).expect("the management API");
        let m = management(&prefix).expect("asked again");
        assert_eq!(first.address, m.address);
        let answer = called(&m, &m.session, "sessions.list");
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains(PROGRAM), "{answer}");
        assert!(called(&m, &first.session, "sessions.list").starts_with("HTTP/1.1 401"), "the new session is in the old one's place");
    }

    #[test]
    fn opening_the_manager_starts_a_stopped_manager_service() {
        let prefix = test_prefix("manager-stopped");
        let server = server(&prefix).unwrap();
        for off in [Server::stop_service, |s: &Server, m| s.disable_service(m).map_err(|e| panic!("{e}"))] {
            management(&prefix).expect("the management API");
            off(&server, Service::Manager).unwrap();
            let m = management(&prefix).expect("started again");
            assert!(called(&m, &m.session, "sessions.list").starts_with("HTTP/1.1 200"));
        }
    }

    #[test]
    fn the_manager_sets_up_a_new_prefix_and_the_server_starts_once_genesis_is_done() {
        let prefix = new_test_prefix("manager-genesis");
        let setup = management(&prefix).expect("the setup API");
        assert!(called(&setup, &setup.session, "genesis.status").starts_with("HTTP/1.1 200"));
        assert!(matches!(status(&prefix), Some(Started::SettingUp)));
        assert_eq!(management(&prefix).unwrap().address, setup.address, "one setup API per prefix");
        drongo::genesis::run(&drongo::prefix::Prefix::open(&prefix).unwrap(), &test_genesis()).unwrap();
        let running = until(|| matches!(status(&prefix), Some(Started::Running(_))).then_some(()));
        assert!(running.is_some(), "the server starts in the setup API's place");
        let server = management(&prefix).expect("the management API");
        assert!(called(&server, &setup.session, "sessions.list").starts_with("HTTP/1.1 401"), "the administrator logs on");
    }

    fn parse_nethub_addr(srv: &Server) -> (String, u16) {
        let st = srv.attachment();
        let rest = st.strip_prefix("Hosting NetHub at ").unwrap_or_else(|| panic!("not hosting NetHub: {st}"));
        let addr = rest.split_whitespace().next().unwrap();
        let (h, p) = addr.rsplit_once(':').unwrap();
        (h.to_string(), p.parse().unwrap())
    }

    fn setup_pup_server(tag: &str) -> (PathBuf, Arc<Server>) {
        use drongo::catalog::Service;
        let prefix = new_test_prefix(tag);
        let p = drongo::prefix::Prefix::open(&prefix).unwrap();
        drongo::genesis::run(&p, &test_genesis()).unwrap();
        for s in [Service::Clearinghouse, Service::File, Service::Time, Service::Boot, Service::Pup] {
            p.set_active(s, true).unwrap();
        }
        let srv = server(&prefix).unwrap();
        srv.fs.create("Files").unwrap();
        srv.fs.set_state("Files", drongo::volumes::State::Online).unwrap();
        srv.fs.add_drawer("Files", "Boot", "Admin:Test:Xerox", 0).unwrap();
        let boot_dir = srv.fs.drawer_dir("Files", "Boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        // Minimal 512-byte Alto boot file (loops in place at start, never halts).
        std::fs::write(boot_dir.join("NetExec.boot!1"), vec![0u8; 512]).unwrap();
        srv.boot.put(drongo::boot_service::PROFILE_FILE, b"Key: Alto Boot 10 [Files]<Boot>NetExec.boot\n").unwrap();
        srv.reload_boot_profile();
        srv.refresh_services();
        (prefix, srv)
    }

    fn pup_word_req(ptype: u8, id: u32, socket: u32, data: &[u8]) -> Vec<u16> {
        let p = Pup {
            ptype,
            id,
            dst: PupAddr { net: 0, host: 0, socket },
            src: PupAddr { net: 0, host: 0o100, socket: 0o777 },
            data: data.to_vec(),
        };
        let mut w = vec![0o100u16, 0o1000];
        w.extend(make_pup(&p).chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])));
        w
    }

    fn parse_pup_word_frame(f: &[u16]) -> Option<Pup> {
        if f.get(1) != Some(&0o1000) {
            return None;
        }
        let b: Vec<u8> = f[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
        parse_pup(&b)
    }

    #[test]
    fn pup_services_answer_time_name_gateway_and_echo_over_local_and_nethub() {
        let (prefix, srv) = setup_pup_server("pup-misc-both");
        let (host, port) = parse_nethub_addr(&srv);

        // 1. Local network services
        let mut local_cfg = Config { model: Model::Alto, net_interface: NetInterface::Local, ..Config::default() };
        local_cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
        let mut local = crate::machine::dolphin::ether3::node_for(&local_cfg);
        // 2. A NetHub
        let hub_cfg = Config {
            model: Model::Alto,
            net_interface: NetInterface::NetHub,
            nethub_host: host,
            nethub_port: port,
            ..Config::default()
        };
        let mut hub = crate::machine::dolphin::ether3::node_for(&hub_cfg);

        for (label, node) in [("local", &mut local), ("nethub", &mut hub)] {
            let mut now = 0u64;
            let mut ask = |ptype: u8, id: u32, socket: u32, data: &[u8], want: u8| {
                let req = pup_word_req(ptype, id, socket, data);
                let mut seen = Vec::new();
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let mut attempt = 0u32;
                while std::time::Instant::now() < deadline {
                    if attempt.is_multiple_of(10) {
                        node.receive(&req, now);
                    }
                    attempt += 1;
                    for _ in 0..20 {
                        now += 2_000_000;
                        if let Some(f) = node.poll(now) {
                            seen.push((f.first().copied(), f.get(1).copied(), f.get(3).copied()));
                            if let Some(p) = parse_pup_word_frame(&f) {
                                if p.ptype == want {
                                    return p;
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let rows: Vec<(String, String)> = {
                    let c = srv.prefix.config.lock();
                    let mut q = c.prepare("SELECT source, message FROM log").unwrap();
                    q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect()
                };
                panic!("{label}: timed out waiting for Pup type {want:o}; seen={seen:?}; log={rows:?}");
            };
            let gw = ask(0o200, 1, 2, &[], 0o201);
            assert_eq!(gw.dst.net, 5, "{label}: gateway fills dst.net");
            let st = ask(0o200, 2, 4, &[], 0o201);
            assert_eq!(st.dst.net, 5, "{label}: string time");
            let ot = ask(0o204, 3, 4, &[], 0o205);
            assert_eq!(ot.data.len(), 4, "{label}: old alto time");
            let nt = ask(0o206, 4, 4, &[], 0o207);
            assert_eq!(nt.data.len(), 10, "{label}: new alto time");
            let nm = ask(0o220, 5, 4, b"Files", 0o221);
            assert_eq!(nm.dst.net, 5, "{label}: name lookup fills dst.net");
            let ec = ask(1, 6, 5, b"ping", 2);
            assert_eq!(ec.data, b"ping", "{label}: echo");
        }
        let rows: Vec<(String, String)> = {
            let c = srv.prefix.config.lock();
            let mut q = c.prepare("SELECT source, message FROM log").unwrap();
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect()
        };
        assert!(rows.iter().any(|(src, msg)| src == "Time Service" && msg.contains("time to 0#100#")), "{rows:?}");
    }

    /// Run `alto` until the server has sent it a boot file, or for ten
    /// seconds, and say how many it sent.  The Alto never runs ahead of the
    /// clock: the server's Breath of Life comes by the clock, and has to
    /// find the boot keys still held.
    fn run_until_sent(alto: &mut crate::machine::alto::system::Alto, srv: &Server) -> u64 {
        use crate::machine::Machine;
        const STEP: Duration = Duration::from_millis(5);
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            let sent = srv.boot.stats.boot_sent.load(std::sync::atomic::Ordering::Relaxed);
            if sent >= 1 {
                return sent;
            }
            if u128::from(alto.now_ns()) < start.elapsed().as_nanos() {
                alto.run_for_deferred(STEP.as_nanos() as u64);
            } else {
                std::thread::sleep(STEP);
            }
        }
        0
    }

    #[test]
    fn real_alto_rom_etherboots_from_local_and_nethub() {
        // Local mode
        {
            let (prefix, srv) = setup_pup_server("alto-local");
            let mut cfg = Config { model: Model::Alto, net_interface: NetInterface::Local, ..Config::default() };
            cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
            cfg.options.insert("alto.boot_keys".into(), "BS '".into());
            let mut alto = crate::machine::alto::system::Alto::new(&cfg).expect("Alto ROMs loaded");
            let sent = run_until_sent(&mut alto, &srv);
            let asked = srv.boot.stats.boot_requested.load(std::sync::atomic::Ordering::Relaxed);
            let rows: Vec<(String, String)> = {
                let c = srv.prefix.config.lock();
                let mut q = c.prepare("SELECT source, message FROM log").unwrap();
                q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect()
            };
            assert!(asked >= 1 && sent >= 1, "local Alto EtherBoot failed: requested={asked} sent={sent} log={rows:?}");
            assert!(rows.iter().any(|(src, msg)| src == "Boot Service" && msg.contains("boot file request")), "{rows:?}");
        }
        // NetHub mode (0xBEEF over TCP NetHub)
        {
            let (_prefix, srv) = setup_pup_server("alto-nethub");
            let (host, port) = parse_nethub_addr(&srv);
            let mut cfg = Config {
                model: Model::Alto,
                net_interface: NetInterface::NetHub,
                nethub_host: host,
                nethub_port: port,
                ..Config::default()
            };
            cfg.options.insert("alto.boot_keys".into(), "BS '".into());
            let mut alto = crate::machine::alto::system::Alto::new(&cfg).expect("Alto ROMs loaded");
            let sent = run_until_sent(&mut alto, &srv);
            let asked = srv.boot.stats.boot_requested.load(std::sync::atomic::Ordering::Relaxed);
            let rows: Vec<(String, String)> = {
                let c = srv.prefix.config.lock();
                let mut q = c.prepare("SELECT source, message FROM log").unwrap();
                q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect()
            };
            assert!(asked >= 1 && sent >= 1, "NetHub Alto EtherBoot failed: requested={asked} sent={sent} log={rows:?}");
            assert!(rows.iter().any(|(src, msg)| src == "Boot Service" && msg.contains("boot file request")), "{rows:?}");
        }
    }

    #[test]
    fn dolphin_and_dorado_reconnect_wakes_ether_polling() {
        use crate::machine::dolphin::ether3::{node_for, Ether3, Quiet};
        use crate::machine::dolphin::Controller;
        use crate::machine::dorado::devices::reconnect as dorado_reconnect;
        use crate::machine::dorado::ether::Ether as DoradoEther;

        let off = Config { model: Model::Dolphin, net_interface: NetInterface::None, ..Config::default() };
        let on = Config {
            model: Model::Dolphin,
            net_interface: NetInterface::NetHub,
            nethub_host: "127.0.0.1".into(),
            nethub_port: 1,
            ..Config::default()
        };
        let mut e3 = Ether3::new(0o100, Box::new(Quiet));
        assert_eq!(e3.next_event(), u64::MAX);
        e3.set_node(node_for(&on));
        assert!(e3.next_event() < u64::MAX, "Dolphin Ether3 wakes once NetHub node is attached");

        let mut cpu = crate::machine::dorado::cpu::Cpu::new(1024);
        cpu.io.push(Box::new(DoradoEther::new(0o100, Box::new(Quiet))));
        assert_eq!(cpu.io[0].next_event(), u64::MAX);
        dorado_reconnect(&mut cpu, &off, &on);
        assert!(cpu.io[0].next_event() < u64::MAX, "Dorado Ether wakes after reconnect");
    }

}
