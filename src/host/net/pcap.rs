//! A host Ethernet adapter through libpcap (Npcap on Windows).
//!
//! The library is loaded when a machine first asks for it, not linked: the
//! emulator builds without the pcap headers or the Npcap SDK and runs where
//! neither is installed, with this attachment simply unavailable.
//!
//! The emulated machine is a station of its own on the adapter's Ethernet,
//! with its own host address: the adapter is opened in promiscuous mode and
//! every frame on the wire comes in, whatever its type (XNS, Pup, or
//! anything else the emulated software speaks); the emulated controller
//! keeps those addressed to it, as on a real network.  Frames are sent as
//! the machine built them, its own address as their source.
//!
//! Receiving and sending use two handles on the adapter, so neither waits
//! on the other: a thread reads one and hands frames to the machine; the
//! machine writes the other.

use super::PacketLink;
use libloading::Library;
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const ERRBUF_SIZE: usize = 256;
const DLT_EN10MB: c_int = 1;
const PCAP_IF_LOOPBACK: c_uint = 1;
/// How long a read waits before the reader checks whether it should stop.
const READ_TIMEOUT_MS: c_int = 20;
const SNAPLEN: c_int = 65535;
/// The shortest Ethernet frame without its FCS.
const MIN_FRAME: usize = 60;

type Pcap = c_void;

#[repr(C)]
struct PcapIf {
    next: *mut PcapIf,
    name: *mut c_char,
    description: *mut c_char,
    addresses: *mut c_void,
    flags: c_uint,
}

#[repr(C)]
struct Timeval {
    sec: c_long,
    usec: c_long,
}

#[repr(C)]
struct PktHdr {
    ts: Timeval,
    caplen: u32,
    len: u32,
}

struct Api {
    _lib: Library,
    findalldevs: unsafe extern "C" fn(*mut *mut PcapIf, *mut c_char) -> c_int,
    freealldevs: unsafe extern "C" fn(*mut PcapIf),
    create: unsafe extern "C" fn(*const c_char, *mut c_char) -> *mut Pcap,
    set_snaplen: unsafe extern "C" fn(*mut Pcap, c_int) -> c_int,
    set_promisc: unsafe extern "C" fn(*mut Pcap, c_int) -> c_int,
    set_timeout: unsafe extern "C" fn(*mut Pcap, c_int) -> c_int,
    set_immediate_mode: Option<unsafe extern "C" fn(*mut Pcap, c_int) -> c_int>,
    activate: unsafe extern "C" fn(*mut Pcap) -> c_int,
    datalink: unsafe extern "C" fn(*mut Pcap) -> c_int,
    next_ex: unsafe extern "C" fn(*mut Pcap, *mut *mut PktHdr, *mut *const u8) -> c_int,
    sendpacket: unsafe extern "C" fn(*mut Pcap, *const u8, c_int) -> c_int,
    geterr: unsafe extern "C" fn(*mut Pcap) -> *mut c_char,
    close: unsafe extern "C" fn(*mut Pcap),
}

/// Where the library is looked for, in order.
fn candidates() -> Vec<String> {
    if cfg!(windows) {
        // Npcap installs into System32\Npcap, outside the search path,
        // unless its WinPcap-compatible mode put a copy in System32.
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        vec![format!(r"{root}\System32\Npcap\wpcap.dll"), "wpcap.dll".into()]
    } else if cfg!(target_os = "macos") {
        vec!["libpcap.A.dylib".into(), "/usr/lib/libpcap.A.dylib".into(), "libpcap.dylib".into()]
    } else {
        vec!["libpcap.so.1".into(), "libpcap.so.0.8".into(), "libpcap.so".into()]
    }
}

#[cfg(windows)]
unsafe fn load(name: &str) -> Result<Library, libloading::Error> {
    // wpcap.dll finds Packet.dll beside it only when loaded this way.
    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;
    if name.contains('\\') {
        libloading::os::windows::Library::load_with_flags(name, LOAD_WITH_ALTERED_SEARCH_PATH).map(Into::into)
    } else {
        Library::new(name)
    }
}

#[cfg(not(windows))]
unsafe fn load(name: &str) -> Result<Library, libloading::Error> {
    Library::new(name)
}

impl Api {
    fn load() -> Result<Api, String> {
        let mut last = String::new();
        for name in candidates() {
            match unsafe { load(&name) } {
                Ok(lib) => return unsafe { Api::bind(lib) }.map_err(|e| format!("{name}: {e}")),
                Err(e) => last = e.to_string(),
            }
        }
        Err(if cfg!(windows) {
            format!("Npcap is not installed ({last})")
        } else {
            format!("libpcap is not installed ({last})")
        })
    }

    unsafe fn bind(lib: Library) -> Result<Api, libloading::Error> {
        macro_rules! sym {
            ($name:literal) => {
                *lib.get(concat!($name, "\0").as_bytes())?
            };
        }
        macro_rules! opt {
            ($name:literal) => {
                lib.get(concat!($name, "\0").as_bytes()).ok().map(|s| *s)
            };
        }
        Ok(Api {
            findalldevs: sym!("pcap_findalldevs"),
            freealldevs: sym!("pcap_freealldevs"),
            create: sym!("pcap_create"),
            set_snaplen: sym!("pcap_set_snaplen"),
            set_promisc: sym!("pcap_set_promisc"),
            set_timeout: sym!("pcap_set_timeout"),
            set_immediate_mode: opt!("pcap_set_immediate_mode"),
            activate: sym!("pcap_activate"),
            datalink: sym!("pcap_datalink"),
            next_ex: sym!("pcap_next_ex"),
            sendpacket: sym!("pcap_sendpacket"),
            geterr: sym!("pcap_geterr"),
            close: sym!("pcap_close"),
            _lib: lib,
        })
    }
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(Api::load).as_ref().map_err(Clone::clone)
}

/// Whether the pcap library can be loaded on this host.
pub fn available() -> Result<(), String> {
    api().map(|_| ())
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

fn errbuf_text(buf: &[c_char]) -> String {
    unsafe { cstr(buf.as_ptr()) }
}

/// A host network adapter pcap can open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The name pcap opens it by (`eth0`, `en0`, `\Device\NPF_{...}`).
    pub name: String,
    /// The adapter's description, where pcap has one (always on Windows).
    pub description: String,
}

impl Device {
    /// How the adapter is shown: its description, if any, with its name.
    pub fn label(&self) -> String {
        if self.description.is_empty() {
            self.name.clone()
        } else if cfg!(windows) {
            self.description.clone()
        } else {
            format!("{} ({})", self.name, self.description)
        }
    }
}

/// Names of Linux capture devices that are not Ethernet adapters.
fn pseudo_device(name: &str) -> bool {
    name == "any" || ["nflog", "nfqueue", "dbus", "bluetooth", "usbmon", "dpdk"].iter().any(|p| name.starts_with(p))
}

/// The adapters a machine can be attached to, loopback left out.
pub fn devices() -> Result<Vec<Device>, String> {
    let api = api()?;
    let mut err = [0 as c_char; ERRBUF_SIZE];
    let mut list: *mut PcapIf = std::ptr::null_mut();
    if unsafe { (api.findalldevs)(&mut list, err.as_mut_ptr()) } != 0 {
        return Err(errbuf_text(&err));
    }
    let mut out = Vec::new();
    let mut p = list;
    while !p.is_null() {
        let d = unsafe { &*p };
        let name = unsafe { cstr(d.name) };
        if d.flags & PCAP_IF_LOOPBACK == 0 && !pseudo_device(&name) {
            out.push(Device { name, description: unsafe { cstr(d.description) } });
        }
        p = d.next;
    }
    if !list.is_null() {
        unsafe { (api.freealldevs)(list) };
    }
    Ok(out)
}

/// An open, activated capture handle.
struct Handle(*mut Pcap);

// The handle is used by one thread at a time: the reader owns one, the
// link (moved with its machine) the other.
unsafe impl Send for Handle {}

impl Handle {
    fn open(api: &Api, device: &str) -> Result<Handle, String> {
        let name = CString::new(device).map_err(|_| "bad device name".to_string())?;
        let mut err = [0 as c_char; ERRBUF_SIZE];
        let p = unsafe { (api.create)(name.as_ptr(), err.as_mut_ptr()) };
        if p.is_null() {
            return Err(errbuf_text(&err));
        }
        let h = Handle(p);
        unsafe {
            (api.set_snaplen)(p, SNAPLEN);
            (api.set_promisc)(p, 1);
            (api.set_timeout)(p, READ_TIMEOUT_MS);
            if let Some(f) = api.set_immediate_mode {
                f(p, 1);
            }
            let r = (api.activate)(p);
            if r < 0 {
                let e = cstr((api.geterr)(p));
                return Err(if e.is_empty() { activate_error(r) } else { e });
            }
            if (api.datalink)(p) != DLT_EN10MB {
                return Err("not an Ethernet adapter".into());
            }
        }
        Ok(h)
    }
}

/// Text for pcap_activate's error codes, for when pcap gives none.
fn activate_error(r: c_int) -> String {
    match r {
        -8 => "permission denied".into(),
        -9 => "the adapter is down".into(),
        -5 => "no such device".into(),
        _ => format!("pcap_activate failed ({r})"),
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if let Ok(api) = api() {
            unsafe { (api.close)(self.0) };
        }
    }
}

/// The adapter while it is open: a handle to send on, and a thread
/// reading the other handle.  Dropping it stops the reader.
struct Adapter {
    tx: Handle,
    frames: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl Adapter {
    fn open(device: &str, local: [u8; 6]) -> Result<Adapter, String> {
        let api = api()?;
        if device.is_empty() {
            return Err("no adapter chosen".into());
        }
        let reader = Handle::open(api, device)?;
        let tx = Handle::open(api, device)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (send, frames) = channel();
        let halt = stop.clone();
        thread::Builder::new()
            .name("pcap".into())
            .spawn(move || {
                let reader = reader;
                while !halt.load(Ordering::Relaxed) {
                    let mut hdr: *mut PktHdr = std::ptr::null_mut();
                    let mut data: *const u8 = std::ptr::null();
                    match unsafe { (api.next_ex)(reader.0, &mut hdr, &mut data) } {
                        1 => {
                            let n = unsafe { (*hdr).caplen } as usize;
                            let frame = unsafe { std::slice::from_raw_parts(data, n) };
                            // Our own frames, as some platforms hand back what was sent.
                            if n < 14 || frame[6..12] == local {
                                continue;
                            }
                            if send.send(frame.to_vec()).is_err() {
                                return;
                            }
                        }
                        0 => {}
                        _ => {
                            if !halt.load(Ordering::Relaxed) {
                                eprintln!("dunnock: pcap read failed: {}", unsafe { cstr((api.geterr)(reader.0)) });
                            }
                            return;
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Adapter { tx, frames, stop })
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        // The reader sees this at its next read timeout and closes its handle.
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A machine's Ethernet on a host adapter.  An adapter that goes away
/// (unplugged, brought down) is opened again when it is back.
pub struct PcapLink {
    device: String,
    local: [u8; 6],
    adapter: Option<Adapter>,
    retry_at: Instant,
}

impl PcapLink {
    const RETRY: Duration = Duration::from_secs(2);

    pub fn open(device: &str, local: [u8; 6]) -> Result<PcapLink, String> {
        let adapter = Adapter::open(device, local)?;
        Ok(PcapLink { device: device.to_string(), local, adapter: Some(adapter), retry_at: Instant::now() })
    }

    /// The adapter, opened again if it was lost and it is time to try.
    fn adapter(&mut self) -> Option<&Adapter> {
        if self.adapter.is_none() && Instant::now() >= self.retry_at {
            self.retry_at = Instant::now() + Self::RETRY;
            self.adapter = Adapter::open(&self.device, self.local).ok();
        }
        self.adapter.as_ref()
    }
}

impl PacketLink for PcapLink {
    fn send(&mut self, frame: &[u8]) {
        let (Ok(api), Some(adapter)) = (api(), self.adapter()) else { return };
        let mut out = frame.to_vec();
        if out.len() < MIN_FRAME {
            out.resize(MIN_FRAME, 0);
        }
        let n = out.len().min(SNAPLEN as usize);
        unsafe { (api.sendpacket)(adapter.tx.0, out.as_ptr(), n as c_int) };
    }

    fn poll(&mut self) -> Option<Vec<u8>> {
        loop {
            match self.adapter()?.frames.try_recv() {
                Ok(f) if f[0..6] == self.local || f[0] & 1 != 0 => return Some(f),
                Ok(_) => {}
                Err(TryRecvError::Empty) => return None,
                // The reader gave up: the adapter is gone.
                Err(TryRecvError::Disconnected) => {
                    self.adapter = None;
                    self.retry_at = Instant::now() + Self::RETRY;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudo_devices_are_left_out() {
        assert!(pseudo_device("any"));
        assert!(pseudo_device("nflog"));
        assert!(pseudo_device("bluetooth0"));
        assert!(!pseudo_device("eth0"));
        assert!(!pseudo_device("en0"));
    }

    #[test]
    fn labels() {
        let d = Device { name: "eth0".into(), description: String::new() };
        assert_eq!(d.label(), "eth0");
    }

    /// Opening a missing adapter fails cleanly whether or not pcap is here.
    #[test]
    fn missing_adapter() {
        assert!(PcapLink::open("dunnock-no-such-adapter", [0; 6]).is_err());
        assert!(PcapLink::open("", [0; 6]).is_err());
    }
}
