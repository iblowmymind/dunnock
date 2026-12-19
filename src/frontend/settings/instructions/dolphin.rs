//! Settings ▸ Instructions for the 1100: the text of each topic.

use super::{release, Category};

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "Alto OS and Mesa",
        setup: "Set Ethernet to Local network services. Make the unpacked pack into a disk with Storage → Convert Alto Pack → \
                SA4000 for Dolphin, choose that disk in Storage and set Alternate boot to Normal.",
        releases: &[
            release(
                "Alto OS 20/16 • Mesa 6",
                "Copy Mesa6-14.bfs!4 as Mesa6-14.bfs and convert it. Start. At Executive 12 enter ? to list \
                files, bravo for the editor or compiler charIOPack for Mesa.",
            )
                .network("1100-alto")
                .trees("--shallow --match 'Mesa6-14.bfs!*' indigo/basicdisks"),
        ],
    },
    Category {
        title: "Pilot, Tajo and CoPilot",
        setup: "Use a blank 29 MB SA4000 on Local network services. Allow about 40 emulated \
                seconds at MP 0048 for Ethernet fallback.",
        releases: &[
            release(
                "Klamath 11.0 • September 1984",
                "Select six 96K boards and Alternate boot AlphaMesa Ethernet. In Othello accept RD0. Press Ctrl-P at \
                NeedsScavenging.\nCreate Physical Volume on RD0. Decline the old bad page table, name it \
                Pilot, request 3 volumes, decline Alto and diagnostic space. Create Othello 3000 debugger, \
                Tajo 26000 normal and CoPilot 16021 debugger. Confirm only on a blank pack.\nOpen Dunnock. \
                Prefix each file with <portola>Klamath>. Fetch TajoD0.boot to Tajo and CoPilotD0.boot to \
                CoPilot. Use Germ with D0.germ on both, Initial with InitialPilotD0.eb on RD0 and Pilot \
                with PilotD0.eb on both. For physical volume prompts use Y for Tajo and N for \
                CoPilot.\nSet P to Tajo and confirm all four prompts. Boot CoPilot with empty switches. \
                After Tajo appears, restart with pilot-disk. Keep Ethernet on Local network services for the time service. Use Exec \
                Ops → CoPilot → GO to switch. Enter P and Return in Debug.log to return.",
            )
                .network("1100-klamath"),
            release(
                "Calaveras 11.1 • December 1984",
                "Follow the September installation on a new disk. At the Tajo Fetch prompt substitute \
                <portola>Calaveras>TajoD0.boot (2166 pages). After Set P, Boot Tajo with empty switches. \
                Cold boot with pilot-disk on Local network services. Switching to September CoPilot is \
                untested.",
            )
                .network("1100-klamath")
                .trees("--shallow --match 'TajoD0.boot!1' _cd8_/portola/calaveras"),
            release(
                "Othello 11.0i • Early Klamath",
                "Use four 128K boards, Large format and pilot-ether (BS P). Othello reaches MP 0990. Use \
                the September volume layout. Open Cyan and use the prefix <D0>Klamath> for TajoD0.boot!1, \
                CoPilotD0.boot!1, D0EthernetOne.germ!1, SDD>PilotD0.eb!3 and InitialPilotD0.eb!1.\n\
                Both December 1983 worlds installed. Tajo stopped at MP 0915 after deleting temporary \
                files. CoPilot with D0.germ!1 stopped at MP 0923 (label check).",
            )
                .network("1100-pilot")
                .trees("--shallow cyan/d0/klamath cyan/d0/klamath/sdd"),
            release(
                "Klamath ENX • July 1984",
                "Othello 11.0l reaches MP 0990 then traps on Open at MP 0020. September Othello installed \
                <portola>Klamath>CoPilotD0ENX.boot!1. Cold boot stopped at MP 0937 (time unavailable). \
                ENX expects 10 Mb Ethernet. Use the September 3 Mb images for this machine.",
            )
                .network("1100-klamath")
                .trees("--shallow --match '*D0ENX.boot!*' _cd8_/portola/klamath"),
            release(
                "Calaveras ENX • February 1985",
                "Using the December procedure with either TajoD0ENX.boot!6 from Portola or \
                TajoD0ENX.boot!1 from PupGateway installed the files but stopped at MP 0937 on boot. \
                Choose the December TajoD0.boot!1 for a working desktop.",
            )
                .network("1100-klamath")
                .trees("--shallow --match 'TajoD0ENX.boot!*' _cd8_/portola/calaveras _cd8_/pupgateway/dlion"),
            release(
                "XDE",
                "The PARC and Bitsavers searches found no separate Dolphin XDE release. Use September Klamath for Tajo and \
                CoPilot.",
            ),
            release(
                "Sierra 10.0",
                "Use four 128K boards. Replace Pup 3400 with Trinity Initial, 3421 with Sierra PilotD0.eb, \
                4010 and 4011 with Ethernet-headered Sierra germ and Othello. Boot alto-ether and enter \
                MesaNetExec.boot then Othello. The second germ transfer stopped at MP 0915. \
                Both worlds booted from disk in the test harness.",
            )
                .network("1100-pilot")
                .trees("--shallow --match 'Initial.eb!*' --match 'InitialPilot.eb!*' --match '*D0.*' \
                cyan/d0/trinity _cd8_/portola/sierra"),
        ],
    },
    Category {
        title: "Interlisp-D",
        setup: "Select four 128K boards, Large format and a blank 29 MB SA4000. Set Ethernet to Local network services, \
                and serve archive/eris/Lisp as host file drawer eris / Lisp. Set Alternate boot to Alto \
                Ethernet.\n\
                At BCPL Net Executive enter NewOs.boot. Answer Y to install, Y to the long dialog, Y to \
                ERASE, N to both disks (single 11,368-page Alto partition), Y to 406 cylinders and Y to \
                14 sectors, then OK, a disk name and N for password. Enter Dunnock as host and Alto as \
                directory (served from _CD8_ / alto).\n\
                At the Alto Executive prepare the swap file:\n\
                delete DMT.boot\n\
                FTP Dunnock Dir/c Alto Ret/c InstallSwat.run Sys.Errors CreateFile.run\n\
                InstallSwat\n\
                delete InstallSwat.run\n\
                CreateFile.run LISP.VIRTUALMEM 8000D\n\
                delete CreateFile.run\n\
                Retrieve the release's Lisp.run, Lisp.syms, DolphinLispMC.eb and AltoD0MC.eb over FTP \
                from <Lisp>, then run the lisp command below. A blank SA4000 has no InitialAltoD0.eb on \
                cylinder 0, so cold-booting with alto-disk requires installing InitialAltoD0.eb to RD0 \
                first (otherwise keep alto-ether).",
        releases: &[
            release(
                "Chorus",
                "FTP ERIS Dir/c <Lisp>Chorus>Basics> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb \
                AltoD0MC.eb. Uses the February 1983 sysout.",
            )
                .network("1100-alto")
                .trees("eris/lisp/chorus/basics")
                .command("lisp {ERIS}<Lisp>Chorus>Basics>LISP.SYSOUT"),
            release(
                "Fugue.4",
                "FTP ERIS Dir/c <Lisp>Fugue.4>Basics> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb. \
                Supply AltoD0MC.eb separately for return to Alto.",
            )
                .network("1100-alto")
                .trees("eris/lisp/fugue.4/basics")
                .command("lisp {ERIS}<Lisp>Fugue.4>Basics>LISP.SYSOUT"),
            release(
                "Fugue.5",
                "FTP ERIS Dir/c <Lisp>Fugue.5>Current> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb \
                AltoD0MC.eb. Uses LISP.SYSOUT!2 and LISP.RUN!2 from Current.",
            )
                .network("1100-alto")
                .trees("eris/lisp/fugue.5/current")
                .command("lisp {ERIS}<Lisp>Fugue.5>Current>LISP.SYSOUT"),
            release(
                "Fugue.6",
                "FTP ERIS Dir/c <Lisp>Fugue.6>Basics> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb \
                AltoD0MC.eb. Uses Lisp.sysout!1; Full, Small and Demo remain untested.",
            )
                .network("1100-alto")
                .trees("eris/lisp/fugue.6/basics")
                .command("lisp {ERIS}<Lisp>Fugue.6>Basics>Lisp.sysout"),
            release(
                "Carol",
                "FTP ERIS Dir/c <Lisp>Carol>Basics> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb \
                AltoD0MC.eb. Uses the September 1984 LISP.SYSOUT!1.",
            )
                .network("1100-alto")
                .trees("eris/lisp/carol/basics")
                .command("lisp {ERIS}<Lisp>Carol>Basics>LISP.SYSOUT"),
            release(
                "Carol 9.6",
                "Retrieve Carol's loader and microcode as above, then substitute your Carol 9.6 sysout \
                in place of the standard Carol file. Both reached the Lisp prompt.",
            )
                .network("1100-alto")
                .trees("eris/lisp/carol/basics")
                .command("lisp {ERIS}<Lisp>Carol>Basics>LISP.SYSOUT"),
            release(
                "Harmony",
                "FTP ERIS Dir/c <Lisp>Harmony>Basics> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb \
                AltoD0MC.eb. Uses LISP.SYSOUT!15; allow several emulated minutes for the system init \
                prompt.",
            )
                .network("1100-alto")
                .trees("eris/lisp/harmony/basics")
                .command("lisp {ERIS}<Lisp>Harmony>Basics>LISP.SYSOUT"),
            release(
                "Intermezzo",
                "FTP ERIS Dir/c <Lisp>Intermezzo>Basics> Ret/c Lisp.run Lisp.syms DolphinLispMC.eb \
                AltoD0MC.eb. Uses LISP.SYSOUT!11.",
            )
                .network("1100-alto")
                .trees("eris/lisp/intermezzo/basics")
                .command("lisp {ERIS}<Lisp>Intermezzo>Basics>LISP.SYSOUT"),
            release(
                "JCAI • Boot fails",
                "The August 1985 sysout enters Raid with Called from uCode 303Q. The archive includes \
                only Dorado microcode for this release.",
            ),
            release(
                "Koto • Boot fails",
                "Loader versions 1 and 2 stop in Raid at 42524Q after loading the sysout. Versions \
                3–5 report Dolphin not supported.",
            ),
            release(
                "Lyric • Unsupported",
                "Lyric lacks Dolphin microcode. Use the Dorado with Koto’s loader for this release.",
            ),
            release(
                "Medley • Unsupported",
                "Medley lacks Dolphin microcode. Use the 6085 for the verified Medley 1.1 disk.",
            ),
        ],
    },
    Category {
        title: "Smalltalk-80",
        setup: "Use four 128K boards, Large format and the Alto disk from the Alto OS card. Enable Pup \
                boot and FTP.",
        releases: &[
            release(
                "Customer Version 3 • November 1982",
                "From dolphin_smalltalk.zip remove .1 from the two .run files and image. Join the two \
                sources pieces in order. Share the four files as ST and retrieve them using FTP onto an \
                Alto pack with free space. Run mc1100st80-82-11-15-customer.run, then launch the image.",
            )
                .media(&[
                    ("Dolphin disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/1100/"),
                ])
                .network("1100-alto")
                .command("1100st80-82-11-15-customer.run st80-82-11-15-customer.im"),
        ],
    },
    Category {
        title: "Cedar",
        setup: "Set Ethernet to Local network services and choose alto-ether (BS).",
        releases: &[
            release(
                "5.2 • Murray",
                "Enter NetCedar then Cedar. BasicCedar initializes but cannot find BasicLoadees. Cedar \
                Othello stops at MP 823 on a germ version mismatch.",
            )
                .network("1100-cedar52"),
            release(
                "Other archived builds",
                "D0 media exist for 4.x, 5.0, 5.3 and 6.0. Use a matching D0 germ, microcode and boot file \
                on a Pilot disk with Alternate boot Pilot disk. Untested. 6.1 lacks a Dolphin set.",
            ),
        ],
    },
    Category {
        title: "NetExec and diagnostics",
        setup: "Set Ethernet to Local network services and choose alto-ether (BS).",
        releases: &[
            release(
                "BCPL and Mesa Net Executive",
                "Start, type ? to list boot files, then MesaNetExec.boot to enter Mesa.",
            )
                .network("1100-alto"),
            release(
                "DMT",
                "At the NetExec prompt enter DMT.boot to start the memory test.",
            )
                .network("1100-alto"),
        ],
    },
];
