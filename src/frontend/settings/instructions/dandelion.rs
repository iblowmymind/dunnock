//! Settings ▸ Instructions for the 8010: the text of each topic.

use super::{release, Category};

const MEDIA_8010_DISK_IMAGES: (&str, &str) = (
    "8010 disk images",
    "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/8010_hd_images.zip",
);
const VIEWPOINT_AND_EXPERT: (&str, &str) = ("ViewPoint and Expert", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/Xerox_VP_2.0_Expert_4.0.zip");
const VIEWPOINT_2_0_6: (&str, &str) = ("ViewPoint 2.0.6", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/8010_ViewPoint_2.0.6_2Q89.zip");
const MEDIA_1108_DISTRIBUTIONS: (&str, &str) = ("1108 distributions", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1108/Xerox_1108_Interlisp_Distributions.zip");
const MEDLEY_FLOPPIES: (&str, &str) = ("Medley floppies", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1108/Medley_1.0/Medley_1.0_1108_Copy1_imd.zip");
const SERVICES_DISKS: (&str, &str) = ("Services disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Services/Services_11.2_imd.zip");

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "Star",
        setup: "Use a blank Q2040 and set Time to −40 years. Mount Workstation 1 in Storage, then Machine \
                → Alternate Boot → Floppy and Reset. Only the 4.3, 5.0 and 5.2 installers have been \
                booted.",
        releases: &[
            release(
                "OS 3.3",
                "Use the six Star disks 0134–0139 in the xde_3.0 directory. Start with 0134 and follow the \
                workstation utility prompts. Untested.",
            )
                .media(&[
                    ("Star 3.3", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/star_os_3.3.zip"),
                ]),
            release(
                "OS 4.3",
                "Boot WS-1.IMD. Partition the empty disk, install System Software and supply WS-2 through \
                WS-6 as requested.",
            )
                .media(&[
                    ("Star 4.3", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/Star-4.3.zip"),
                ]),
            release(
                "OS 5.0",
                "Boot 130S04210_8010Workstation#1.dmk. Select 1 to partition (erases the disk), 2 to \
                install disks 1–3, then 3 for Modern Fonts. At MP 7504 hold I and V. Use 8 then 9 for \
                standalone.",
            )
                .media(&[
                    ("Star 5.0", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/star_os_5.0.zip"),
                ]),
            release(
                "OS 5.2",
                "Boot 130K01700_8010Workstation#1.dmk. On a new disk use 1 to partition, 2 for system \
                software, then 3, 4 or 5 for fonts. Swap disks by number. Hold I and V at MP 7504. Choose \
                8 then 9 for standalone.",
            )
                .media(&[
                    ("Star 5.2", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/star_os_5.2.zip"),
                ]),
        ],
    },
    Category {
        title: "ViewPoint",
        setup: "Use 768 KW. For floppy installs select the installer in Storage, then Machine → Alternate \
                Boot → Floppy and Reset.",
        releases: &[
            release(
                "1.x",
                "A complete 8010 distribution is missing. For a 1.1 upgrade use a copy of 1.0.2, keep the \
                partitions and use Special Installation to replace system data. Boot the installer again \
                at MP 7604. Untested.",
            ),
            release(
                "2.0 • Installed disk",
                "Choose a copy of the 2.0 image, disconnect Ethernet and set 15 Jan 1991. Boot Rigid disk. \
                At the bouncing keyboard press a key. Verified to Workstation Administration. Choose \
                Desktop Creation → Administrator → Start.",
            )
                .media(&[
                    MEDIA_8010_DISK_IMAGES,
                ])
                .command("dunnock -config viewpoint.cfg -start --type 8010 --boot rigid --net none --tod \
                1991-01-15T12:00 --hd ViewPoint-2.0-11-9-1990-18-38.img"),
            release(
                "2.0 • Floppies",
                "Boot 130P26301_INSTALLER.IMD. On a blank Q2040 choose 3 to partition, then 2 → 3 for \
                standalone with Document Editor. Change disks as requested. Untested.",
            )
                .media(&[
                    VIEWPOINT_AND_EXPERT,
                ]),
            release(
                "2.0.6 and Languages",
                "Boot 130P26301.IMD. Use 3 on a blank Q2040, then 2 → 3 for standalone. Keep the 2.0 set \
                for missing disks 130P26310/11. Open language disks in Directory to install the packages. \
                Untested.",
            )
                .media(&[
                    VIEWPOINT_2_0_6, ("language disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/8010_ViewPoint_2.0.6_Languages_3Q89.zip"),
                    VIEWPOINT_AND_EXPERT,
                ]),
            release(
                "VP Expert 4.0",
                "Boot SPECIAL_INSTALLATION.IMD on a copy of ViewPoint. Enable Xerox Expert Performance \
                Enhancement, install Standard Expert Microcode and adjust virtual memory. Load EXPERT_1 \
                through EXPERT_3 in ViewPoint. Untested.",
            )
                .media(&[
                    VIEWPOINT_AND_EXPERT,
                ]),
        ],
    },
    Category {
        title: "XDE and Othello",
        setup: "Set Time to −40 years. For installers use a blank Q2040, mount the first floppy and \
                select Machine → Alternate Boot → Floppy, then Reset.",
        releases: &[
            release(
                "XDE 3.0",
                "The xde_3.0 set contains Star system disks and a Mesa course. A complete 3.0 installer is \
                missing.",
            ),
            release(
                "XDE 4.0",
                "Boot xde4.0_installer.dmk. Partition the new disk for XDE, supply Boot 1–3, Basic Tools \
                and Tutorials when prompted. Untested.",
            )
                .media(&[
                    ("XDE 4.0", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/xde_4.0.zip"),
                ]),
            release(
                "XDE 5.0",
                "Boot a copy of XDE-5.0.img to CoPilot 12.3. For an untested fresh install boot \
                XDE_5.0_INST.IMD, choose 1 → 1 for XDE only, then 5 and supply BO1–BO3.",
            )
                .media(&[
                    MEDIA_8010_DISK_IMAGES, ("XDE installer", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/XDE_5.0_imd.zip"),
                    ("XDE extras", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/8010/xde_5.0.zip"),
                ])
                .command("dunnock -config xde.cfg -start --type 8010 --hd XDE-5.0.img --boot rigid --tod -40y"),
            release(
                "Othello 12.0",
                "Boot medley_copies/othello_12.0_21oct85.dmk. Bring RD0 online and list the logical \
                volumes. Untested.",
            )
                .media(&[
                    MEDIA_1108_DISTRIBUTIONS,
                ]),
            release(
                "Othello 13",
                "Boot medley_copies/othello_13.dmk and bring RD0 online. Untested.",
            )
                .media(&[
                    MEDIA_1108_DISTRIBUTIONS,
                ]),
            release(
                "Pilot / Othello • Ethernet",
                "Enable XNS boot. Choose Machine → Alternate Boot → Ethernet and Reset. Use a scratch pack \
                for disk maintenance.",
            )
                .network("8010-pilot"),
            release(
                "Network Executive • Ethernet",
                "Copy the files out of the Standard Etherboot floppies into Boot with \
                scripts/xerox-floppy-files.py IMAGES -o Boot. Enable XNS boot, choose Machine → \
                Alternate Boot → Ethernet and reset. Verified to the Network Executive menu.",
            )
                .media(&[
                    ("Standard Etherboot Files", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Services/Standard_Etherboot_Files_1.1.2_2.0_Network_Services_11.1.3_1Q91.zip"),
                ])
                .network("8010-netexec"),
        ],
    },
    Category {
        title: "Interlisp-D",
        setup: "Set Time to −40 years. Use a separate disk for each Lisp world.",
        releases: &[
            release(
                "Harmony",
                "Select 768 KW and 4K control store. Boot the saved image with Normal. Try (PLUS 3 4) at \
                the Lisp prompt.",
            )
                .media(&[
                    MEDIA_8010_DISK_IMAGES,
                ])
                .command("dunnock -config harmony.cfg -start --type 8010 --hd Interlisp-D-Harmony.img --boot \
                default --tod -40y"),
            release(
                "Koto",
                "Use an existing 1108 Koto loader to load LISP.SYSOUT!15. A complete installation set is \
                missing. Untested.",
            )
                .command("python3 parc-mirror.py --plain-dir -o archive eris/lisp/koto/basics"),
            release(
                "Lyric",
                "Use LispDlion.db!1 with the 1108 loader and load LISP.SYSOUT!1. Untested.",
            )
                .command("python3 parc-mirror.py --plain-dir -o archive phylum/lisp/lyric/basics"),
            release(
                "Medley 1.0",
                "Boot 212003.IMD from Floppy. On a blank Q2040 select 1 → 5, then 10 with System Files 1–2 \
                and 13 to boot SystemTools. In Executive run floppy read init.cm; @init.cm. Set Profile, \
                then Sysin! LISP.SYSOUT from 212006–212010. Verified through the layout menu.",
            )
                .media(&[
                    MEDLEY_FLOPPIES,
                ]),
            release(
                "Medley 1.1",
                "Boot the 1108_medley_1.1 Installation Utility on a blank Q2040. Initialize SystemTools \
                with both System Files disks, then Sysin! the five sysout disks. Check medley_copies for \
                the missing second system disk. Untested.",
            )
                .media(&[
                    MEDIA_1108_DISTRIBUTIONS,
                ]),
        ],
    },
    Category {
        title: "Cedar",
        setup: "Choose 1536 KW, 16K control store and −40 years. Set Ethernet to Local network services, \
                and in the Drongo Manager set the Time Service clock offset to −40 years, \
                give Ivy / CedarUser an empty writable host file drawer, and add a user such as \
                CedarUser.pa.\nIf login text remains over CommandTool after rollback, click Idle at the far \
                right of the top bar, even if the label is missing. Press Space and log in again to \
                redraw Viewers.",
        releases: &[
            release(
                "6.1 • Network installation",
                "Use a blank Q2040. Select Alternate Ethernet, Reset and hold N through MP 0812. Log in \
                and decline automatic initialization. In Iago enter set p before each line — Cedar Cyan \
                Cyan, User Ivy Ivy, Fonts $ Cyan. Verify with list p. Run create u, answer N twice and \
                accept 16000 pages. Y erases RD0. After the restart, answer No to a personal profile if \
                Ivy is empty. Let BringOver finish. Cedar continues past the missing XC1-2-2-Fonts.df \
                and Clock warnings. Wait for BootTool to run, then click Boot and Cedar in the top bar. \
                If MP stays at 0861, power off and start from Rigid disk. Log in, decline the personal \
                profile again and run Checkpoint in CommandTool. Use Rigid disk for subsequent boots.",
            )
                .network("8010-cedar61"),
            release(
                "6.1 • Installed disk",
                "Extract Cedar61.7z and select a copy of Cedar61-DLion-q2040.img. Choose Rigid disk and \
                Reset. Log in and decline the personal profile if Ivy is empty. Check the Cyan share \
                in CommandTool with the command below.",
            )
                .command("ls [Cyan]<CedarFonts>Top>*")
                .media(&[
                    ("Cedar disk", "https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/Cedar61.7z"),
                ])
                .network("8010-cedar61"),
        ],
    },
    Category {
        title: "Network Services and diagnostics",
        setup: "Mount the disk in Storage and use Machine → Alternate Boot → Floppy, then Reset.",
        releases: &[
            release(
                "Network Services 11.2",
                "These floppies are the 80/300MB (Trident) edition. Choose Trident disks in Storage with a new \
                T-300 or T-80 in unit 0, set Printer to console and boot 130K35791.IMD from Floppy. \
                At the console: Partition for Services, then Install System Software (insert 130K35801.IMD and \
                130K35811.IMD when asked). Set the clock to December 1997, eject the floppy and boot Rigid disk \
                (it also boots the Trident). Answer N, 3, create the file system, choose 1,2,3 and give each group \
                the password 8 7T78 M8YL LFEQ, enabling every option. Verified: Clearinghouse and Server Monitor \
                services installed from 130P28103.IMD and running. Start System from the installer does not \
                always reboot cleanly.",
            )
                .media(&[
                    SERVICES_DISKS,
                ]),
            release(
                "Storage Diagnostic 8.0",
                "Use a scratch Q2040 with 130P26300.IMD. Leave Fault Analysis running until Successful \
                completion.",
            )
                .media(&[
                    VIEWPOINT_2_0_6,
                ]),
            release(
                "Offline Diagnostics 8.0",
                "Boot 212017.IMD on a scratch Q2040. Untested.",
            )
                .media(&[
                    MEDLEY_FLOPPIES,
                ]),
            release(
                "Rigid Disk Diagnostics 8.0",
                "Select Trident disks in Storage and create an 80MB or 300MB pack in unit 0 (New Disk), set Printer to console and boot \
                130K00541.IMD from Floppy. Log in at the console as System Administrator (password \
                STSNEP). Format Disk, Confidence Test and Physical Volume Scavenger complete.",
            )
                .media(&[
                    SERVICES_DISKS,
                ]),
            release(
                "Diagnostics • Ethernet",
                "Enable XNS boot. Choose Ethernet diagnostics instead of Floppy and reset.",
            )
                .network("8010-diag"),
        ],
    },
];
