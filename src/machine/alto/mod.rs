//! Xerox Alto I and Alto II XM processors and devices.

use crate::config::Config;

pub mod cpu;
pub mod disk;
pub mod display;
pub mod ether;
pub mod io;
pub mod orbit;
pub mod rom;
pub mod system;
pub mod trident;

#[cfg(test)]
mod tests;

/// The processor and control-store combinations supported by ContrAlto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemType {
    AltoI,
    Ram1K,
    Rom2K,
    #[default]
    Ram3K,
}

impl SystemType {
    pub const ALL: [Self; 4] = [Self::AltoI, Self::Ram1K, Self::Rom2K, Self::Ram3K];

    pub fn key(self) -> &'static str {
        match self {
            Self::AltoI => "AltoI",
            Self::Ram1K => "OneKRom",
            Self::Rom2K => "TwoKRom",
            Self::Ram3K => "ThreeKRam",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AltoI => "Alto I · 1K ROM / 1K RAM",
            Self::Ram1K => "Alto II XM · 1K ROM / 1K RAM",
            Self::Rom2K => "Alto II XM · 2K ROM / 1K RAM",
            Self::Ram3K => "Alto II XM · 1K ROM / 3K RAM",
        }
    }

    pub fn name(self) -> &'static str {
        if self == Self::AltoI {
            "Xerox Alto I"
        } else {
            "Xerox Alto II XM"
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|ty| ty.key().eq_ignore_ascii_case(value))
    }

    pub fn from_config(cfg: &Config) -> Self {
        if let Some(ty) = cfg.option("alto.system_type").and_then(Self::parse) {
            return ty;
        }
        // Older profiles specified only the size of writable control memory.
        if cfg
            .option("alto.ram")
            .is_some_and(|v| v.eq_ignore_ascii_case("1k"))
        {
            Self::Ram1K
        } else {
            Self::default()
        }
    }

    pub fn store(self, cfg: &mut Config) {
        cfg.options.remove("alto.ram");
        cfg.options
            .insert("alto.system_type".into(), self.key().into());
    }

    pub fn memory_banks(self, cfg: &Config) -> usize {
        if self == Self::AltoI {
            return 1;
        }
        cfg.option("alto.memory_banks")
            .and_then(|v| v.parse().ok())
            .unwrap_or(4)
            .clamp(1, 4)
    }
}
