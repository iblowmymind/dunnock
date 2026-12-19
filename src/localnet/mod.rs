//! The local network services as this emulator uses them.
//!
//! The servers (boot, file, name, time, Grapevine, Clearinghouse, print)
//! are Drongo's (`crates/drongo`, a submodule), run from a services prefix
//! ([`run`]): a machine set to Local network services is on the network
//! of the Drongo server on its prefix.  Beside them, a 3 Mb machine's own
//! Pup boot server serves its boot folder and boot file table, and the
//! startup files a machine needs are found in the File server folders.
//!
//! This module holds what ties the services to a machine (which protocols
//! each model speaks, which services its configuration turns on, the
//! boot-file presets for each model, and moving older configurations
//! over), over Drongo's settings model ([`services`], [`store`],
//! [`BootFile`]).

pub use drongo::{services, store, BootFile};
use drongo::PREFIX;

pub mod presets;
pub mod run;

use crate::config::{Config, NetInterface};
use crate::machine::Model;
use services::{set_share_rows, share_rows, yes, Capabilities, ShareRow, Services};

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
    use drongo::{make_pup, parse_pup, Pup, PupAddr};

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
    fn three_megabit_machines_find_their_prefixs_name_server() {
        for model in [Model::Alto, Model::Dolphin, Model::Dorado] {
            let prefix = run::test_prefix(&format!("{model:?}"));
            let mut cfg = Config { model, net_interface: NetInterface::Local, ..Config::default() };
            cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
            let mut server = BootServer::for_machine(&cfg, Default::default());
            let lookup = request(4, 0o220, b"GrapevineRServer".to_vec());
            let mut now = 0;
            let reply = (0..500).find_map(|_| {
                server.receive(&lookup, now);
                now += 10_000_000;
                std::thread::sleep(std::time::Duration::from_millis(10));
                server.poll(now)
            });
            let reply = reply.unwrap_or_else(|| panic!("{model:?}: no answer from the prefix's server"));
            let bytes: Vec<_> = reply[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
            assert_eq!(parse_pup(&bytes).unwrap().ptype, 0o221, "{model:?}");
        }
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
