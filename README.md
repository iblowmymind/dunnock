# Dunnock

Dunnock is a multisystem emulator for some machines built by Xerox PARC in Rust.

## Status

| Machine | State |
|---|---|
| 8010(/1108/1109) (Dandelion) | Working. Serial and LSEP incomplete. Tempest drives pending. |
| 6085(/1186) (Daybreak) | Working. SPO pending. Tape drive pending. |
| 6085-2 (Duke) | Working. SPO and PCX pending. Tape drive pending. |
| XGV-PC ViewBoard I / II / III | Working: the network Installer, floppy installation and XWS 3.2 start. Serial, parallel and the 19-inch display's hardware cursor lightly tested. |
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
- 80 and 300MB Trident disks (T-80, T-300) on the 8010's large-disk controller, up to four drives, pre-formatted as the diagnostics format them
- Serial console windows: set any serial or printer port to `console`
- Headless 8010 servers, run from the TTY console
- Fixes for loading the Cedar microcode on the 8010
- RS-232 serial support
- 6085 and 6085-2
- XGV-PC ViewBoard I, II (ISA) and III (Micro Channel), with the PC side (TCALLEE) re-implemented: virtual disk, floppies, Ethernet, keyboard, mouse, display, serial and parallel
- Dorado and Dolphin
- LPO printing and SPO scanning for 6085 for local laser printing to a 4045 and scanning from a 7650
- PC Emulation board for 6085, featuring the 80186. Boots to DOS 3.10 with VP PC Emulation 2.0
- NetHub network support (Npcap network support WIP) + Built-in XNS and Pup services (boot, file, time, authentication)
- Read/write IMD, DMK and raw floppy disk image support

## Changelog 

**Unreleased**
- Add the 8010 large-disk (Trident) controller with T-80 and T-300 drives; the Large Capacity Disk Diagnostic's Format Disk, Confidence Test and Physical Volume Scavenger pass on both
- Add up to four Trident drives on the 8010: choose Rigid disk or Trident disks in Storage settings (`--trident N PATH` on the command line)
- 8010 Trident timing follows the hardware: the large-disk board's extended 10-click round (three disk clicks in ten) and double-buffered data registers
- Network Services 11.2 installs on and boots from a Trident disk, run from the TTY console: the large-disk board reports firmware enable in KTest, which the boot PROM waits on
- Bad Page Utility (log, display, rewrite) verified on the T-300
- The 8010's printer-port TTY delivers typed input at the line's pace, one character per millisecond
- Name the 8010's Q2040 the 42MB disk, as Xerox's service manual does
- Add `console` serial links, shown in terminal windows (ported from VSEmu)
- Add headless operation for the 8010
- Add XGV-PC ViewBoard I, II and III, each with its own installation disk's microcode and germ
- Network-boot the XGV-PC Installer from Dodo or the local network services (SPP boot); Machine ▸ Alternate Boot picks TCALLEE's D, F or E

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

- Npcap networking
- NS file, auth (maybe mail and print?) for local services
- Pup (Grapevine) mail for local services
- Alto tape controller and Spruce page output
- Dolphin RS-232 and printer support
- Dorado diagnostics and Cedar 5.2 boot
- 8010 finish serial and LSEP
- 8010 Tempest drive support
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
