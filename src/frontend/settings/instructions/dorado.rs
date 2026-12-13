use super::{release, Category};

pub(super) const CATEGORIES: &[Category] = &[
    Category {
        title: "Alto OS and Mesa",
        setup: "Enable Pup boot. Set Power-on keys and Partition key to None.",
        releases: &[
            release(
                "Alto OS 20/16 • Mesa 6",
                "In Storage choose a fresh Mesa6-14.bfs copy from Indigo BasicDisks, partition 19. Start \
                to create the Trident image. At Executive 12 enter ? or compiler charIOPack.",
            )
                .network("1132-alto")
                .trees("--shallow --match 'Mesa6-14.bfs!*' indigo/basicdisks"),
            release(
                "Alto disk packs",
                "Select a copy of games, bcpl, nonprog or diag in Storage. Leave the pack in partition 19 \
                and start. Music and Animation launch their own programs. bravox54 stops in Swat.",
            )
                .network("1132-alto"),
        ],
    },
    Category {
        title: "Cedar",
        setup: "Select 4 MW, DispY + DispM, Large format and a blank Alto/Pilot T-300. Enable Pup boot. \
                Choose NetExec (Backspace + quote), Partition key None.",
        releases: &[
            release(
                "6.1 • BasicCedar and Iago",
                "Enable Pup FTP. Point Ivy / CedarUser at a writable empty folder. Enable Grapevine and \
                add CedarUser.pa with your password.\nStart and enter NetCedar, then Cedar. Wait through \
                MP 812. Log in, answer N for automatic initialization and enter Iago.\nEnter set p before \
                each mapping — Cedar Cyan Cyan, User Ivy Ivy, Fonts $ Cyan. Check list p. Enter create u, \
                accept 0 Alto partitions, answer N twice and accept 32000 VM pages. Y erases RD0.\nT-300 \
                disk checks passed. On a T-80, BringOver stopped at MP 815 (Germ remote debugger). The desktop remains unverified. \
                The archive lacks XC1-2-2-Fonts.df.",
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
        setup: "Use 4 MW, Large format, Pup boot and Pup FTP. Start with a fresh Mesa6-14.bfs from the \
                Alto OS card. Leave Power-on keys at None.\nBefore first start extend the Alto file system \
                onto a second drive under Storage → Alto pack import. Set Lisp.VirtualMem to max. Add \
                comma-separated paths to copies of Lisp.run, DoradoLispMC.eb and AltoD1Mc.eb without \
                !versions. Share the folder containing the copied LISP.SYSOUT as volume SYSOUT. Run the \
                Lisp command at the Alto Executive.",
        releases: &[
            release(
                "Chorus",
                "Select the February 1983 sysout. Untested.",
            )
                .network("1132-alto")
                .trees("eris/lisp/chorus/basics")
                .command(LISP),
            release(
                "Fugue.4",
                "Use the August 1983 sysout. The Basics directory lacks AltoD1Mc.eb for return to Alto. \
                Untested.",
            )
                .network("1132-alto")
                .trees("eris/lisp/fugue.4/basics")
                .command(LISP),
            release(
                "Fugue.5",
                "Use LISP.SYSOUT!2 from Current. Untested.",
            )
                .network("1132-alto")
                .trees("eris/lisp/fugue.5/current")
                .command(LISP),
            release(
                "Fugue.6",
                "Use Lisp.sysout!1. At the Lisp prompt, (TIMES 6 7) should return 42.",
            )
                .network("1132-alto")
                .trees("eris/lisp/fugue.6/basics")
                .command(LISP),
            release(
                "Carol",
                "Use LISP.SYSOUT!1 from September 1984. Untested.",
            )
                .network("1132-alto")
                .trees("eris/lisp/carol/basics")
                .command(LISP),
            release(
                "Harmony",
                "Use the mirrored Harmony Basics files. At the Lisp prompt, (PLUS 3 4) should return 7.",
            )
                .network("1132-lisp")
                .command(LISP),
            release(
                "Intermezzo",
                "Use LISP.SYSOUT!11 with DORADOLISPMC.EB!3. Untested.",
            )
                .network("1132-alto")
                .trees("eris/lisp/intermezzo/basics")
                .command(LISP),
            release(
                "JCAI",
                "Use LISP.SYSOUT!4 with DORADOLISPMC.EB!2. Untested.",
            )
                .network("1132-alto")
                .trees("eris/lisp/jcai/basics")
                .command(LISP),
            release(
                "Koto",
                "Use LISP.SYSOUT!15. At the Lisp prompt, (EXPT 2 40) should return 1099511627776.",
            )
                .network("1132-alto")
                .trees("eris/lisp/koto/basics")
                .command(LISP),
            release(
                "Lyric • Xerox Lisp",
                "Use Koto’s Lisp.run with Lyric microcode and LISP.SYSOUT!1. Verified to XCL Exec.",
            )
                .network("1132-alto")
                .trees("phylum/lisp/lyric/basics eris/lisp/koto/basics")
                .command(LISP),
            release(
                "Medley 1.0",
                "Medley lacks Dorado microcode. Using Lyric microcode with a Medley sysout remains \
                unverified.",
            )
                .network("1132-alto")
                .trees("phylum/lisp/lyric/basics phylum/medley/1.0"),
        ],
    },
    Category {
        title: "Smalltalk",
        setup: "Enable Pup boot. Put your DSemu Ethernet image in the Boot folder as SmalltalkDorado.eb \
                (Pup 3111). Select Power-on key S.",
        releases: &[
            release(
                "76 • XM",
                "Import xmsmall.dsk into partition 5. At Executive 12 type Bootfrom xmsmall.boot. Point at \
                a workspace and try 3+4 followed by F4.",
            )
                .media(&[
                    ("CHM disks", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/Alto/disk_images/chm/"),
                ])
                .network("1132-smalltalk"),
            release(
                "76 • Release and QuickSilver",
                "On a partition 5 Alto pack containing the image, try Bootfrom release.boot or Bootfrom \
                QuickSilver.boot. Untested.",
            )
                .network("1132-smalltalk"),
        ],
    },
    Category {
        title: "NetExec and diagnostics",
        setup: "Enable Pup boot.",
        releases: &[
            release(
                "BCPL and Mesa Net Executive",
                "Choose Power-on keys → NetExec and start. Type ? to list files. Enter MesaNetExec.boot \
                for Mesa.",
            )
                .network("1132-alto"),
            release(
                "DMT",
                "Leave the rigid disk empty, set Power-on keys to None and start. The Alto emulator \
                requests boot file 0.",
            )
                .network("1132-alto"),
            release(
                "TestDorado",
                "Choose Power-on key T. TestDorado.eb from Pup 3114 stops at 6702.",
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

const LISP: &str = "lisp {DUNNOCK}<SYSOUT>LISP.SYSOUT";
