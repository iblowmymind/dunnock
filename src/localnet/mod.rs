//! The local network services as this emulator uses them.
//!
//! The servers (boot, file, name, time, Grapevine, Clearinghouse, print)
//! are Drongo's (`crates/drongo`, a submodule), run from a services prefix
//! that holds all of their settings ([`run`]): a machine set to Local
//! network services is on the network of the Drongo server on its
//! prefix, managed in the Drongo Manager bundled with Dunnock.  The files a
//! machine reads at power-on come from the prefix's file drawers too
//! ([`startup`]).  [`presets`] is the catalogue of boot files and PARC
//! volumes each machine's instructions name.

#[cfg(not(target_family = "wasm"))]
pub use drongo::{services, store, BootFile};

#[cfg(not(target_family = "wasm"))]
pub mod presets;
#[cfg(not(target_family = "wasm"))]
pub mod run;
pub mod startup;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, NetInterface};
    use crate::machine::dolphin::ether3::node_for;
    use crate::machine::Model;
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
            let mut server = node_for(&cfg);
            let lookup = request(4, 0o220, b"GrapevineRServer".to_vec());
            let mut now = 0;
            let reply = run::until(|| {
                server.receive(&lookup, now);
                now += 10_000_000;
                server.poll(now).filter(|f| f.get(1) == Some(&0o1000))
            });
            let reply = reply.unwrap_or_else(|| panic!("{model:?}: no answer from the prefix's server"));
            let bytes: Vec<_> = reply[2..].iter().flat_map(|w| w.to_be_bytes()).collect();
            assert_eq!(parse_pup(&bytes).unwrap().ptype, 0o221, "{model:?}");
        }
    }
}
