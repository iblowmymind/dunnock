//! Settings ▸ Instructions for the 6085-2: the text of each topic.

use super::{release, Category};

const MEDIA_27_NOVEMBER_MASTERS: (&str, &str) = ("27 November masters", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/vp3.x_masters/20211127.zip");
const MEDIA_28_NOVEMBER_MASTERS: (&str, &str) = ("28 November masters", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/vp3.x_masters/20211128.zip");

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "ViewPoint",
        setup: "Untested on Duke. Use 4 MB, 16K control store, PC option None, a 360 KB floppy drive and \
                a blank 100 MB 355-100. Choose 6085-2 media for Pilot 15.",
        releases: &[
            release(
                "2.x",
                "F2 boot 6085-2 Installer 1. Supply disk 2 at MP 2222, then disk 3 by name. Option 5 \
                partitions the disk and 2 installs ViewPoint. Installer 3 is missing from the available \
                sets.",
            ),
        ],
    },
    Category {
        title: "GlobalView",
        setup: "Untested. Leave the Duke at 4 MB and 16K control store. Use a 360 KB floppy, PC option \
                None and automatic drive type.",
        releases: &[
            release(
                "VP 3.0 and XWS 3.1",
                "These releases require their own 6085-2 installer disks. Complete sets are missing.",
            ),
            release(
                "XWS 3.2",
                "Use a blank 100 MB disk. F2 boot 300E05940.IMD, insert 300E05950 at MP 2222 and 300E05962 \
                when prompted. Partition the empty disk, select Install XWS Software from floppies → 3 for \
                standalone and supply the requested disks. Choose 4 to start. Hold I and V at 7504 only \
                for first initialization, then create an administrator desktop.",
            )
                .media(&[
                    ("Duke XWS", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/6085-2_XWS_3.2.zip"),
                    MEDIA_27_NOVEMBER_MASTERS,
                    MEDIA_28_NOVEMBER_MASTERS,
                ])
                .command("dunnock -config duke.cfg -start --type 6085-II --hd duke.rd --floppy 300E05940.IMD --boot \
                floppy"),
        ],
    },
    Category {
        title: "Pilot",
        setup: "Use Duke media. Network installation is untested.",
        releases: &[
            release(
                "Othello",
                "Enable XNS boot, select Machine → Alternate Boot → Ethernet and reset with the matching \
                Pilot 15 files.",
            )
                .network("6085-II-pilot"),
            release(
                "Network Executive • Ethernet",
                "Copy the files out of the Standard Etherboot floppies into Boot with \
                scripts/xerox-floppy-files.py IMAGES -o Boot. Enable XNS boot, choose Machine → \
                Alternate Boot → Ethernet and reset. Verified to the Network Executive menu.",
            )
                .media(&[
                    ("Standard Etherboot Files", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Services/Standard_Etherboot_Files_1.1.2_2.0_Network_Services_11.1.3_1Q91.zip"),
                ])
                .network("6085-II-netexec"),
        ],
    },
    Category {
        title: "PC options",
        setup: "",
        releases: &[
            release(
                "VP PC Emulation 2.0",
                "With a compatible ViewPoint system choose PC Emulation (80186), set the floppy to 360 KB \
                and load the application through Loader. Untested. Companion 386 hardware is unavailable.",
            ),
        ],
    },
    Category {
        title: "Diagnostics",
        setup: "Use a scratch disk. These 3.0 disk sequences are untested.",
        releases: &[
            release(
                "Offline 3.0",
                "F2 boot 20211127042.IMD. At MP 2222 insert 20211127081.IMD, then 20211127080.IMD for \
                Workstation Diagnostics. The XWS set’s 300E00790.IMD is System Bootfile 2.",
            )
                .media(&[
                    MEDIA_27_NOVEMBER_MASTERS,
                ]),
            release(
                "Boot Diagnostics 3.0",
                "Mount 20211128013.IMD or 300E00800.IMD. Press F6 at the boot icons and watch the cursor \
                codes.",
            )
                .media(&[
                    MEDIA_28_NOVEMBER_MASTERS,
                ]),
            release(
                "Ethernet diagnostics",
                "Enable XNS boot, select Alternate Boot → Ethernet diagnostics and reset.",
            )
                .network("6085-II-diag"),
        ],
    },
];
