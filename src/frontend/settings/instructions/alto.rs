//! Settings ▸ Instructions for the Alto: the text of each topic.

use super::{release, Category};

const LCM_DISKS: (&str, &str) = (
    "LCM disks",
    "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Alto/disk_images/lcm/",
);

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "Alto OS",
        setup: "Set Alternate boot to Normal. In Storage choose a copy of the pack as Rigid disk. Save \
                downloaded packs without the !number at the end of their names. After a BFS import reopen the \
                resulting .dsk to keep changes.",
        releases: &[
            release(
                "1975 • Xerox Alto System",
                "Choose Alto I in System → Hardware and start music.dsk or animbkup.dsk. Enter the date \
                and time as 12/13 1200, then press Return for the Executive.",
            )
                .media(&[
                    LCM_DISKS,
                ]),
            release(
                "12/5",
                "Start os12.5.empty.dsk or st76boot.dsk. Type ? at Executive 7 to list the pack.",
            ),
            release(
                "18/16",
                "Start diag.dsk, games.dsk or xmsmall.dsk. Enter ? and type a program name to run it.",
            ),
            release(
                "19/16",
                "Start BravoX.BFS, or unpack stancsl.dsk.Z. Type BravoX on the BravoX pack.",
            )
                .media(&[("BravoX.BFS", "https://xeroxparcarchive.computerhistory.org/indigo/basicdisks/BravoX.BFS!2")]),
            release(
                "20/16",
                "Start NonProg.BFS and type bravo. GSL and ProofReader packs boot the same way.",
            )
                .media(&[("NonProg.BFS", "https://xeroxparcarchive.computerhistory.org/indigo/basicdisks/NonProg.BFS!16")]),
        ],
    },
    Category {
        title: "Mesa and BCPL",
        setup: "Use Alto II XM with 256 KW and 3K RAM for Mesa 6.0. Choose a writable copy of the pack \
                in Storage and leave Alternate boot at Normal.",
        releases: &[
            release(
                "Mesa 5.0",
                "Choose Alto II XM with 2K ROM for Mesa 5.0 microcode. Open Mesa5.bfs as the rigid disk. It \
                contains both Diablo 44 packs. Type compiler at Executive 11 for the Compile prompt. \
                BasicMesa.disk also boots to Executive 11.",
            )
                .media(&[("Mesa5.bfs", "https://xeroxparcarchive.computerhistory.org/indigo/basicdisks/Mesa5.bfs!1")]),
            release(
                "Mesa 6.0 • Compiler 6.1",
                "Boot MesaProg.BFS. In File Service, Add Drawer… SRC to an online volume and copy the source to \
                it in File Manager. Enter ftp Dunnock retrieve <SRC>Hello.mesa then compiler hello. Check type \
                compiler.log. Program execution remains unverified.",
            )
                .media(&[("MesaProg.BFS", "https://xeroxparcarchive.computerhistory.org/indigo/basicdisks/MesaProg.BFS!12")]),
            release(
                "BCPL • March 1980",
                "Boot BcplProg.BFS. Type bcpl for the compiler banner. For a local source file enter bcpl \
                prog.bcpl then bldr prog and prog.",
            )
                .media(&[("BcplProg.BFS", "https://xeroxparcarchive.computerhistory.org/indigo/basicdisks/BcplProg.BFS!13")]),
        ],
    },
    Category {
        title: "Alto Lisp",
        setup: "",
        releases: &[
            release(
                "ByteLisp • Media unavailable",
                "The PARC search found Alto Lisp reports but no bootable ByteLisp pack. \
                For Interlisp-D, use a Dolphin or Dorado.",
            ),
        ],
    },
    Category {
        title: "Smalltalk",
        setup: "Select 256 KW and 3K RAM. Boot a copy of the unpacked disk with Alternate boot set to \
                Normal.",
        releases: &[
            release(
                "72 • Music",
                "Attach music.dsk, enter 12/13 1200 at the date prompt and type resume music.sv2.",
            )
                .media(&[
                    LCM_DISKS,
                ]),
            release(
                "72 • Animation",
                "Attach animbkup.dsk. Enter 12/13 1200, then resume asmall.sv.",
            )
                .media(&[
                    LCM_DISKS,
                ]),
            release(
                "74 • OOZE",
                "Boot st76boot.dsk and try resume ooze.sv. Only the Executive boot is verified.",
            ),
            release(
                "76 • XM",
                "On xmsmall.dsk enter Bootfrom xmsmall.boot. On the pack named st80.dsk enter Bootfrom \
                small.boot. Point into a view and try 3+4 followed by F4.",
            )
                .media(&[
                    ("CHM disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Alto/disk_images/chm/"),
                ]),
            release(
                "80 • February image",
                "Uncompress maststlk.dsk.Z. At the Executive run altost80 altost80feb8.im and wait for the \
                desktop.",
            )
                .media(&[
                    ("Alto disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Alto/disk_images/"),
                ]),
        ],
    },
    Category {
        title: "Network boot and diagnostics",
        setup: "Set Ethernet to Local network services and choose NetExec under Alternate boot.",
        releases: &[
            release(
                "BCPL Net Executive/13",
                "Enter ? to list boot files. Type FTP, Scavenger or CopyDisk to start a utility. Use a \
                scratch pack for disk writes.",
            )
                .network("alto-netexec"),
            release(
                "CopyDisk and Scavenger",
                "At NetExec enter Scavenger to check a copy of a pack. Answer N to changing disks and \
                Y to proceed. To start CopyDisk attach a second drive and enter CopyDisk (full copy \
                unverified).",
            )
                .network("alto-netexec"),
            release(
                "Mesa Net Executive",
                "At BCPL Net Executive type MesaNetExec.boot. For 8.0c or 11.0 copy Murray.boot or \
                AlphaMesaMesaNetExec.boot to a file drawer, map it in Boot Service with + Add Mapping → Add \
                Files… and type its name.",
            )
                .media(&[
                    ("network boot files", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Alto/Alto_Netboot_Files.zip"),
                ])
                .network("alto-mesa"),
            release(
                "Diagnostics",
                "At NetExec type CRTTest, KeyTest or MadTest. For the diskless memory test instead boot \
                with Backspace alone (file 0). Hold S to see the processor, memory size and error counts.",
            )
                .network("alto-diagnostics"),
        ],
    },
    Category {
        title: "Servers",
        setup: "Boot the selected pack with the default processor and Alternate boot set to Normal.",
        releases: &[
            release(
                "Grapevine",
                "Attach OneDiskLily.bfs. At the Executive run the startup line from Server.cm and wait for \
                heap restart.",
            )
                .media(&[("OneDiskLily", "https://xeroxparcarchive.computerhistory.org/_cd8_/grapevine/OneDiskLily.bfs!1")])
                .command("Grapevine Tinypup/l VM/l MaintainCore/l Lily/l Sponge/l"),
            release(
                "IFS",
                "Attach IFS.BFS and create a blank T-80 on Trident unit 0. Enter IFS/C to format the new \
                pack. Wait for the IFS logo. Use IFS for subsequent boots.",
            )
                .media(&[("IFS pack", "https://xeroxparcarchive.computerhistory.org/indigo/basicdisks/IFS.BFS!3")])
                .command("dunnock --type alto --hd IFS.BFS --set alto.trident0=ifs-t80.dk"),
            release(
                "Alto Gateway • Mesa 6.1",
                "On a MesaProg.BFS copy leave 1000 pages free. In File Service, Add Drawer… GW to an online \
                volume and copy Gateway.image to it in File Manager. Enter ftp Dunnock retrieve \
                <GW>Gateway.image then Gateway. Verified to the Tajo window.",
            )
                .media(&[("Gateway image", "https://xeroxparcarchive.computerhistory.org/ibis/altogateway/fixed/Gateway.image!1")]),
            release(
                "Spruce 11.2",
                "Attach spruce-server-dp0.dsk and put spruce-server-dp1.dsk in Diablo drive 1. Use \
                SetTime, then Spruce or OrbitTest. Full printing is unverified.",
            )
                .media(&[
                    LCM_DISKS,
                ]),
        ],
    },
];
