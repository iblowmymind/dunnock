use super::{release, Category};

const MEDIA_XGV_PC_32: (&str, &str) = ("XGV-PC 3.2", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/XSoft/XGV-PC/XGV-PC_3.2.zip");

macro_rules! categories {
    ($name:ident, $preset:literal) => {
pub(super) const $name: &[Category] = &[Category {
    title: "GlobalView for the PC",
    setup: "The board's microcode and germ, from each board's PC installation disk, are built in, and \
            Dunnock does TCALLEE's work itself. Create the virtual disk (BTYDSK01.DSK) in Storage. Boot \
            device (Machine ▸ Alternate Boot): Virtual disk (TCALLEE's D), Floppy (F) or Ethernet (E). \
            The Installer floppy (disk 2 of 8) is not in the archive, so install by booting the network \
            Installer, InstallerNSBounty.boot, from the Ethernet.",
    releases: &[
        release(
            "XGV-PC 3.2, local network",
            "Put InstallerNSBounty.boot in your boot files folder, set Ethernet to Local network services \
            with the XNS boot server and this preset, and boot from Ethernet (E). Log on; with no file \
            service the Installer opens COMMAND MODE (from a menu, type 911 and Special Logon \
            iaccepttherisk). Commands complete on Space. Partition: Physical RD0 Y, Online RD0, then \
            Define 290000 1 / Scavenger / 12300, Create RD0 XWS 2 / Scavenger normal / User normal, \
            Check RD0 Y. Install: Request Floppy XGV-PC XWS Basic Workstation #1, Fetch Boot File User \
            BWSBounty.boot, Close; Request Floppy …#2, Fetch Boot File User BWSBounty.boot (the second \
            piece), then Data Fetch User for each file, one Request Floppy per disk; a file split over \
            two disks is fetched once from each. Set Physical User Y, Set Boot User, Boot User. Hold I \
            and V at 7504 on the first start.",
        )
        .network($preset)
        .media(&[MEDIA_XGV_PC_32]),
        release(
            "XGV-PC 3.2, Dodo",
            "Run Dodo's NetHub and server with InstallerNSBounty.boot under key 25200007040 in its boot \
            service, and this machine in machines.cfg with authSkipTimestampChecks. Rewrite the 300E11593 \
            scripts to install from the floppies with scripts/xgv-floppy-scripts.py (REQUEST each \
            floppy, Close after it, one Fetch per piece of a split file) and import them into the \
            Installation Drawer with Dodo's FsUtil. Set Ethernet to NetHub and boot \
            from Ethernet (E). Log on, run Partition, then restart the Installer (Dodo drops the idle \
            file session during partitioning) and run the install, swapping floppies as asked.",
        )
        .media(&[MEDIA_XGV_PC_32]),
    ],
}];
    };
}

categories!(CATEGORIES_1, "viewboard1-installer");
categories!(CATEGORIES_2, "viewboard2-installer");
categories!(CATEGORIES_3, "viewboard3-installer");
