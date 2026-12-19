//! Settings ▸ Instructions for the 6085: the text of each topic.

use super::{release, Category};

const MEDIA_1186_FLOPPIES: (&str, &str) = (
    "1186 floppies",
    "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1186/1186_floppies.zip",
);
const VIEWPOINT_DISKS: (&str, &str) = ("ViewPoint disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_2.x_%5bVELA%5d/6085_Viewpoint_2.0.zip");

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "ViewPoint",
        setup: "Select the first disk in Storage → Floppy disk. Boot with F2. For a standalone \
                workstation disconnect Ethernet. Change disks from Storage → Floppy drive → 0.",
        releases: &[
            release(
                "1.0",
                "Boot 027_001.dmk and swap to 027_002.dmk. Use the matching Basic Workstation disks on a \
                blank pack. Verified to the second disk prompt.",
            )
                .media(&[
                    MEDIA_1186_FLOPPIES,
                ]),
            release(
                "1.0.2",
                "Start with 130k01861.dmk, then 130k12221.dmk. Use the 1.0.2 workstation disks. Untested. \
                A 1.1.x installer is still missing.",
            )
                .media(&[
                    ("ViewPoint 1.0.2", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_1.x/6085_Viewpoint_1.0.2_1Q86.zip"),
                ]),
            release(
                "2.0",
                "Use a blank 80 MB M1325. Save Installer 1 as installer1.imd and supply 130p26406.dmk \
                second. Select 3 → 1 to partition (erases the disk), then 2 → 3 for standalone. Supply \
                Basic 1–8, Common 1–4, Essential, Standalone and Editor. Choose 4, eject and confirm. Hold \
                I and V at 7504 only on first initialization. Press a key at the bouncing keyboard for \
                Desktop Creation.",
            )
                .media(&[
                    ("Installer 1", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_2.x_%5bVELA%5d/floppies/130P26405_6085_Xerox_ViewPoint_Installer_%231.imd"),
                    VIEWPOINT_DISKS,
                ])
                .command("dunnock --type 6085 --hd vp.rd --disk-type m1325 --net none --fast-disks --floppy \
                installer1.imd --boot floppy"),
            release(
                "2.0.5 • Document Editor",
                "Follow the ViewPoint 2.0 standalone installation. At the first Editor prompt use \
                130p27201.dmk through 130p27204.dmk as a set. Start with option 4. This updates the Editor \
                on a 2.0 workstation.",
            )
                .media(&[
                    VIEWPOINT_DISKS,
                ]),
            release(
                "4045 local printing",
                "Enable the laser printer in System → Options. In ViewPoint copy Loader and Floppy Drive \
                to the desktop. Copy Local Laser Printing from 130p26544.dmk to Loader, add the 300 dpi \
                fonts and run it. Copy a document to the 4045 and choose Start.",
            )
                .media(&[
                    VIEWPOINT_DISKS,
                ]),
        ],
    },
    Category {
        title: "GlobalView",
        setup: "Use a blank 80 MB M1325, Ethernet detached and a 360 KB drive. Select Floppy at the boot \
                icons (F2).",
        releases: &[
            release(
                "XWS 3.2.32",
                "Boot Installer_1.imd, insert Installer_2.imd and partition for a standalone 6085. Supply \
                Basic Workstation disks 1–6 as requested. Untested.",
            )
                .media(&[
                    ("XWS 3.2.32", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/6085-1_XWS_Basic_Workstation_3.2.32_19931118.zip"),
                ]),
            release(
                "XWS 3.2.38",
                "In the 3.2.38 set boot 300E06950.IMD then 300E06960.IMD. Choose 3 → 1 to partition, \
                confirm twice, then 2 → 2 → 3 for standalone. Testing stopped at Ready to Install XWS. \
                Supply Basic Workstation 300E06970 and 300E77460 when asked.",
            )
                .media(&[
                    ("XWS 3.2.38", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/Globalview_6085_3.2.38.zip"),
                    ("27 November masters", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/vp3.x_masters/20211127.zip"),
                    ("28 November masters", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/VP_3.x/vp3.x_masters/20211128.zip"),
                ])
                .command("dunnock --type 6085 --hd xws.rd --disk-type m1325 --net none --fast-disks --boot floppy \
                --floppy 300E06950.IMD"),
        ],
    },
    Category {
        title: "XDE and Pilot",
        setup: "",
        releases: &[
            release(
                "XDE 4.0",
                "F2 boot 028001.dmk and supply 028002.dmk for scripts. Select the size of the blank disk, \
                partition for XDE and install the boot files. Verified to the size menu.",
            )
                .media(&[
                    ("XDE 4.0", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/XDE/6085_XDE_4.0.zip"),
                ]),
            release(
                "XDE 5.0",
                "F2 boot 026001.dmk, then 026002.dmk. On a blank 40 MB Q540 choose 2 → 1 to partition, \
                then 5 and supply XDEBoot disks in order. Option 7 starts CoPilot 12.3. Optional Basic \
                Tools (6) stopped at HELVETICA10.STRIKE.",
            )
                .media(&[
                    ("XDE 5.0", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/XDE/6085_XDE_5.0.zip"),
                ])
                .command("dunnock --type 6085 --hd xde.rd --disk-type q540 --net none --fast-disks --boot floppy \
                --floppy 026001.dmk"),
            release(
                "XDE 6.0",
                "The VP Development disks require an existing 6.0 system. The base installer is missing.",
            )
                .media(&[
                    ("XDE tools", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/XDE/6085_XDE_6.0_VP_Devel.zip"),
                ]),
            release(
                "Pilot / Othello",
                "Enable XNS boot, select Alternate Boot → Ethernet and reset. Use matching Dove boot files \
                from your media. Untested beyond the Initial request.",
            )
                .network("6085-pilot"),
            release(
                "Network Executive • Ethernet",
                "Copy the files out of the Standard Etherboot floppies into Boot with \
                scripts/xerox-floppy-files.py IMAGES -o Boot. Enable XNS boot, choose Machine → \
                Alternate Boot → Ethernet and reset. Verified to the Network Executive menu and the Installer's logon.",
            )
                .media(&[
                    ("Standard Etherboot Files", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Services/Standard_Etherboot_Files_1.1.2_2.0_Network_Services_11.1.3_1Q91.zip"),
                ])
                .network("6085-netexec"),
        ],
    },
    Category {
        title: "Interlisp-D",
        setup: "",
        releases: &[
            release(
                "Medley 1.0",
                "Use the 1186 disks in boxes 020, 022 and 023. F2 boot 020_001.dmk, initialize SystemTools \
                on a blank pack, then use Sysin! with the matching 15 sysout disks. Untested.",
            )
                .media(&[
                    MEDIA_1186_FLOPPIES,
                ]),
            release(
                "Medley 1.1 • Installed disk",
                "Extract Medley1.1.7z. Choose a copy of medley11_6085.img and boot Rigid disk. Press \
                Return for no init file and try (+ 1 2) in Exec (XCL).",
            )
                .media(&[
                    ("Medley disk", "https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/Medley1.1.7z"),
                ])
                .command("dunnock --type 6085 --hd medley11_6085.img --boot rigid"),
            release(
                "Medley 1.1 • Floppies",
                "F2 boot 010_001.dmk. On a blank 80 MB M1325 choose 5 to partition, 9 for System Files \
                1–5, then 12. With disk 5 inserted run Floppy Read Init.cm;@Init.cm in Executive. Use Lisp \
                System Tool → Floppy → lisp.sysout → Sysin! with 009_001–009_015.dmk. Reboot the utility \
                and choose 19 with 010_002.dmk to install Lisp microcode, then 18 to boot.",
            )
                .media(&[
                    MEDIA_1186_FLOPPIES,
                ]),
            release(
                "NoteCards for Medley 1.1",
                "Use a copy of Medley 1.1. Load the 22-disk sysout starting with \
                sysoutCpy1_01.dmk using Sysin! Untested.",
            )
                .media(&[
                    ("NoteCards", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1186/Medley_Notecards_1.1.zip"),
                ]),
            release(
                "LOOPS",
                "Use a copy of the installed Lisp disk. Load the three System disks, then Library and \
                the two Users disks. Untested.",
            )
                .media(&[
                    ("LOOPS", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1186/LOOPS_110987.zip"),
                ]),
            release(
                "Koto • Media incomplete",
                "Only the Koto 2.0 font set was found. It requires an installed 1186 system.",
            ),
            release(
                "Lyric • Media incomplete",
                "Box 008 contains the installation utility and diagnostics. The available display fonts \
                and sources require an installed system.",
            ),
        ],
    },
    Category {
        title: "Smalltalk-80",
        setup: "In System → Memory install 3.7 MB, reserve memory for Smalltalk and set Pilot sees to 2.6 \
                MB.",
        releases: &[
            release(
                "DV6 Stretch • Installed disk",
                "Extract ST80+Analyst.7z and boot st80_6085.img from Rigid disk. At Othello set the time, \
                enter Boot, Tajo, then Return for switches. In Executive run ST80/m~c ST80-DV6.",
            )
                .media(&[
                    ("Smalltalk disk", "https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/ST80+Analyst.7z"),
                ])
                .command("dunnock --type 6085 --hd st80_6085.img --boot rigid --net none --set 6085.memory=2.6 \
                --set 6085.installed_memory=3.7"),
            release(
                "DV6 Stretch • Floppies",
                "The prebuilt disk reached the desktop. For a fresh installation F2 boot ST80_INS.imd. On \
                a blank Q540 choose 1 → 6, then 10 with ST80_UC.imd and 11 with UC, OTH and TA1–4. Quit, \
                eject and boot Tajo. Run Floppy Read '* for each numbered disk, then ST80/m~c ST80-DV6.",
            )
                .media(&[
                    ("DV6 floppies", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1186/1186_Smalltalk-80_DV6_Dec87.zip"),
                ]),
            release(
                "The Analyst 1.2 and Humble 2.0",
                "Use a copy of the DV6 installation. The prebuilt pack includes The Analyst. Separate \
                media begin at ANA12_01.IMD and HUMBLE_V20.IMD. Untested.",
            )
                .media(&[
                    ("Analyst", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1186/1186_The_Analyst_V1.2_Dec87.zip"),
                    ("Humble", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1186/Humble_V2.0_Dec87.zip"),
                ]),
        ],
    },
    Category {
        title: "PC Emulation",
        setup: "Enable the 80186 board and a 360 KB floppy drive in System.",
        releases: &[
            release(
                "2.0 • MS-DOS 3.10",
                "Boot ViewPoint 2.0. Copy VP PC Emulation from 130P26543_VP_PC_Emulation_2.0.imd to \
                Loader. Run Document Editor, then PC Emulation. Insert DOS31_cpy1.imd in drive A and start \
                the PC.",
            )
                .media(&[
                    ("PC Emulation", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_2.x_%5bVELA%5d/VP_PC_Emulation_2.0_3Q88.zip"),
                ])
                .command("dunnock --type 6085 --hd vp.rd --boot rigid --set 6085.pc_board=true --set 6085.floppy0=360k"),
            release(
                "1.0",
                "Start with the matching ViewPoint 1.x system and load 027_010.dmk through Loader. Untested.",
            )
                .media(&[
                    MEDIA_1186_FLOPPIES,
                ]),
        ],
    },
    Category {
        title: "Cedar",
        setup: "",
        releases: &[
            release(
                "BasicCedar NFS",
                "Supply matching Initial, Mesa and germ files. Enable XNS boot, select Ethernet and reset. \
                The mirror supplies only the BasicCedar boot file. Installation unverified.",
            )
                .network("6085-cedar"),
        ],
    },
    Category {
        title: "Diagnostics",
        setup: "Use a scratch disk. F2 boots Offline Diagnostics. Supply Workstation Diagnostics at the \
                secondary disk prompt and choose 1 for Normal User.",
        releases: &[
            release(
                "1.5.1",
                "Boot 005_005.dmk, then insert 005_006.dmk. Workstation tests passed. For Boot Diagnostics use F6 with 005_008.dmk.",
            )
                .media(&[MEDIA_1186_FLOPPIES]),
            release(
                "1.5.2",
                "Boot 005_002.dmk, then insert 005_003.dmk. Workstation tests passed. For Boot Diagnostics use F6 with 005_001.dmk.",
            )
                .media(&[
                    MEDIA_1186_FLOPPIES,
                ]),
            release(
                "2.0",
                "Boot 006_001.dmk, then insert 006_002.dmk. Workstation tests passed. F6 boots 006_005.dmk \
                separately. Pro Imager loopback part 2 fails with 006_004.dmk.",
            )
                .media(&[MEDIA_1186_FLOPPIES]),
            release(
                "2.0.1",
                "Boot 130p28051.dmk, then insert 130p28052.dmk. Workstation tests passed.",
            )
                .media(&[
                    VIEWPOINT_DISKS,
                ]),
            release(
                "2.0.2",
                "Boot 300E18121, insert 300E15250 at MP 2222, then 300E16300. Workstation tests passed.",
            )
                .media(&[
                    ("bootfile 1", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_2.x_%5bVELA%5d/floppies/300E18121_6085_Offline_Diag_System_Bootfile_%231.imd"),
                    ("bootfile 2", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_2.x_%5bVELA%5d/floppies/300E15250_6085_Offline_Diag_System_Bootfile_%232.IMD"),
                    ("workstation diagnostics", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/6085/Viewpoint_2.x_%5bVELA%5d/floppies/300E16300_Offline_Diagnostics_Workstation_Diag.imd"),
                ]),
            release(
                "Ethernet diagnostics",
                "Enable XNS boot. Select Alternate Boot → Ethernet diagnostics and reset with the matching \
                Dove files.",
            )
                .network("6085-diag"),
        ],
    },
];
