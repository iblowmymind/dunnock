//! A machine's local network services.
//!
//! Each machine sets up its own services, kept in its configuration's
//! `[localnet]` section, and sees them when its Ethernet is set to Local
//! network services.  Turning a service on gives it to that machine.
//!
//! ```text
//! [localnet]
//! pup_boot = true            Pup boot server (Alto, Dolphin, Dorado; EFTP)
//! xns_boot = true            XNS boot server (8010, 6085)
//! boot_file.1 = xns AA000001 [Cyan]<Cedar6.1>Top>CedarEtherInitialDLion.db
//! file_server = true         Pup FTP and LookupFile
//! file_share.1.on = true
//! file_share.1.server = Cyan
//! file_share.1.name = Cedar6.1
//! file_share.1.dir = /archive/cedar6.1
//! grapevine = true
//! account.1.on = true
//! account.1.user = CedarUser.pa
//! account.1.password = cedar
//! time_offset = -40y       Time server offset from host local time
//! client_name = Workstation
//! ```

use super::{BootFile, PREFIX};
use crate::config::{ClockOffset, Config, NetInterface};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A configuration's `section.key` settings (`Config::options`).
pub type Options = BTreeMap<String, String>;

fn yes(v: Option<&String>) -> bool {
    v.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "on" | "yes" | "1"))
}

pub fn flag(m: &Options, k: &str) -> bool {
    yes(m.get(&format!("{PREFIX}.{k}")))
}

pub fn flag_default(m: &Options, k: &str, default: bool) -> bool {
    match m.get(&format!("{PREFIX}.{k}")) {
        Some(v) => yes(Some(v)),
        None => default,
    }
}

pub fn boot_enabled(m: &Options) -> bool {
    flag_default(m, "boot_enabled", flag(m, "pup_boot") || flag(m, "xns_boot"))
}

pub fn file_enabled(m: &Options) -> bool {
    flag_default(m, "file_enabled", flag(m, "file_server"))
}

pub fn time_enabled(m: &Options) -> bool {
    flag_default(m, "time_enabled", flag_default(m, "pup_time", true) || flag_default(m, "xns_time", true))
}

pub fn auth_enabled(m: &Options) -> bool {
    flag_default(m, "auth_enabled", flag(m, "grapevine"))
}

/// Which local service protocols a machine model supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub pup_boot: bool,
    pub xns_boot: bool,
    pub pup_ftp: bool,
    pub xns_file: bool,
    pub pup_time: bool,
    pub xns_time: bool,
    pub pup_grapevine: bool,
    pub xns_clearinghouse: bool,
}

impl Capabilities {
    pub const fn for_model(model: crate::machine::Model) -> Self {
        use crate::machine::Model;
        match model {
            Model::Alto => Self {
                pup_boot: true,
                xns_boot: false,
                pup_ftp: true,
                xns_file: false,
                pup_time: true,
                xns_time: false,
                pup_grapevine: true,
                xns_clearinghouse: false,
            },
            Model::Dolphin | Model::Dorado => Self {
                pup_boot: true,
                xns_boot: false,
                pup_ftp: true,
                xns_file: false,
                pup_time: true,
                xns_time: true,
                pup_grapevine: true,
                xns_clearinghouse: false,
            },
            Model::Dandelion => Self {
                pup_boot: true,
                xns_boot: true,
                pup_ftp: true,
                xns_file: true,
                pup_time: true,
                xns_time: true,
                pup_grapevine: true,
                xns_clearinghouse: true,
            },
            Model::Daybreak | Model::Duke | Model::ViewBoard1 | Model::ViewBoard2 | Model::ViewBoard3 => Self {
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

    pub const fn has_boot(self) -> bool { self.pup_boot || self.xns_boot }
    pub const fn has_file(self) -> bool { self.pup_ftp || self.xns_file }
    pub const fn has_time(self) -> bool { self.pup_time || self.xns_time }
    pub const fn has_auth(self) -> bool { self.pup_grapevine || self.xns_clearinghouse }
    pub const fn has_pup(self) -> bool { self.pup_boot || self.pup_ftp || self.pup_time || self.pup_grapevine }
}

/// One row of the shared folders table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShareRow {
    pub on: bool,
    pub server: String,
    pub name: String,
    pub dir: String,
}

impl ShareRow {
    /// `Server:Volume`, which two rows must not share.
    pub fn key(&self) -> String {
        let vol = if self.name.trim().is_empty() {
            super::store::Share::default_name(std::path::Path::new(self.dir.trim()))
        } else {
            self.name.trim().to_string()
        };
        format!("{}:{}", self.server.trim(), vol)
    }
}

/// The table as stored, rows with empty fields included.
pub fn share_rows(m: &Options) -> Vec<ShareRow> {
    let mut rows = Vec::new();
    for n in 1.. {
        let g = |f: &str| m.get(&format!("{PREFIX}.file_share.{n}.{f}")).cloned();
        let (name, dir, server, on) = (g("name"), g("dir"), g("server"), g("on"));
        if name.is_none() && dir.is_none() && server.is_none() {
            break;
        }
        rows.push(ShareRow {
            on: on.as_ref().is_none_or(|v| yes(Some(v))),
            server: server.unwrap_or_default(),
            name: name.unwrap_or_default(),
            dir: dir.unwrap_or_default(),
        });
    }
    rows
}

pub fn set_share_rows(m: &mut Options, rows: &[ShareRow]) {
    let head = format!("{PREFIX}.file_share.");
    m.retain(|k, _| !k.starts_with(&head));
    for (n, r) in rows.iter().enumerate() {
        let n = n + 1;
        m.insert(format!("{head}{n}.on"), r.on.to_string());
        m.insert(format!("{head}{n}.server"), r.server.clone());
        m.insert(format!("{head}{n}.name"), r.name.clone());
        m.insert(format!("{head}{n}.dir"), r.dir.clone());
    }
}

/// One registration in the machine's Grapevine table.
#[derive(Clone, Default, PartialEq)]
pub struct Account {
    pub on: bool,
    pub user: String,
    pub password: String,
}

pub fn accounts(m: &Options) -> Vec<Account> {
    let mut rows = Vec::new();
    for n in 1.. {
        let get = |field: &str| m.get(&format!("{PREFIX}.account.{n}.{field}"));
        let (user, password, on) = (get("user"), get("password"), get("on"));
        if user.is_none() && password.is_none() && on.is_none() {
            break;
        }
        rows.push(Account {
            on: on.is_none() || yes(on),
            user: user.cloned().unwrap_or_default(),
            password: password.cloned().unwrap_or_default(),
        });
    }
    // Existing profiles have a single, unnumbered registration.
    if rows.is_empty() {
        let user = m.get("localnet.user");
        let password = m.get("localnet.password");
        if user.is_some() || password.is_some() {
            rows.push(Account {
                on: true,
                user: user.cloned().unwrap_or_default(),
                password: password.cloned().unwrap_or_default(),
            });
        }
    }
    rows
}

pub fn set_accounts(m: &mut Options, rows: &[Account]) {
    let head = format!("{PREFIX}.account.");
    m.retain(|k, _| !k.starts_with(&head));
    m.remove("localnet.user");
    m.remove("localnet.password");
    for (index, row) in rows.iter().enumerate() {
        let n = index + 1;
        m.insert(format!("{head}{n}.on"), row.on.to_string());
        m.insert(format!("{head}{n}.user"), row.user.clone());
        m.insert(format!("{head}{n}.password"), row.password.clone());
    }
}

/// Explicit rows in their configured order.
pub fn custom_boot_rows(m: &Options) -> Vec<String> {
    let mut rows = Vec::new();
    for n in 1.. {
        match m.get(&format!("{PREFIX}.boot_file.{n}")) {
            Some(v) => rows.push(v.clone()),
            None => break,
        }
    }
    rows
}

pub fn set_boot_rows(m: &mut Options, rows: &[String]) {
    let head = format!("{PREFIX}.boot_file.");
    m.retain(|k, _| !k.starts_with(&head));
    for (n, r) in rows.iter().enumerate() {
        m.insert(format!("{head}{}", n + 1), r.clone());
    }
    m.insert(format!("{PREFIX}.boot_files_set"), "true".into());
}

/// The services a machine sees.
#[derive(Clone, Default)]
pub struct Services {
    pub pup_boot: bool,
    pub xns_boot: bool,
    pub boot_files: Vec<BootFile>,
    pub file_server: bool,
    pub shares: Vec<super::store::Share>,
    pub pup_time: bool,
    pub xns_time: bool,
    /// The Time server clock's signed offset from host local time.
    pub time_offset: ClockOffset,
    pub grapevine: bool,
    pub accounts: Vec<Account>,
    pub client_name: String,
}

impl Services {
    /// What `cfg`'s machine sees: nothing unless its Ethernet is set to
    /// Local network services; then the services it has turned on.
    pub fn for_machine(cfg: &Config) -> Services {
        if cfg.net_interface != NetInterface::Local {
            return Services::default();
        }
        let caps = Capabilities::for_model(cfg.model);
        let mut services = Services::from_options(&cfg.options);
        services.pup_boot &= caps.pup_boot;
        services.xns_boot &= caps.xns_boot;
        services.file_server &= caps.pup_ftp;
        services.pup_time &= caps.pup_time;
        services.xns_time &= caps.xns_time;
        services.grapevine &= caps.pup_grapevine;
        services.boot_files = super::presets::boot_rows(cfg).iter().filter_map(|r| BootFile::parse(r)).collect();
        services
    }

    pub fn from_options(o: &Options) -> Services {
        let shares: Vec<_> = share_rows(o)
            .into_iter()
            .filter(|r| r.on && !r.dir.trim().is_empty())
            .map(|r| {
                let dir = PathBuf::from(r.dir.trim());
                let volume = super::store::Share::volume_name(&r.name, &dir);
                super::store::Share { server: r.server.trim().to_string(), volume, dir }
            })
            .collect();
        let get = |k: &str| o.get(&format!("{PREFIX}.{k}")).cloned().unwrap_or_default();
        let boot_on = boot_enabled(o);
        let file_on = file_enabled(o);
        let time_on = time_enabled(o);
        let auth_on = auth_enabled(o);
        Services {
            pup_boot: boot_on && flag(o, "pup_boot"),
            xns_boot: boot_on && flag(o, "xns_boot"),
            boot_files: custom_boot_rows(o).iter().filter_map(|r| BootFile::parse(r)).collect(),
            file_server: file_on && flag(o, "file_server"),
            shares,
            pup_time: time_on && flag_default(o, "pup_time", true),
            xns_time: time_on && flag_default(o, "xns_time", true),
            time_offset: o.get("localnet.time_offset").and_then(|v| ClockOffset::parse(v)).unwrap_or_default(),
            grapevine: auth_on && flag(o, "grapevine"),
            accounts: accounts(o),
            client_name: Some(get("client_name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Workstation".into()),
        }
    }

    pub fn any(&self) -> bool {
        self.pup_boot || self.xns_boot || self.file_server || self.pup_time || self.xns_time || self.grapevine
    }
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

    #[test]
    fn services() {
        let mut o = Options::new();
        o.insert("localnet.file_server".into(), "true".into());
        o.insert("localnet.pup_boot".into(), "true".into());
        o.insert("localnet.time_offset".into(), "-40y+2d-3h".into());
        set_share_rows(
            &mut o,
            &[
                ShareRow { on: true, server: "Cyan".into(), name: "Cedar6.1".into(), dir: "/a".into() },
                ShareRow { on: false, server: "Ivy".into(), name: "CedarUser".into(), dir: "/b".into() },
                ShareRow { on: true, server: "".into(), name: "".into(), dir: "/c/Lisp".into() },
            ],
        );
        let s = Services::from_options(&o);
        assert!(s.pup_boot && !s.xns_boot && s.file_server && !s.grapevine);
        assert_eq!(s.time_offset, ClockOffset { years: -40, days: 2, hours: -3, ..ClockOffset::default() });
        assert_eq!(s.shares.iter().map(|s| (s.server.as_str(), s.volume.as_str())).collect::<Vec<_>>(), [("Cyan", "Cedar6.1"), ("", "Lisp")]);
        let mut cfg = Config::default();
        cfg.options = o;
        assert!(!Services::for_machine(&cfg).any());
        cfg.net_interface = NetInterface::Local;
        assert!(Services::for_machine(&cfg).pup_boot);
    }

    #[test]
    fn editing_legacy_registration_preserves_rows_and_allows_removing_the_last_user() {
        let mut o = Options::new();
        o.insert("localnet.user".into(), "First.pa".into());
        o.insert("localnet.password".into(), "first".into());
        let mut rows = accounts(&o);
        assert!(rows.len() == 1 && rows[0].on && rows[0].user == "First.pa" && rows[0].password == "first");
        rows[0].on = false;
        rows.push(Account { on: true, user: "Second.pa".into(), password: "second".into() });
        set_accounts(&mut o, &rows);
        assert!(Services::from_options(&o).accounts == rows);
        set_accounts(&mut o, &[]);
        assert!(accounts(&o).is_empty());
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
        let s = Services::for_machine(&cfg);
        assert!(s.pup_boot && s.file_server && s.shares.len() == 1 && s.shares[0].volume == "LISP");
    }

    #[test]
    fn capabilities_and_service_enable_toggles() {
        use crate::machine::Model;

        let alto = Capabilities::for_model(Model::Alto);
        assert!(alto.pup_boot && !alto.xns_boot && alto.pup_ftp && !alto.xns_file && alto.pup_time && !alto.xns_time && alto.pup_grapevine && !alto.xns_clearinghouse);

        let dorado = Capabilities::for_model(Model::Dorado);
        assert!(dorado.pup_boot && !dorado.xns_boot && dorado.pup_time && dorado.xns_time && !dorado.xns_file);

        let dlion = Capabilities::for_model(Model::Dandelion);
        assert!(dlion.pup_boot && dlion.xns_boot && dlion.pup_ftp && dlion.xns_file && dlion.pup_time && dlion.xns_time && dlion.pup_grapevine && dlion.xns_clearinghouse);

        let daybreak = Capabilities::for_model(Model::Daybreak);
        assert!(!daybreak.pup_boot && daybreak.xns_boot && !daybreak.pup_ftp && daybreak.xns_file && !daybreak.pup_time && daybreak.xns_time && !daybreak.pup_grapevine && daybreak.xns_clearinghouse);

        // Capability filtering in Services::for_machine
        let mut cfg = Config { model: Model::Daybreak, net_interface: NetInterface::Local, ..Default::default() };
        cfg.options.insert("localnet.pup_boot".into(), "true".into());
        cfg.options.insert("localnet.xns_boot".into(), "true".into());
        cfg.options.insert("localnet.file_server".into(), "true".into());
        cfg.options.insert("localnet.grapevine".into(), "true".into());
        let s = Services::for_machine(&cfg);
        assert!(!s.pup_boot && s.xns_boot && !s.file_server && !s.grapevine && !s.pup_time && s.xns_time);

        // Top-level enable toggles gate protocol flags without erasing them.
        cfg.options.insert("localnet.boot_enabled".into(), "false".into());
        cfg.options.insert("localnet.time_enabled".into(), "false".into());
        let s = Services::for_machine(&cfg);
        assert!(!s.xns_boot && !s.xns_time && !s.any());
    }
}
