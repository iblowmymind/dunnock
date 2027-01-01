<p align="center">
  <img src="packaging/icon.svg" alt="Dunnock logo" width="128" height="128">
</p>

<h1 align="center">Dunnock</h1>

<p align="center">
Dunnock is a multisystem emulator for computers built by Xerox.
</p>

## Status

| Machine | State |
|---|---|
| 8010(/1108/1109/8000 Services) (Dandelion) | Working. RS-232 untested. |
| 6085(/1186) (Daybreak) | Working. SPO pending. Tape drive pending. |
| 6085-2 (Duke) | Working. SPO and PCX pending. Tape drive pending. |
| XGV-PC ViewBoard (I/II/III) | Working. |
| 1132 (Dorado) | Working. |
| 1100 (Dolphin) | Working. Printer pending. RS-232 untested. |
| 860 | Working, with printer and Ethernet. Telephone lines pending. No boot or character ROM known. |
| Alto (I/II XM) | Working. Tape drive pending. Dover printing and EIA serial untested. |

### Screenshots

<details>
<summary>Click to expand</summary>

ViewPoint 2.0 on the 6085
![ViewPoint 2.0 on the 6085](docs/img/6085-vp2-pce.png)

Interlisp-D Medley 1.1 on the 6085
![Interlisp Medley 1.1 on the 6085](docs/img/6085-medley.png)

Interlisp-D Carol on the Dolphin
![Interlisp-D Carol on the Dolphin](docs/img/dolphin-interlisp-carol.png)

Interlisp-D Fugue on the Dorado
![Interlisp-D Carol on the Dorado](docs/img/dorado-interlisp-fugue6.png)

Smalltalk-80 DV6 on the 6085
![Smalltalk-80 DV6 on the 6085](docs/img/6085-st80.png)

Smalltalk-76 on the Dorado
![Smalltalk-76 on the Dorado](docs/img/dorado-st76.png)

Cedar 6.1 on the 8010
![Cedar 6.1 on the 8010](docs/img/8010-cedar-6.1.jpg)

Alto Executive on the Dorado
![Alto Executive on the Dorado](docs/img/dorado-alto-exec.png)

Alto Invaders on the Dorado
![Alto Invaders on the Dorado](docs/img/dorado-invaders.png)

</details>

## Running

You can grab a prebuilt release from the [Releases](https://github.com/iblowmymind/dunnock/releases) page for your platform. The `nightly` pre-release there is built from the newest commit on main that passes its tests.

### Build from source

Ensure you have a reasonably up-to-date [Rust toolchain](https://rust-lang.org/tools/install/) installed
and run `cargo build --release`, or see the packaging scripts under `scripts/`.

### In a web page

See [docs/web.md](docs/web.md).

## Usage

### Running software

You can follow the instructions in a machine's Settings page to get all kinds of software up and running.

### Features

Dunnock offers some new and exciting features:
- Machine manager
- Pre-formatted (unpartitioned) disks upon creation, so you no longer need to go through diagnostics
- 29Mb disk for 8010
- 80 and 300MB Trident disks
- Serial console windows and headless 8010
- Fixes for loading the Cedar microcode on the 8010
- RS-232 serial support
- 6085 and 6085-2
- XGV-PC ViewBoard I/II (ISA)/III (Micro Channel) with PC services
- Dorado and Dolphin
- LPO printing and SPO scanning for 6085 for local laser printing to a 4045 and scanning from a 7650
- PC Emulation board for 6085, featuring the 80186, boots to DOS 3.10 with VP PC Emulation 2.0
- Networking through a Dodo NetHub or a host Ethernet adapter (Npcap / libpcap)
- Built-in [Drongo](https://github.com/iblowmymind/drongo) XNS and Pup services
- Read/write IMD, DMK and raw floppy disk image support, new blank floppies

## Changelog 

**v1.4.0 (01/01/2027)**
- Add Dunnock for web pages, to embed a machine behind a play button (see docs/web.md)
- Update Drongo to 1.2.0
- Add SSH ports, IBM 3270 hosts and Star's Copy to Floppy disks to Drongo Manager
- Corrections to Dolphin and Dorado instructions

**v1.3.1 (12/27/2026)**
- Update Drongo to 1.1.1
- Open and print Star 5 documents, ViewCards and books from Drongo's web client
- Add clock offsets for individual workstations to Drongo

**v1.3.0 (12/26/2026)**
- Add Xerox 860 word processor, with printer and Ethernet
- Add new blank floppies under Storage
- Add Drongo's web client, web Manager and internet mail
- Replace speed cap with a speed limit slider (saved machines go back to 100%)
- Rework 6085 and 8010 keyboards to match GVWin, show each machine's own under Help > Keyboard
- Send desktop shortcuts to the machine while the mouse is captured
- Fix 8010 disks (29 MB ones must be made again), 8010 and ViewBoard clocks, Alto disks on Dolphin, boot presets on Windows

**v1.2.1 (12/24/2026)**
- Move local services to Drongo
- Add Boot Button menu for Dorado
- Add Edit > Type Clipboard Text
- Add ViewPoint RemoteCom over the 6085 serial port
- Add Alto Dover, HyType and Versatec printers (untested)
- Add Dolphin and Dorado color displays, Alto and Dolphin serial ports (untested)
- Fix 8010 network issues, 6085 pointer in ViewPoint 1.0, extra console window on Windows

**v1.2.0 (12/19/2026)**
- Add 8010 Trident disks and serial consoles (8000 Services 11.2 boots!)
- Add 8010 serial port and LSEP Raven laser printer
- Add ViewBoard I, II, III (XGV-PC) machines
- Add host Ethernet via Npcap/libpcap
- Add Storage > Convert Alto Pack
- Add alternate boot menu for all machines
- Save running machines as they go, and ask before losing disk changes
- Fix network, serial, printer and keyboard issues

**v1.1.1 (12/16/2026)**
- Add Leaf file service for Interpress file access (under Pup)

**v1.1.0 (12/13/2026)**
- Add machine manager GUI, significantly rework configurations and add multiple machines
- Add Alto, Dolphin and Dorado machine types
- Add basic local network services (Pup file, Pup & NS boot, Pup auth, Pup & NS time)
- Add software installation instructions for each machine under Settings (suggestions and corrections welcome!)

**v1.0.3 (12/11/2026)**
- Corrections to Dandelion IOP clock speeds, implement dumpmem command
- Finish up LPO and SPO

**v1.0.2 (12/11/2026)**
- Fix Cedar microcode under Dandelion

**v1.0.1 (12/07/2026)**
- Build fixes

**v1.0.0 (12/07/2026)**
- Initial release

## Roadmap

- Alto tape controller
- Alto Dover printing and EIA serial testing w/ Spruce and a serial program
- Dolphin printer support and RS-232 testing w/ a terminal program
- Dorado diagnostics sweep
- 6085 Tape drive support (no software)
- 6085 finish SPO (no software) and the second part of the diagnostics scanner loopback

## Acknowledgments

Dunnock is licensed under the MIT license, see [LICENSE](LICENSE).

"Xerox", "XSoft", "ViewPoint" and "GlobalView" are trademarks of Xerox Corporation, © Xerox Corporation and XSoft. This project is not affiliated with or endorsed by Xerox.

Special thanks to [Darkstar](https://github.com/livingcomputermuseum/Darkstar),
[Darkstar-doovke](https://github.com/techfury90/Darkstar/tree/doovke), [ContrAlto](https://github.com/jdersch/Contralto2),
[xerox-dorado](https://github.com/alanswx/xerox-dorado) for providing references to test against,

and [Bitsavers](https://bitsavers.org) and the [Computer History Museum](https://computerhistory.org) for providing software and documentation
for all the machines, this would not be possible without them!
