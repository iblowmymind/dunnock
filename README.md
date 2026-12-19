# Dunnock

Dunnock is a multisystem emulator for computers built by Xerox, written in Rust.

## Status

| Machine | State |
|---|---|
| 8010(/1108/1109/8000 Services) (Dandelion) | Working. Serial (RS232C/RS366) and LSEP laser printer modelled from the IOP sources, not yet tried with guest software. |
| 6085(/1186) (Daybreak) | Working. SPO pending. Tape drive pending. |
| 6085-2 (Duke) | Working. SPO and PCX pending. Tape drive pending. |
| XGV-PC ViewBoard (I/II/III) | Working. |
| 1132 (Dorado) | Working. |
| 1100 (Dolphin) | Working. RS-232 and printer pending. |
| Alto (I/II XM) | Working. Tape drive and Spruce printer pending. |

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

You can grab a prebuilt release from the [Releases](https://github.com/iblowmymind/dunnock/releases) page for your platform.

### Build from source

Ensure you have a reasonably up-to-date [Rust toolchain](https://rust-lang.org/tools/install/) installed
and run `cargo build --release`, or see the packaging scripts under `scripts/`.

## Usage

### Running software

You can follow the instructions in a machine's Settings page to get all kinds of software up and running.

### Features

Dunnock offers some new and exciting features:
- Machine manager
- Pre-formatted (NOT PARTITIONED!) disks upon creation, so you no longer need to go through diagnostics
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
- Networking through a Dodo NetHub or a host Ethernet adapter (Npcap / libpcap) + Built-in simple XNS and Pup services (boot, file, time, authentication)
- Read/write IMD, DMK and raw floppy disk image support

## Changelog 

**Unreleased**
- A disk image is used by one running machine at a time; a second machine is told it is in use
- If a disk cannot be saved at reset, power-off or quit, the machine stays on and asks first; failures used to go unseen
- An emulation failure saves the machine's disks before stopping
- Pausing a machine no longer times out its network connections or cuts a print job in two
- A NetHub or host adapter that goes away is reconnected when it is back; slow serial peers are no longer disconnected
- Keys held when a dialog opens or the window loses focus are released in the guest
- Changes made from a machine's window (floppy, disks, boot) are kept when Settings is applied
- Each machine has its own scanner glass
- A long line ending in a tab no longer hangs a `printer` port
- Floppies saved as IMD never replace another file, and the configuration follows them
- Storage ▸ Convert Alto Pack makes an Alto pack (.dsk or .bfs) into a Dorado T-300 (partition 19), Dorado T-80 (partition 5) or Dolphin SA4000 disk image, from any machine's menu. It replaces importing an Alto pack chosen as the Dorado's or Dolphin's rigid disk

**v1.2.0 (12/19/2026)**
- Add 8010 Trident support (T-80, T-300)
- Add 8010 Serial console support and emulator built-in console - this coupled with Trident lets the 8000 Services 11.2 software boot and run! (Connectivity currently untested; File, Mail, Print etc. services not included in media)
- Add XGV-PC hardware (ViewBoard I, II, III) and XGV-PC software + integrations - must be installed over network as Floppy #2 is missing from the set
- Host ethernet (Npcap/libpcap) support for 3Mb/10Mb ethernets (3Mb is wrapped in 10Mb like ContrAlto)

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

- NS file, auth (maybe mail and print?) for local services
- Pup (Grapevine) mail for local services
- Alto tape controller and Spruce page output
- Dolphin RS-232 and printer support
- Dorado diagnostics and Cedar 5.2 boot
- 8010 serial and LSEP: try them with RS232C software and a Services print server
- 6085 Tape drive support
- 6085 finish SPO: scanning software to test with (none found yet) and the second part of the diagnostics scanner loopback

## Acknowledgments

Dunnock is licensed under the MIT license, see `license`.

"Xerox", "XSoft", "ViewPoint" and "GlobalView" are trademarks of Xerox Corporation, © Xerox Corporation and XSoft. This project is not affiliated with or endorsed by Xerox.

Special thanks to [Darkstar](https://github.com/livingcomputermuseum/Darkstar),
[Darkstar-doovke](https://github.com/techfury90/Darkstar/tree/doovke), [ContrAlto](https://github.com/jdersch/Contralto2),
[xerox-dorado](https://github.com/alanswx/xerox-dorado) for providing references to test against,

and [Bitsavers](https://bitsavers.org) and the [Computer History Museum](https://computerhistory.org) for providing software and documentation
for all the machines, this would not be possible without them!
