//! What the manager's overview says about a machine: its System, Storage
//! and Peripherals cards, as rows of a label and a value.

use super::session;
use crate::config::{Config, NetInterface};
use crate::machine::{self, Model, SerialPorts};
use std::path::Path;

type Rows = Vec<(String, String)>;

/// What the overview shows: only what can be configured, as Settings names
/// it; nothing that is fixed in the hardware.
pub(super) fn system_rows(c: &Config) -> Rows {
    let mut r: Rows = Vec::new();
    match c.model {
        Model::Dandelion => {
            r.push(("Memory".into(), format!("{} KW", c.memory_kw)));
        }
        Model::ViewBoard(variant) => {
            let d = crate::machine::viewboard::display_for(variant, c);
            let (w, h) = d.size();
            r.push(("Display".into(), format!("{w} × {h}")));
        }
        Model::Dolphin => {
            let o = |k: &str, d: &str| c.options.get(&format!("dolphin.{k}")).cloned().unwrap_or_else(|| d.to_string());
            let boards: usize = o("storage_boards", "6").parse().unwrap_or(6);
            let kw: usize = o("storage_card_kwords", "96").parse().unwrap_or(96);
            r.push(("Memory".into(), format!("{} KW", boards * kw)));
            r.push(("Crystal".into(), format!("{} MHz", o("crystal_mhz", "40"))));
            if o("colour", "false") == "true" {
                r.push(("Colour display".into(), "CDC, 640 × 481".into()));
            }
        }
        Model::Dorado => {
            let mw = c.options.get("dorado.memory_mw").cloned().unwrap_or_else(|| "1".into());
            r.push(("Memory".into(), format!("{mw} MW")));
            if c.options.get("dorado.dispm").map(String::as_str) == Some("true") {
                r.push(("Colour display".into(), "DispM, 525-line monitor".into()));
            }
        }
        Model::Alto => {
            let system = machine::alto::SystemType::from_config(c);
            r.push(("Hardware".into(), system.label().into()));
            r.push(("Memory".into(), format!("{} KW", 64 * system.memory_banks(c))));
        }
        Model::X860 => r.push(("Screen".into(), machine::x860::Page::from_config(c).label().into())),
        Model::Daybreak | Model::Duke => {
            use crate::machine::daybreak::sysconfig;
            // The 6085-2's memory is fixed (DCM-2 with 4 MB).
            if c.model == Model::Daybreak {
                let mem = sysconfig::memory_key(c.daybreak.field(sysconfig::field_by_key("memory"))).unwrap_or("?");
                r.push(("Memory".into(), format!("{mem} MB")));
            }
            let opt = c.daybreak.laser_option().label();
            let pc = if c.daybreak.flag(sysconfig::field_by_key("pc_board")) { "PC Emulation, " } else { "" };
            r.push(("Options".into(), format!("{pc}{opt}")));
        }
    }
    if let Some(boot) = c.alternate_boot_label() {
        r.push(("Alternate boot".into(), boot.into()));
    }
    r.push(("Host ID".into(), crate::config::format_host_id(c.host_id)));
    r.push(("Speed".into(), if c.throttle { "100%".into() } else { "Unlimited".into() }));
    r
}

pub(super) fn storage_rows(c: &Config) -> Rows {
    let disk = |p: Option<&Path>| match p {
        Some(p) => {
            let size = std::fs::metadata(p).map(|m| format!(" ({:.1} MB)", m.len() as f64 / 1e6)).unwrap_or_else(|_| " (missing)".into());
            format!("{}{size}", session::file_name(p))
        }
        None => "None".into(),
    };
    let mut r: Rows = Vec::new();
    if c.uses_trident() {
        // The large-disk controller replaces the rigid disk.
        let units: Vec<_> = session::PackDrive::configured(c).into_iter().filter_map(|drive| Some((drive, drive.image(c)?))).collect();
        if units.is_empty() {
            r.push(("Trident".into(), "None".into()));
        }
        for (drive, path) in units {
            r.push((drive.label(), disk(Some(&path))));
        }
    } else if c.model.has_rigid_disk() {
        // The Alto's rigid disk is Diablo drive 0.
        r.push((if c.model == Model::Alto { "Diablo 0" } else { "Rigid" }.into(), disk(c.hard_disk.as_deref())));
    }
    if c.model == Model::Alto {
        for drive in session::PackDrive::configured(c) {
            r.push((drive.label(), disk(drive.image(c).as_deref())));
        }
    }
    for &drive in c.model.floppy_drives() {
        let label = if c.model.floppy_drives().len() > 1 { format!("{} floppy", c.model.floppy_name(drive)) } else { "Floppy".into() };
        r.push((label, disk(c.floppy_in(drive))));
    }
    r
}

pub(super) fn network_rows(c: &Config) -> Rows {
    let mut r: Rows = vec![(
        "Network".into(),
        match c.net_interface {
            NetInterface::None => "Not attached".into(),
            NetInterface::NetHub => format!("NetHub at {}:{}", c.nethub_host, c.nethub_port),
            NetInterface::Local => "Local network services".into(),
            NetInterface::Pcap if c.pcap_device.trim().is_empty() => "Host adapter (none chosen)".into(),
            NetInterface::Pcap => format!("Host adapter {}", c.pcap_device),
        },
    )];
    match c.model.serial_ports() {
        SerialPorts::None => {}
        SerialPorts::BitLine => {
            if c.rs232 != "none" {
                r.push(("Serial".into(), format!("{} at {} baud", c.rs232, c.line_baud)));
            }
            match c.option("alto.utilout") {
                Some("hytype") => r.push(("Printer".into(), "Diablo HyType".into())),
                Some("versatec") => r.push(("Printer".into(), "Versatec printer/plotter".into())),
                _ => {}
            }
        }
        SerialPorts::PortAndPrinter => {
            if c.rs232 != "none" {
                r.push(("Serial".into(), c.rs232.clone()));
            }
            if c.dce != "none" {
                r.push(("Printer".into(), c.dce.clone()));
            }
        }
    }
    r
}
