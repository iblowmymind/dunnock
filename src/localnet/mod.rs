//! The local network services as this emulator uses them.
//!
//! The servers (boot, file, name, time, Grapevine, Clearinghouse) live in
//! Drongo (`crates/drongo`, a submodule), which is being rebuilt to run
//! from a services prefix.  Until Dunnock runs them from there, Local
//! network services is a stub: a machine set to it is on a quiet Ethernet
//! (see [`WAITING_FOR_DRONGO`]).  Its settings are kept, and the parts a
//! machine needs to start from disk still work: the boot folder and boot
//! file table of the 3 Mb boot server, and the startup files found in the
//! File server folders.
//!
//! This module holds what ties the services to a machine (which protocols
//! each model speaks, which services its configuration turns on, the
//! boot-file presets for each model, and moving older configurations
//! over), over Drongo's settings model ([`services`], [`store`],
//! [`BootFile`]).

pub use drongo::{services, store, BootFile};
use drongo::PREFIX;

pub mod presets;

use crate::config::{Config, NetInterface};
use crate::machine::Model;
use services::{set_share_rows, share_rows, yes, Capabilities, ShareRow, Services};

/// What the user is told wherever Local network services can be chosen.
pub const WAITING_FOR_DRONGO: &str = "Local network services are moving to Drongo. Until Dunnock runs them from there, \
a machine set to them finds no file, name, time or 10 Mb boot servers on its Ethernet. \
The settings here are kept, and the boot folder, boot files and startup files still work.";

/// Which local service protocols a machine model speaks.
pub const fn capabilities(model: Model) -> Capabilities {
    match model {
        Model::Alto => Capabilities {
            pup_boot: true,
            xns_boot: false,
            pup_ftp: true,
            xns_file: false,
            pup_time: true,
            xns_time: false,
            pup_grapevine: true,
            xns_clearinghouse: false,
        },
        Model::Dolphin | Model::Dorado => Capabilities {
            pup_boot: true,
            xns_boot: false,
            pup_ftp: true,
            xns_file: false,
            pup_time: true,
            xns_time: true,
            pup_grapevine: true,
            xns_clearinghouse: false,
        },
        Model::Dandelion => Capabilities {
            pup_boot: true,
            xns_boot: true,
            pup_ftp: true,
            xns_file: true,
            pup_time: true,
            xns_time: true,
            pup_grapevine: true,
            xns_clearinghouse: true,
        },
        Model::Daybreak | Model::Duke | Model::ViewBoard(_) => Capabilities {
            pup_boot: false,
            xns_boot: true,
            pup_ftp: false,
            xns_file: true,
            pup_time: false,
            xns_time: true,
            pup_grapevine: false,
            xns_clearinghouse: true,
        },
    }
}

/// What `cfg`'s machine sees: nothing unless its Ethernet is set to Local
/// network services; then the services it has turned on that its model
/// can use, with its boot files.
pub fn services_for(cfg: &Config) -> Services {
    if cfg.net_interface != NetInterface::Local {
        return Services::default();
    }
    let mut services = Services::from_options(&cfg.options).limited_to(capabilities(cfg.model));
    services.boot_files = presets::boot_rows(cfg).iter().filter_map(|r| BootFile::parse(r)).collect();
    services
}

/// Move the Pup servers of a configuration from before the local network
/// services (`<machine>.boot_server`, `<machine>.file_server` and its
/// folders) to its `[localnet]` section.  Returns whether anything moved.
pub fn migrate(cfg: &mut Config) -> bool {
    let mut moved = false;
    for m in ["dolphin", "dorado", "alto"] {
        let get = |k: &str| cfg.options.get(&format!("{m}.{k}")).cloned();
        let boot = get("boot_server");
        let ftp = get("file_server");
        let rows = crate::machine::dolphin::ether3::legacy_share_rows(&cfg.options, m);
        if boot.is_none() && ftp.is_none() && rows.is_empty() {
            continue;
        }
        moved = true;
        let boot_on = yes(boot.as_ref());
        let ftp_on = match &ftp {
            Some(v) => yes(Some(v)),
            None => !rows.is_empty(),
        };
        let o = &mut cfg.options;
        if boot_on {
            o.insert(format!("{PREFIX}.pup_boot"), "true".into());
        }
        let mut have = share_rows(o);
        for (name, dir) in &rows {
            if !have.iter().any(|r| r.dir.trim() == dir.trim() && r.name.trim() == name.trim()) {
                have.push(ShareRow { on: true, server: String::new(), name: name.clone(), dir: dir.clone() });
            }
        }
        set_share_rows(o, &have);
        if ftp_on {
            o.insert(format!("{PREFIX}.file_server"), "true".into());
        }
        let head = format!("{m}.");
        o.retain(|k, _| {
            !(k.starts_with(&head) && {
                let r = &k[head.len()..];
                r == "boot_server" || r == "file_server" || r == "file_server_dir" || r.starts_with("file_share.")
            })
        });
        if (boot_on || ftp_on) && cfg.net_interface == NetInterface::None {
            cfg.net_interface = NetInterface::Local;
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::dolphin::ether3::{BootServer, Ether3Node};
    use drongo::{gv::POLL, make_pup, Pup, PupAddr};

    fn request(socket: u32, ptype: u8, data: Vec<u8>) -> Vec<u16> {
        let p = Pup {
            ptype, id: 42, data,
            dst: PupAddr { net: 1, host: 1, socket },
            src: PupAddr { net: 1, host: 0o105, socket: 0o777 },
        };
        let mut frame = vec![0x0145, 0o1000];
        frame.extend(make_pup(&p).chunks(2).map(|w| u16::from_be_bytes([w[0], *w.get(1).unwrap_or(&0)])));
        frame
    }

    #[test]
    fn three_megabit_machines_hear_no_grapevine_until_drongo_runs_it() {
        for model in [Model::Alto, Model::Dolphin, Model::Dorado] {
            let mut cfg = Config { model, net_interface: NetInterface::Local, ..Config::default() };
            cfg.options.insert("localnet.grapevine".into(), "true".into());
            cfg.options.insert("localnet.pup_time".into(), "true".into());
            let mut server = BootServer::for_machine(&cfg, Default::default());
            server.receive(&request(4, 0o220, b"GrapevineRServer".to_vec()), 0);
            server.receive(&request(POLL, 1, vec![1, 2, 3]), 0);
            assert!(server.poll(5_000_000).is_none(), "{model:?}");
        }
    }

    #[test]
    fn ten_megabit_machines_on_local_network_services_are_on_a_quiet_ethernet() {
        let mut cfg = Config { model: Model::Daybreak, net_interface: NetInterface::Local, ..Config::default() };
        cfg.options.insert("localnet.xns_boot".into(), "true".into());
        cfg.options.insert("localnet.xns_time".into(), "true".into());
        let mut link = crate::host::net::link_for(&cfg, [0, 0, 0xaa, 0, 0, 1]);
        let mut broadcast = vec![0xff; 6];
        broadcast.extend([0, 0, 0xaa, 0, 0, 1, 0x06, 0x00]);
        broadcast.resize(60, 0);
        link.send(&broadcast);
        assert!(link.poll().is_none());
    }

    #[test]
    fn a_machine_sees_services_only_on_local_network_services() {
        let mut cfg = Config::default();
        cfg.options.insert("localnet.pup_boot".into(), "true".into());
        assert!(!services_for(&cfg).any());
        cfg.net_interface = NetInterface::Local;
        assert!(services_for(&cfg).pup_boot);
    }

    #[test]
    fn migration() {
        let mut cfg = Config::default();
        cfg.options.insert("dorado.boot_server".into(), "true".into());
        cfg.options.insert("dorado.file_share.1.name".into(), "LISP".into());
        cfg.options.insert("dorado.file_share.1.dir".into(), "/x".into());
        assert!(migrate(&mut cfg));
        assert_eq!(cfg.net_interface, NetInterface::Local);
        assert!(!cfg.options.keys().any(|k| k.starts_with("dorado.")));
        let s = services_for(&cfg);
        assert!(s.pup_boot && s.file_server && s.shares.len() == 1 && s.shares[0].volume == "LISP");
    }

    #[test]
    fn capabilities_and_service_enable_toggles() {
        let alto = capabilities(Model::Alto);
        assert!(alto.pup_boot && !alto.xns_boot && alto.pup_ftp && !alto.xns_file && alto.pup_time && !alto.xns_time && alto.pup_grapevine && !alto.xns_clearinghouse);

        let dorado = capabilities(Model::Dorado);
        assert!(dorado.pup_boot && !dorado.xns_boot && dorado.pup_time && dorado.xns_time && !dorado.xns_file);

        let dlion = capabilities(Model::Dandelion);
        assert!(dlion.pup_boot && dlion.xns_boot && dlion.pup_ftp && dlion.xns_file && dlion.pup_time && dlion.xns_time && dlion.pup_grapevine && dlion.xns_clearinghouse);

        let daybreak = capabilities(Model::Daybreak);
        assert!(!daybreak.pup_boot && daybreak.xns_boot && !daybreak.pup_ftp && daybreak.xns_file && !daybreak.pup_time && daybreak.xns_time && !daybreak.pup_grapevine && daybreak.xns_clearinghouse);

        // Capability filtering in Services::for_machine
        let mut cfg = Config { model: Model::Daybreak, net_interface: NetInterface::Local, ..Default::default() };
        cfg.options.insert("localnet.pup_boot".into(), "true".into());
        cfg.options.insert("localnet.xns_boot".into(), "true".into());
        cfg.options.insert("localnet.file_server".into(), "true".into());
        cfg.options.insert("localnet.grapevine".into(), "true".into());
        let s = services_for(&cfg);
        assert!(!s.pup_boot && s.xns_boot && !s.file_server && !s.grapevine && !s.pup_time && s.xns_time);

        // Top-level enable toggles gate protocol flags without erasing them.
        cfg.options.insert("localnet.boot_enabled".into(), "false".into());
        cfg.options.insert("localnet.time_enabled".into(), "false".into());
        let s = services_for(&cfg);
        assert!(!s.xns_boot && !s.xns_time && !s.any());
    }
}
