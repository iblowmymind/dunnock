//! Settings ▸ Instructions for the 1132: the text of each topic.

use super::{release, Category};

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "Alto OS and Mesa",
        setup: "Set Ethernet to Local network services. Set Alternate boot to Normal and Partition key to None.",
        releases: &[
            release(
                "Alto OS 20/16 • Mesa 6",
                "Convert Mesa6-14.bfs from Indigo BasicDisks with Storage → Convert Alto Pack → T-300 for \
                Dorado and choose the disk in Storage. At Executive 12 enter ? or compiler charIOPack.",
            )
                .network("1132-alto")
                .trees("--shallow --match 'Mesa6-14.bfs!*' indigo/basicdisks"),
            release(
                "Alto disk packs",
                "Convert games, bcpl, nonprog or diag to a T-300 for Dorado (Storage → Convert Alto Pack) \
                and choose it in Storage. Music and Animation launch their own programs. bravox54 stops in Swat.",
            )
                .network("1132-alto"),
        ],
    },
    Category {
        title: "Cedar",
        setup: "Select 4 MW, DispY + DispM, Large format and a blank Alto/Pilot T-300. Set Ethernet to Local network services. \
                Choose NetExec (Backspace + quote), Partition key None.",
        releases: &[
            release(
                "6.1 • BasicCedar and Iago",
                "Serve a writable empty folder as host file drawer Ivy / CedarUser, and add the user \
                CedarUser.pa with your password, in the Services Executive.\nStart and enter NetCedar, then Cedar. Wait through \
                MP 812. Log in, answer N for automatic initialization and enter Iago.\nEnter set p before \
                each mapping — Cedar Cyan Cyan, User Ivy Ivy, Fonts $ Cyan. Check list p. Enter create u, \
                accept 0 Alto partitions, answer N twice and accept 32000 VM pages. Y erases RD0.\n\
                After the restart, answer No to a personal profile if Ivy is empty and let BringOver and \
                BootTool finish (Cedar continues past the missing XC1-2-2-Fonts.df warning). Because \
                create u on an unformatted disk installs InitialEtherAltoMesaDorado.eb, boot into Iago \
                once more (hold P + L, or use BootTool with switch L) and run Install Initial Microcode \
                (accepting [Cyan]<Cedar6.1>Top>InitialDiskDorado.eb). Thereafter, set Alternate boot back \
                to Normal (Partition key None) and start — a plain boot loads Cedar from RD0 (hold F for a \
                full boot or L for Iago). Once logged in, run Checkpoint in CommandTool for fast rollback \
                on subsequent boots.\n\
                T-300 disk checks passed. On a T-80, BringOver \
                stopped at MP 815 (Germ remote debugger). The archive lacks XC1-2-2-Fonts.df.",
            )
                .network("1132-cedar61"),
            release(
                "5.2 • Murray",
                "Enter NetCedar then Cedar. BasicCedar stops at MP 815. Cedar Othello stops at MP 823 with \
                a boot file and germ version mismatch.",
            )
                .network("1132-cedar52"),
            release(
                "4.x • Othello",
                "The June 1983 OthelloDorado.pb!8 and Dorado.eg!3 stopped at MP 0915 via Cedar Net \
                Executive with both DoradoCedar.eb!6 and DoradoMesa.eb!4. No installation reached.",
            ),
            release(
                "Other archived builds",
                "The 5.0, 5.3 and 6.0 media are untested. Use the matching BasicCedarDorado, microcode and \
                germ from the same release. 7.0 has cross-development files only.",
            ),
        ],
    },
    Category {
        title: "Interlisp-D",
        setup: "Select 4 MW, Large format and a blank Alto/Pilot T-300 (or T-80). Set Ethernet to Local network services. \
                Set Alternate boot to NetExec and Partition key to None.\n\
                At BCPL Net Executive enter NewOs.boot. Answer Y to install, Y to the long dialog, Y to \
                ERASE, Y to both disks, Y to 406 cylinders and Y to 14 sectors, then OK, a disk name and \
                N for password. Enter Dunnock as host and Alto as directory (served from _CD8_ / alto). \
                After NewOs finishes, set Alternate boot back to Normal so the Dorado boots from disk. (If a \
                fresh partition needs header initialization run DiEx.boot from NetExec first; \
                Scavenger.boot checks or repairs it.)\n\
                At the Alto Executive prepare the swap file as in NewUserDisk.cm:\n\
                delete DMT.boot\n\
                FTP Dunnock Dir/c Alto Ret/c InstallSwat.run Sys.Errors CreateFile.run\n\
                InstallSwat\n\
                delete InstallSwat.run\n\
                CreateFile.run LISP.VIRTUALMEM 15002D (use 20000D for Lyric / large sysouts)\n\
                delete CreateFile.run\n\
                Retrieve the release's Lisp.run, Lisp.syms, DoradoLispMC.eb and AltoD1MC.eb over FTP \
                from its mirrored <Lisp> directory, then run the lisp command below (use lisp/M if plain \
                lisp returns to the Executive without loading DoradoLispMC.eb).",
        releases: &[
            release(
                "Chorus",
                "FTP ERIS Dir/c <Lisp>Chorus>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. Uses the February 1983 sysout. Untested.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/chorus/basics")
                .command("lisp {ERIS}<Lisp>Chorus>Basics>LISP.SYSOUT"),
            release(
                "Fugue.4",
                "FTP ERIS Dir/c <Lisp>Fugue.4>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb. \
                Uses the August 1983 sysout; Basics lacks AltoD1MC.eb for return to Alto. Untested.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/fugue.4/basics")
                .command("lisp {ERIS}<Lisp>Fugue.4>Basics>LISP.SYSOUT"),
            release(
                "Fugue.5",
                "FTP ERIS Dir/c <Lisp>Fugue.5>Current> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. Uses LISP.SYSOUT!2 from Current. Untested.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/fugue.5/current")
                .command("lisp {ERIS}<Lisp>Fugue.5>Current>LISP.SYSOUT"),
            release(
                "Fugue.6",
                "FTP ERIS Dir/c <Lisp>Fugue.6>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. At the Lisp prompt, (TIMES 6 7) should return 42.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/fugue.6/basics")
                .command("lisp {ERIS}<Lisp>Fugue.6>Basics>Lisp.sysout"),
            release(
                "Carol",
                "FTP ERIS Dir/c <Lisp>Carol>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. Uses LISP.SYSOUT!1 from September 1984. Untested.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/carol/basics")
                .command("lisp {ERIS}<Lisp>Carol>Basics>LISP.SYSOUT"),
            release(
                "Harmony",
                "FTP ERIS Dir/c <Lisp>Harmony>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. At the Lisp prompt, (PLUS 3 4) should return 7.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/harmony/basics")
                .command("lisp {ERIS}<Lisp>Harmony>Basics>LISP.SYSOUT"),
            release(
                "Intermezzo",
                "FTP ERIS Dir/c <Lisp>Intermezzo>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. Uses LISP.SYSOUT!11 with DORADOLISPMC.EB!3. Untested.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/intermezzo/basics")
                .command("lisp {ERIS}<Lisp>Intermezzo>Basics>LISP.SYSOUT"),
            release(
                "JCAI",
                "FTP ERIS Dir/c <Lisp>JCAI>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. Uses LISP.SYSOUT!4 with DORADOLISPMC.EB!2. Untested.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/jcai/basics")
                .command("lisp {ERIS}<Lisp>JCAI>Basics>LISP.SYSOUT"),
            release(
                "Koto",
                "FTP ERIS Dir/c <Lisp>Koto>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb \
                AltoD1MC.eb. At the Lisp prompt, (EXPT 2 40) should return 1099511627776.",
            )
                .network("1132-lisp")
                .trees("eris/lisp/koto/basics")
                .command("lisp {ERIS}<Lisp>Koto>Basics>LISP.SYSOUT"),
            release(
                "Lyric • Xerox Lisp",
                "Also serve archive/phylum/Lisp as host file drawer phylum / Lisp. Use a 20000D \
                LISP.VIRTUALMEM for big sysouts (15002D fits LISP.SYSOUT!1).\n\
                FTP PHYLUM Dir/c <Lisp>Lyric>Basics> Ret/c Lisp.run Lisp.syms DoradoLispMC.eb AltoD1MC.eb",
            )
                .network("1132-lisp")
                .trees("phylum/lisp/lyric/basics")
                .command("lisp {PHYLUM}<Lisp>Lyric>Basics>LISP.SYSOUT"),
            release(
                "Medley 1.0",
                "Medley lacks Dorado microcode. Using Lyric microcode with a Medley sysout remains \
                unverified.",
            )
                .network("1132-lisp")
                .trees("phylum/lisp/lyric/basics phylum/medley/1.0"),
        ],
    },
    Category {
        title: "Smalltalk",
        setup: "Set Ethernet to Local network services. Put your DSemu Ethernet image in the prefix's boot folder as SmalltalkDorado.eb \
                and add Key: Dorado Microcode 3111 SmalltalkDorado.eb to its BootService.profile. Set Alternate boot to Smalltalk.",
        releases: &[
            release(
                "76 • XM",
                "Convert xmsmall.dsk to a T-80 for Dorado (partition 5) and choose it in Storage. At Executive 12 type Bootfrom xmsmall.boot. Point at \
                a workspace and try 3+4 followed by F4.",
            )
                .media(&[
                    ("CHM disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Alto/disk_images/chm/"),
                ])
                .network("1132-smalltalk"),
            release(
                "76 • Release and QuickSilver",
                "On a T-80 converted from an Alto pack containing the image, try Bootfrom release.boot or Bootfrom \
                QuickSilver.boot. Untested.",
            )
                .network("1132-smalltalk"),
        ],
    },
    Category {
        title: "NetExec and diagnostics",
        setup: "Set Ethernet to Local network services.",
        releases: &[
            release(
                "BCPL and Mesa Net Executive",
                "Choose Alternate boot → NetExec and start. Type ? to list files. Enter MesaNetExec.boot \
                for Mesa.",
            )
                .network("1132-alto"),
            release(
                "DMT",
                "Leave the rigid disk empty, set Alternate boot to Normal and start. The Alto emulator \
                requests boot file 0.",
            )
                .network("1132-alto"),
            release(
                "TestDorado",
                "Set Alternate boot to Test. TestDorado.eb from Pup 3114 stops at 6702.",
            )
                .network("1132-test"),
        ],
    },
    Category {
        title: "Tajo, CoPilot and XDE",
        setup: "",
        releases: &[
            release(
                "Media availability",
                "The PARC and Bitsavers searches found no Dorado installers for these systems. \
                The available Othello belongs to Cedar. See the Cedar card for Iago.",
            ),
        ],
    },
];
