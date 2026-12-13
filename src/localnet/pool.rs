//! The local network services every machine shares.
//!
//! The services are set up once, in `localnet.cfg` in the data folder
//! (`DUNNOCK_LOCALNET` names another file), and each machine picks the
//! ones it uses.  A machine sees a service only when its Ethernet is set to
//! Local network services, the service is turned on here, and the machine
//! has it selected (`localnet.use_boot`, `localnet.use_file_server`,
//! `localnet.use_grapevine`, all on unless set off, and `localnet.shares`,
//! the shared folders it sees as `Server:Volume` entries separated by
//! commas, all of them when unset).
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
//! user = CedarUser.pa
//! password = cedar
//! client_name = Workstation
//! ```

use super::{BootFile, PREFIX};
use crate::config::{Config, NetInterface};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub type Options = BTreeMap<String, String>;

/// The shared file.
pub fn path() -> PathBuf {
    match std::env::var_os("DUNNOCK_LOCALNET") {
        Some(p) => PathBuf::from(p),
        None => crate::library::data_dir().join("localnet.cfg"),
    }
}

/// The shared services as stored (`localnet.` keys), or none.
pub fn load() -> Options {
    let mut m = Options::new();
    let Ok(t) = std::fs::read_to_string(path()) else { return m };
    let mut section = String::new();
    for line in t.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_ascii_lowercase();
            continue;
        }
        if section != PREFIX {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v);
            m.insert(format!("{PREFIX}.{}", k.trim().to_ascii_lowercase()), v.to_string());
        }
    }
    m
}

pub fn save(m: &Options) -> std::io::Result<()> {
    let p = path();
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let mut s = String::from("# Dunnock local network services, shared by every machine\n[localnet]\n");
    let head = format!("{PREFIX}.");
    for (k, v) in m {
        if let Some(k) = k.strip_prefix(&head) {
            s.push_str(&format!("{k} = {v}\n"));
        }
    }
    let tmp = p.with_extension("cfg.tmp");
    std::fs::write(&tmp, s)?;
    std::fs::rename(tmp, p)
}

fn yes(v: Option<&String>) -> bool {
    v.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "on" | "yes" | "1"))
}

pub fn flag(m: &Options, k: &str) -> bool {
    yes(m.get(&format!("{PREFIX}.{k}")))
}

/// A machine's selection: on unless set off.
pub fn uses(opts: &Options, k: &str) -> bool {
    opts.get(&format!("{PREFIX}.use_{k}")).is_none_or(|v| yes(Some(v)))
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
    /// How a machine names the share in its selection.
    pub fn key(&self) -> String {
        let vol = if self.name.trim().is_empty() {
            crate::machine::dolphin::pupftp::Share::default_name(std::path::Path::new(self.dir.trim()))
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

/// The shares a machine selected (None: all of them).
pub fn selected_shares(opts: &Options) -> Option<Vec<String>> {
    opts.get(&format!("{PREFIX}.shares")).map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect())
}

pub fn set_selected_shares(opts: &mut Options, keys: Option<&[String]>) {
    let k = format!("{PREFIX}.shares");
    match keys {
        Some(keys) => {
            opts.insert(k, keys.join(","));
        }
        None => {
            opts.remove(&k);
        }
    }
}

/// The boot table as stored (`localnet.boot_file.<n>`), or Cedar 6.1's.
pub fn boot_rows(m: &Options) -> Vec<String> {
    let mut rows = Vec::new();
    for n in 1.. {
        match m.get(&format!("{PREFIX}.boot_file.{n}")) {
            Some(v) => rows.push(v.clone()),
            None => break,
        }
    }
    if rows.is_empty() && !m.contains_key(&format!("{PREFIX}.boot_files_set")) {
        rows = BootFile::cedar_defaults().iter().map(BootFile::spec).collect();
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
#[derive(Clone, Debug, Default)]
pub struct Services {
    pub pup_boot: bool,
    pub xns_boot: bool,
    pub boot_files: Vec<BootFile>,
    pub file_server: bool,
    pub shares: Vec<super::store::Share>,
    pub grapevine: bool,
    pub user: String,
    pub password: String,
    pub client_name: String,
}

impl Services {
    /// What `cfg`'s machine sees: nothing unless its Ethernet is set to
    /// Local network services; then the shared services that are on and
    /// that it selected.  The shared file is overlaid with the
    /// configuration's own `localnet.` settings (`--set localnet.x=y`).
    pub fn for_machine(cfg: &Config) -> Services {
        if cfg.net_interface != NetInterface::Local {
            return Services::default();
        }
        let mut pool = load();
        pool.extend(cfg.localnet.iter().map(|(k, v)| (k.clone(), v.clone())));
        Services::select(&pool, &cfg.options)
    }

    pub fn select(pool: &Options, opts: &Options) -> Services {
        let boot = uses(opts, "boot");
        let file_server = flag(pool, "file_server") && uses(opts, "file_server");
        let picked = selected_shares(opts);
        let shares = share_rows(pool)
            .into_iter()
            .filter(|r| r.on && !r.dir.trim().is_empty())
            .filter(|r| picked.as_ref().is_none_or(|p| p.contains(&r.key().to_ascii_lowercase())))
            .map(|r| {
                let volume = crate::machine::dolphin::pupftp::Share::new(&r.name, PathBuf::from(r.dir.trim())).name;
                super::store::Share { server: r.server.trim().to_string(), volume, dir: PathBuf::from(r.dir.trim()) }
            })
            .collect();
        let get = |k: &str| pool.get(&format!("{PREFIX}.{k}")).cloned().unwrap_or_default();
        Services {
            pup_boot: flag(pool, "pup_boot") && boot,
            xns_boot: flag(pool, "xns_boot") && boot,
            boot_files: boot_rows(pool).iter().filter_map(|r| BootFile::parse(r)).collect(),
            file_server,
            shares,
            grapevine: flag(pool, "grapevine") && uses(opts, "grapevine"),
            user: get("user"),
            password: get("password"),
            client_name: Some(get("client_name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Workstation".into()),
        }
    }

    pub fn any(&self) -> bool {
        self.pup_boot || self.xns_boot || self.file_server || self.grapevine
    }
}

/// Move a machine's own Pup services (configurations from before the
/// shared services: `<machine>.boot_server`, `<machine>.file_server` and its
/// folders) into the shared ones, and set the machine to use them.
/// Returns whether anything moved.
pub fn migrate(cfg: &mut Config, pool: &mut Options) -> bool {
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
        if boot_on {
            pool.insert(format!("{PREFIX}.pup_boot"), "true".into());
        }
        let mut have = share_rows(pool);
        for (name, dir) in &rows {
            if !have.iter().any(|r| r.dir.trim() == dir.trim() && r.name.trim() == name.trim()) {
                have.push(ShareRow { on: true, server: String::new(), name: name.clone(), dir: dir.clone() });
            }
        }
        set_share_rows(pool, &have);
        if ftp_on {
            pool.insert(format!("{PREFIX}.file_server"), "true".into());
        }
        cfg.options.insert(format!("{PREFIX}.use_boot"), boot_on.to_string());
        cfg.options.insert(format!("{PREFIX}.use_file_server"), ftp_on.to_string());
        if (boot_on || ftp_on) && cfg.net_interface == NetInterface::None {
            cfg.net_interface = NetInterface::Local;
        }
        let head = format!("{m}.");
        cfg.options.retain(|k, _| {
            !(k.starts_with(&head) && {
                let r = &k[head.len()..];
                r == "boot_server" || r == "file_server" || r == "file_server_dir" || r.starts_with("file_share.")
            })
        });
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection() {
        let mut pool = Options::new();
        pool.insert("localnet.file_server".into(), "true".into());
        pool.insert("localnet.pup_boot".into(), "true".into());
        set_share_rows(
            &mut pool,
            &[
                ShareRow { on: true, server: "Cyan".into(), name: "Cedar6.1".into(), dir: "/a".into() },
                ShareRow { on: false, server: "Ivy".into(), name: "CedarUser".into(), dir: "/b".into() },
                ShareRow { on: true, server: "".into(), name: "".into(), dir: "/c/Lisp".into() },
            ],
        );
        let mut opts = Options::new();
        let s = Services::select(&pool, &opts);
        assert!(s.pup_boot && !s.xns_boot && s.file_server && !s.grapevine);
        assert_eq!(s.shares.iter().map(|s| (s.server.as_str(), s.volume.as_str())).collect::<Vec<_>>(), [("Cyan", "Cedar6.1"), ("", "Lisp")]);
        set_selected_shares(&mut opts, Some(&[":Lisp".to_string()]));
        opts.insert("localnet.use_boot".into(), "false".into());
        let s = Services::select(&pool, &opts);
        assert!(!s.pup_boot);
        assert_eq!(s.shares.len(), 1);
        assert_eq!(s.shares[0].volume, "Lisp");
    }

    #[test]
    fn migration() {
        let mut cfg = Config::default();
        cfg.options.insert("dorado.boot_server".into(), "true".into());
        cfg.options.insert("dorado.file_share.1.name".into(), "LISP".into());
        cfg.options.insert("dorado.file_share.1.dir".into(), "/x".into());
        let mut pool = Options::new();
        assert!(migrate(&mut cfg, &mut pool));
        assert_eq!(cfg.net_interface, NetInterface::Local);
        assert!(flag(&pool, "pup_boot") && flag(&pool, "file_server"));
        assert_eq!(share_rows(&pool)[0].name, "LISP");
        assert!(!cfg.options.keys().any(|k| k.starts_with("dorado.")));
        let s = Services::select(&pool, &cfg.options);
        assert!(s.pup_boot && s.file_server && s.shares.len() == 1);
    }
}
