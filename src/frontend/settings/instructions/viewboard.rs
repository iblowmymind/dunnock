//! Settings ▸ Instructions for the ViewBoards: the text of each topic.

use super::{release, Category};

const MEDIA_XGV_PC_32: (&str, &str) = ("XGV-PC 3.2", "https://bitsavers.org/bits/Xerox/XSoft/XGV-PC/XGV-PC_3.2.zip");

macro_rules! categories {
    ($name:ident, $preset:literal) => {
pub(super) const $name: &[Category] = &[Category {
    title: "GlobalView for the PC",
    setup: "Create a disk (BTYDSK01.DSK) in Storage. The Installer floppy (disk 2 of 8) is not in the \
            archive, so install by booting the network installer (using Alternate Boot > Ethernet) \
            InstallerNSBounty.boot. (found in the Services 11.2 Boot Files set on BitSavers)",
    releases: &[
        release(
            "XGV-PC 3.2, local network",
            "Put InstallerNSBounty.boot in the prefix's boot folder, set Ethernet to Local network services, \
            add this preset in the Services Executive, and boot from Ethernet. Log on; with no file \
            service the Installer opens COMMAND MODE (from a menu, type 911 and Special Logon \
            iaccepttherisk). You must then read the partition and install scripts from the network \
            installation scripts floppy and adapt them with Floppy Open and Close commands before/after \
            each file/floppy set, and type everything by hand. Honestly, Dodo install is less grueling.",
        )
        .network($preset)
        .media(&[MEDIA_XGV_PC_32]),
        release(
            "XGV-PC 3.2, Dodo",
            "Run Dodo's NetHub and server with InstallerNSBounty.boot under key 25200007040 in its boot \
            service, and this machine in machines.cfg with authSkipTimestampChecks. Rewrite the 300E11593 \
            scripts to install from the floppies with scripts/xgv-floppy-scripts.py and import them into \
            the Installation Drawer with Dodo's FsUtil. Set Ethernet to NetHub and boot \
            from Ethernet. Log on and install as usual. (you might have to restart the installer \
            a couple of times, Dodo will invalidate your session after 2 minutes)",
        )
        .media(&[MEDIA_XGV_PC_32]),
    ],
}];
    };
}

categories!(CATEGORIES_1, "viewboard1-installer");
categories!(CATEGORIES_2, "viewboard2-installer");
categories!(CATEGORIES_3, "viewboard3-installer");
