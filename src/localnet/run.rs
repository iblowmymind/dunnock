//! The Drongo servers this process runs for its machines: one per prefix
//! folder, started the first time a machine on that prefix asks, on a
//! thread of its own so that nothing waits on the emulation thread.
//!
//! A 10 Mb machine joins the server's network as a station
//! (`Server::attach`): on a NetHub the server hosts, it is a station in
//! this process and also meets the hub's other stations.  A 3 Mb machine
//! (Alto, Dolphin, Dorado) gets the server's Pup services on a wire of its
//! own (`Server::attach3`).

use crate::config::Config;
use crate::host::net::PacketLink;
use crate::host::serial::ConsolePipe;
use drongo::server::Server;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

/// A prefix's server: running, or why it could not start.  A failed start
/// is tried again the next time a machine asks.
#[derive(Clone)]
pub enum Started {
    Running(Arc<Server>),
    Failed(String),
}

/// The servers, by prefix folder.  Machines on one prefix share its
/// server, as they share its databases and its NetHub; this is the one
/// piece of process-wide state the network services keep.
static SERVERS: Mutex<BTreeMap<PathBuf, Started>> = Mutex::new(BTreeMap::new());

/// The prefix folder `cfg`'s machine uses: its own (`localnet.prefix`),
/// or the one Dunnock keeps in its data folder.
pub fn prefix_for(cfg: &Config) -> PathBuf {
    match cfg.option("localnet.prefix").map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => crate::library::data_dir().join("drongo"),
    }
}

/// The server on `prefix`, started now if it is not running.  This opens
/// databases and listens on ports: call it on a thread of its own.
pub fn server(prefix: &Path) -> Result<Arc<Server>, String> {
    let mut servers = SERVERS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(Started::Running(s)) = servers.get(prefix) {
        return Ok(s.clone());
    }
    let started = drongo::prefix::Prefix::open(prefix)
        .and_then(Server::start)
        .map_err(|e| format!("Drongo on {}: {e}", prefix.display()));
    let entry = match &started {
        Ok(s) => {
            if let Err(e) = s.serve_executives() {
                s.log("Executive", &format!("not listening at {}: {e}", s.profile(drongo::prefix::profile::SERVER, "Executive Address")));
            }
            Started::Running(s.clone())
        }
        Err(e) => Started::Failed(e.clone()),
    };
    servers.insert(prefix.to_path_buf(), entry);
    started
}

/// The state of the server on `prefix`, if a machine has asked for it.
pub fn status(prefix: &Path) -> Option<Started> {
    SERVERS.lock().unwrap_or_else(|p| p.into_inner()).get(prefix).cloned()
}

/// Something made on a thread of its own and taken when it is ready.
pub enum Pending<T> {
    Waiting(Receiver<Result<T, String>>),
    Ready(T),
    Failed(String),
}

impl<T: Send + 'static> Pending<T> {
    pub fn spawn(make: impl FnOnce() -> Result<T, String> + Send + 'static) -> Pending<T> {
        let (tx, rx) = channel();
        let made = std::thread::Builder::new().name("drongo start".into()).spawn(move || {
            let _ = tx.send(make());
        });
        match made {
            Ok(_) => Pending::Waiting(rx),
            Err(e) => Pending::Failed(e.to_string()),
        }
    }

    /// The thing, if it was ready when last asked for.
    pub fn ready(&self) -> Option<&T> {
        match self {
            Pending::Ready(t) => Some(t),
            Pending::Waiting(_) | Pending::Failed(_) => None,
        }
    }

    /// The thing, once it is ready.
    pub fn get(&mut self) -> Option<&mut T> {
        if let Pending::Waiting(rx) = self {
            *self = match rx.try_recv() {
                Ok(Ok(t)) => Pending::Ready(t),
                Ok(Err(e)) => Pending::Failed(e),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Pending::Failed("the start thread ended".into()),
            };
        }
        match self {
            Pending::Ready(t) => Some(t),
            Pending::Waiting(_) | Pending::Failed(_) => None,
        }
    }
}

impl PacketLink for drongo::net::Station {
    fn send(&mut self, frame: &[u8]) {
        drongo::net::Station::send(self, frame);
    }
    fn poll(&mut self) -> Option<Vec<u8>> {
        drongo::net::Station::poll(self)
    }
}

/// A 10 Mb machine's Ethernet on its prefix's server: quiet until the
/// server is up and the machine has joined its network.
pub struct Link(Pending<Box<dyn PacketLink>>);

impl Link {
    pub fn new(cfg: &Config, local: [u8; 6]) -> Link {
        let prefix = prefix_for(cfg);
        let name = cfg.display_name();
        Link(Pending::spawn(move || join(&*server(&prefix)?, &name, local)))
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
        if let Some(l) = self.0.get() {
            l.send(frame);
        }
    }
    fn poll(&mut self) -> Option<Vec<u8>> {
        self.0.get()?.poll()
    }
}

/// A 3 Mb machine's Pup services from its prefix's server.
pub fn pup3_for(cfg: &Config) -> Pending<drongo::Pup3> {
    let prefix = prefix_for(cfg);
    Pending::spawn(move || Ok(server(&prefix)?.attach3()))
}

/// The Services Executive of the server on `prefix`, run in this process
/// on a console window's pipe: what it prints goes to the window, what is
/// typed there comes to it.  It ends when the window lets go of the pipe.
pub fn open_executive(prefix: PathBuf) -> Arc<ConsolePipe> {
    let pipe = Arc::new(ConsolePipe::default());
    let mut term = PipeTerm(pipe.clone());
    let started = std::thread::Builder::new().name("services executive".into()).spawn(move || match server(&prefix) {
        Ok(s) => {
            let _ = drongo::exec::term::Term::put(&mut term, &s.herald());
            drongo::exec::Session::new(s, &mut term, drongo::server::LOCAL.into(), false).run();
        }
        Err(e) => term.0.show(format!("{e}\r\n").as_bytes()),
    });
    if let Err(e) = started {
        pipe.show(format!("The Services Executive could not start: {e}\r\n").as_bytes());
    }
    pipe
}

/// An Executive's terminal on a console window's pipe.
struct PipeTerm(Arc<ConsolePipe>);

impl drongo::exec::term::Term for PipeTerm {
    fn put(&mut self, s: &str) -> std::io::Result<()> {
        self.0.show(s.replace('\n', "\r\n").as_bytes());
        Ok(())
    }

    fn key(&mut self) -> std::io::Result<u8> {
        loop {
            // The window is the pipe's only other holder.
            if Arc::strong_count(&self.0) == 1 {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            if let Some(&b) = self.0.take_typed(1).first() {
                return Ok(b);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
}

/// A new prefix in a folder of its own whose NetHub and Executive listen
/// on ports the system picks, so tests run side by side and beside a
/// running Dunnock or Drongo.
#[cfg(test)]
pub fn test_prefix(name: &str) -> PathBuf {
    use drongo::prefix::profile::{NETWORK, SERVER};
    let dir = std::env::temp_dir().join(format!("dunnock-drongo-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = drongo::prefix::Prefix::open(&dir).unwrap();
    for (section, entry) in [(NETWORK, "NetHub Address"), (SERVER, "Executive Address"), (SERVER, "Management Address")] {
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

    fn until<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
        (0..500).find_map(|_| f().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            None
        }))
    }

    #[test]
    fn a_ten_megabit_machine_on_local_network_services_finds_its_prefixs_name_server() {
        let prefix = test_prefix("tenmb");
        let mut cfg = Config { model: Model::Daybreak, net_interface: NetInterface::Local, ..Config::default() };
        cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
        let me = [0, 0, 0xaa, 1, 2, 3];
        let mut link = crate::host::net::link_for(&cfg, me);
        let p = Pup { ptype: 0o220, id: 9, dst: PupAddr { net: 0, host: 0, socket: 4 }, src: PupAddr { net: 0, host: 0o100, socket: 0o777 }, data: b"GrapevineRServer".to_vec() };
        let mut f = vec![0xff; 6];
        f.extend_from_slice(&me);
        f.extend_from_slice(&[0x02, 0x00]);
        f.extend(make_pup(&p));
        let reply = until(|| {
            link.send(&f);
            link.poll()
        })
        .expect("an answer from the prefix's server");
        assert_eq!(&reply[0..6], &me);
        assert_eq!(parse_pup(&reply[14..]).unwrap().ptype, 0o221);
        assert!(matches!(status(&prefix), Some(Started::Running(_))));
    }

    #[test]
    fn the_services_executive_runs_on_a_console_windows_pipe() {
        let pipe = open_executive(test_prefix("exec"));
        let mut shown = Vec::new();
        let text = until(|| {
            shown.extend(pipe.take_output());
            let text = String::from_utf8_lossy(&shown).into_owned();
            text.contains("Server Name:").then_some(text)
        })
        .expect("the Executive's herald");
        assert!(text.contains("\r\n"), "lines end as a terminal expects: {text:?}");
    }
}
