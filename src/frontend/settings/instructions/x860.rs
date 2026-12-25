//! Settings ▸ Instructions for the 860: the text of each topic.

use super::{release, Category};

const MEDIA_SET_1: (&str, &str) = ("system discs", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/860/set_1/");
const MEDIA_SET_2: (&str, &str) = ("software 6.0 to 6.3", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/bits/Xerox/860/Xerox860Set2/");
const MEDIA_ETHERNET: (&str, &str) = ("Ethernet master disc", "https://compu85.net/stuff/xerox/860/");
const MEDIA_MANUALS: (&str, &str) = ("manuals", "https://ftp.mirrorservice.org/sites/www.bitsavers.org/pdf/xerox/860/");

pub(super) const CATEGORIES: &[Category] = &[Category {
    title: "Word processing",
    setup: "The machine runs from its floppy discs. Use copies: it writes to the system disc as you work.",
    releases: &[
        release(
            "System disc 6.3",
            "Put SystemDisc6.3.imd in the left drive, then a document disc in the right one if you have it.\n\
            Type the date as six digits (month, day, year) and press ACCPT (\\). Press ACCPT again to load Word Processing.\n\
            Click in the picture to move the cursor with the mouse, or use the arrow keys. MARK, PARA, LINE, WORD and CHAR (F8 to F12) \
            choose what is under the cursor.\n\
            To print, press CODE+7 (Ctrl+7) on the Activity Page, then ACCPT, then CODE+PARA (Ctrl+F9). The document comes out as a print job.\n\
            Help → Keyboard shows every key. STOP is Escape and PAGE is Page Up.",
        )
        .media(&[MEDIA_SET_2, MEDIA_MANUALS])
        .command("dunnock --type 860 --floppy SystemDisc6.3.imd"),
        release(
            "Making a disc for documents",
            "Start the system disc and choose Storage → Right → New Disk → 8-inch, double-sided for a blank disc in the right drive.\n\
            Type the date, then press PAGE (Page Up) for the utilities and ACCPT for INITIALIZE.\n\
            Press PARA (F9) to choose the right drive, ACCPT to go on, and ACCPT again when it asks if you are sure. \
            Type a name for the disc and press ACCPT. When it is done, press STOP and then CODE+0 (Ctrl+0).",
        )
        .media(&[MEDIA_SET_2]),
        release(
            "Other system discs",
            "DM433.IMD is the system disc of another machine. The machine takes on the identity of the system disc it starts, \
            because a system disc works only on the machine it was made for.\n\
            The 250 Word Processing Master discs start too, and ask for the disc to be created.\n\
            DM433.IMD was made for the partial-page screen: choose it in Settings → System.\n\
            DM439.IMD (diagnostics) stops: it needs the boot ROM, and no copy of that is known.",
        )
        .media(&[MEDIA_SET_1, MEDIA_SET_2]),
        release(
            "Codes on the diagnostic panel",
            "The MP figures in the status bar are the panel under the cover of the on/off switch. 0000 is normal, and 9999 means \
            the diagnostics have passed.\n\
            E1xx: something on the disc is not understood. E3xx: nothing on it can be read. E4xx: it was not written properly. E5xx: it is not \
            a system disc. E6xx: it is not a diagnostic disc. E7xx: a problem with the disc.\n\
            E2xx, E8xx and E9xx: a hardware fault.",
        )
        .media(&[MEDIA_MANUALS]),
    ],
}, Category {
    title: "Ethernet",
    setup: "Set Ethernet to Local network services. The 860 then has Drongo's file drawers, printers and mail.",
    releases: &[
        release(
            "Making an Ethernet system disc",
            "Make a disc for documents first, as above, but choose 8-inch, single-sided. It becomes the system disc.\n\
            Start the Ethernet master disc in the left drive with the new disc in the right one, and type the date. \
            On the page DISC CREATION AND MODIFICATION, LINE (F10) moves and CHAR (F12) changes: set COMMUNICATIONS MODE to ETHERNET, then press ACCPT.",
        )
        .media(&[MEDIA_ETHERNET]),
        release(
            "Logging on",
            "Set up the server as in Drongo above, and choose Enable for Print and Mail Service as well. In Print Service \
            use Add Printer…, and in Mail Service use Add Mailbox… for the user.\n\
            The clocks have to agree: in Configuration set Clock Offset to -29y, and type the date of that day in 1997 on \
            the 860.\n\
            Start the Ethernet system disc and press CODE+8 (Ctrl+8) to log on, with the user's full name (Name:Domain:Organization) and password.\n\
            CODE with a digit picks what the menu shows: 3 the Print Service, 4 the File Service, 5 the Mail Service. \
            LINE (F10) chooses a row and ACCPT opens it. COPY (F5), then CODE with a digit, sends a document there.",
        ),
    ],
}];
