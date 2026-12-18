use super::{release, Category};

const MEDIA_XGV_PC_32: (&str, &str) = ("XGV-PC 3.2", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/XSoft/XGV-PC/XGV-PC_3.2.zip");

pub(super) const CATEGORIES: &[Category] = &[Category {
    title: "GlobalView for the PC",
    setup: "The board's microcode and germ (from the PC installation disk) are built in, and Dunnock \
            does TCALLEE's work itself. Create the virtual disk (BTYDSK01.DSK) in Storage. Boot device: \
            rigid disk (TCALLEE's D) or floppy (F).",
    releases: &[release(
        "XGV-PC 3.2",
        "The Mesa floppies are 300E11523 onwards; the PC disks (300E11503, 300E25161, 300E38310) are \
        not needed. The germ runs and boots from the virtual disk, but a fresh disk holds an empty \
        volume (MP 0912). Installation needs the Installer floppy (disk 2 of 8), which is not in the \
        archive. Untested beyond that point.",
    )
    .media(&[MEDIA_XGV_PC_32])],
}];
