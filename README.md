# Dunnock

Dunnock is an emulator for the Xerox **8010** ("Dandelion", also sold as the
1108), **6085** ("Daybreak", internally "Dove"; also the 1186) and **6085-2**
("Duke") workstations, written from scratch in Rust.

## Status

| Machine | State |
|---|---|
| 8010 Dandelion | Boots ViewPoint from rigid disk to the desktop, passes the power-on diagnostics (including the RTC test), boots the 8" installer floppy; Interlisp-D and XDE packs boot as well. |
| 6085 Daybreak | Installs ViewPoint 2.0 from its floppies and boots it from the rigid disk to the desktop's Workstation Administration window; runs the boot ROM's self-tests and boot-icon selection (15" and 19" monitors), the Offline Diagnostics (including the System Configuration Utility and the rigid disk Formatter), and the Medley 1.1 installer and Lisp System Tool (Tajo 12.3), which loads the Lisp sysout from its 15 floppies, and boots that Lisp volume to the Medley Exec; installs and runs XSIS Smalltalk-80 DV6 under XDE/Tajo (see [docs/6085-software.md](docs/6085-software.md)); with the PC option board, ViewPoint's PC Emulation boots MS-DOS 3.10 ([docs/6085-pce.md](docs/6085-pce.md)). |
| 6085-2 Duke | Boots its own IOP-2 ROM (built from the Xerox sources), runs the 6085-2 XWS 3.0 installer (6085-2 menus, Pilot 15), partitions a labelless Pilot 15 pack and installs XWS from the Basic Workstation floppies; see [docs/6085-II.md](docs/6085-II.md). |

![ViewPoint 2.0 on the emulated 6085](docs/img/6085-viewpoint-2.0.png)

Hardware notes, inventories and the emulation status of each machine are in
[docs/](docs/): `8010-hardware.md`, `8010-inventory.md`,
`8010-darkstar-gaps.md`, `6085-hardware.md`, `6085-inventory.md`,
`6085-emulation-status.md`, `6085-configuration.md`, `6085-rigid-disks.md`,
`6085-software.md` (installing ViewPoint and Medley), `6085-pce.md` (the PC
Emulation option board), `6085-II.md` and `sources.md`.

### What is emulated

**8010:** the CP (four AM2901 slices, 4K-word writable control store, eight
microcode tasks with click/round scheduling, instruction buffer, stack, error
traps), the Intel 8085 IOP (RST5.5 from CPAttn, RST7.5 from the floppy) with
its 8257 DMA, WD1797 floppy controller (including Read Address, Read Track and
multiple-record transfers) and 8" drive, keyboard/mouse latches, TOD clock,
maintenance panel, beeper, the SA1000/Quantum rigid disk (SA1004, Q2040,
Q2080) and the SA4000-interface SA4008 (29 MB), the display controller, the 10 Mb Ethernet controller and the LSEP
print-server wakeup chain (opt-in).

**6085:** the Daybreak Mesa processor (Dandelion-derived microengine, 4K, 8K
or 16K of control store as configured, MAPA-based map, interrupt register,
Mesa-bus 8254 timer), the 80186 IOP with its integrated peripherals, three
8259s, the 8254, the 93C46 configuration EEPROM, the 8251 keyboard/mouse
UART, the 8274 RS232C controller (port A linked to the host), the 8255
debugger port (registers), the 8272 floppy controller (360 KB and 1.2 MB),
the rigid disk controller (8X305/AM2942, DCB interface, two-sector FIFO, DMA
status) with all 36 drive types of the System Configuration Utility, the
82586 Ethernet coprocessor, the DCM display controller with its hardware
cursor and software reset, the memory controllers' parity logic and status
registers, the reset-control register, the speaker, and memory sized by the
configuration.  The **PC Emulation option board** is emulated too, rebuilt
from the software that drives it (see [docs/6085-pce.md](docs/6085-pce.md)):
a second 80186 sharing the IOP's bus, its I/O trapper, NMI-completed INs, the
PC's 8259 and 8254, and the display trapper. With ViewPoint 2.0's PC
Emulation the PC runs its Phoenix BIOS and boots MS-DOS 3.10 from the floppy
drive in the PC Emulator window.  The LPO
and SPO laser printer options can be chosen in the configuration (the SPO
excludes the LPO and needs the 8K control store), and an SPO adds a scanner
glass to the File menu, but neither board is emulated: their registers and
the 4045 driver software do not survive.  Not emulated either: the cartridge
tape and colour display, for which no register documentation survives.  See
[docs/6085-emulation-status.md](docs/6085-emulation-status.md) for the
item-by-item list.

The 6085's keyboard and mouse share a **9600 bps** serial link.  Dunnock models
that rate: keyboard bytes and mouse reports are paced at one character per
1.04 ms through the 8251, and host mouse motion is coalesced into a single
report while the link is busy, so continuous mouse movement cannot flood the
IOP with input interrupts.

## Building

```
cargo build --release
```

The windowed front end uses egui/eframe (OpenGL) and cpal for the beeper
(`libasound2-dev` on Debian/Ubuntu).  To build without it:
`cargo build --release --no-default-features` (headless only).

## Running

```
dunnock                          # the window, with the saved configuration (8010 by default)
dunnock -config star.cfg -start  # another configuration, started at once
```

Like Darkstar, Dunnock opens its window stopped; **File ▸ Start** runs the
machine and **File ▸ Reset** power-cycles it with the current
configuration.  The File menu also holds **Alternate Boot** (8010 AltBoot
sequences; 6085 boot icons), **Floppy Disk** (Load, Unload, Write Protect),
**Hard Disk** (Load, New, Unload), **Configuration…**, **Full Screen** and
**Save Screenshot**; on macOS these menus are in the system menu bar.  The
status bar shows the run state and speed (and on the 8010 the
maintenance-panel code; the 6085 shows its codes on the display).  Menus
and status bar follow the host's light or dark theme, and the window fits
itself to the display size whenever the guest or the scale changes it.

Click the display to capture the mouse and keyboard; press **Ctrl+Alt**
(**Cmd+Alt** on macOS) to release them.  The machine runs on its own
thread, so it keeps running at full speed while the window is covered,
minimised or in the background.

### Configuration

Settings live in a configuration file: the one given with `-config`, else
`dunnock.cfg` in the current directory, else `~/.config/dunnock/dunnock.cfg`.
The **Configuration** dialog edits it (tabs System, Ethernet, Display, Time,
and for the 6085 the System Configuration settings); command-line options
override it for one run.

```
[system]
type = 6085                  # 8010, 6085 or 6085-II
memory = 768                 # 8010 memory in KW (128..1792; above 768 = XSIS 1108 MCC-P2)
control_store = 4            # 8010 control store in K words: 4, or 8/12/16 for the extended CP (CPE)
host_id = 00:00:aa:01:23:45  # Ethernet address / processor ID
throttle = true
[disks]
rigid = vp.rd
floppy = install1.imd
[time]
mode = offset                # host (host local time), offset, fixed
offset = -28y                # signed y mo d h m s; -28y keeps weekdays (Y2K)
date_time = 1987-12-04 10:00:00   # used by mode = fixed
[serial]
rs232 = listen:2323          # RS232C (6085 port A; 8010 comm option): none, printer[:PAPER], 4045[:PAPER], listen:PORT, connect:HOST:PORT, file:PATH
dce = printer                # local printer port (6085 DCE port, 8010 printer port): same choices
[6085]
disk_type = auto             # or a key from --list-disk-types
installed_memory = auto      # memory fitted; 'memory' is what the EEPROM describes
memory = 3.7                 # 1.1 1.6 2.1 2.6 3.2 3.7 (MB)
display_large = true         # 19" (false = 15")
keyboard = us
boot_device = rigid
pc_board = true              # PC Emulation option board
option1 = none               # lp (LPO) or sp (SPO, which also needs control_store = 8k)
...
```

**6085 system configuration.** On a real 6085 these settings live in a 93C46
EEPROM and are edited with the Offline Diagnostics' System Configuration
Utility.  Dunnock builds the EEPROM (with its checksum) from the `[6085]`
section at power-up, so no diagnostics run is needed; every field the utility
offers is there (boot device and icons, boot diagnostics, display, floppy and
tape drives, keyboard, memory size, option boards, rigid disk type, virtual
memory, control store, hardware version, RAM bad pages).  The emulated
hardware follows the memory size and monitor size.  `--eeprom FILE` uses a
dumped EEPROM image instead.

**Printing.** Every emulated printer feeds one pipeline: a serial port set to
`printer` (or `printer:A4`, `printer:Legal`, ...) acts as a draft or
daisy-wheel printer (the 8010's draft printer on the IOP's printer port, the
6085's local draft and character printers on the DCE port; both are
`[serial] dce`, which defaults to `printer`). `4045` (or
`4045:A4`, ...) is a Xerox 4045 Laser CP on its serial interface in Diablo 630
emulation, the printer ViewPoint's Local Character Printing 630 drives: it
places characters by position (HMI/VMI, half-line feeds, absolute tabs,
overstrikes) with underline and bold, answers the 630's ETX/ACK handshake and
status requests, and understands the 4045's job commands.  Pages become a PDF
at the job's paper size, and the system print dialog opens (macOS, Windows),
where the user prints it or saves it as a PDF; the temporary PDF is deleted
afterwards. Where there is no system print dialog (Linux, headless runs) the
PDF is saved on the Desktop.

**Scanner.** With an SPO configured, **File ▸ Scanner ▸ Place Page** puts the
first page of a PDF (rendered with poppler's `pdftoppm`, or `sips` on macOS)
or a PBM, PGM or BMP image on the scanner glass at 300 dpi.

**New disks.** `dunnock --new-disk TYPE PATH` (or **Hard Disk ▸ New**)
creates a rigid disk exactly as the machine's own diagnostics formatter
leaves it, so the ViewPoint, XDE or Lisp installer can partition it at once;
no diagnostics run is needed.

* **8010** (sa1004, q2040, q2080): every track formatted with the 8010
  Storage Diagnostic 8.0's last test pattern, cylinder 0 rewritten with the
  physical volume "Rd0" and an empty bad page table (word-for-word what its
  Format command writes, apart from the volume's unique ID). The sa4008
  gets the same fields in its 28 sectors of 320 words; the 29 Megabyte
  Storage Diagnostic's Fault Analysis passes on it and the ViewPoint 2.0
  installer partitions it.
* **6085** (all 36 types of the System Configuration Utility): every page
  formatted with free-page labels, the physical volume "RD0", an empty bad
  page table and the self-describing-disk page (its two type-specific
  words measured on ST212, TM703 and ST213; the ST212's values elsewhere).

`--list-disk-types` lists them all: 8010 SA1004 (10 MB), Q2040 (40 MB),
Q2080 (80 MB), SA4008 (29 MB); 6085 from the 10 MB ST212 to the 190 MB XT2190, and the Fuji
Xerox list.

### Command line

`dunnock --help` lists every option.  The main ones:

* `-config FILE`, `-rompath DIR`, `-start` (as Darkstar)
* `--type 8010|6085|6085-II`, `--hd PATH`, `--floppy PATH`, `--memory KW`,
  `--host-id ID`, `--net none|nethub:HOST:PORT`, `--tod host|OFFSET|DATE`,
  `--boot DEVICE`, `--disk-type T`, `--fast`
* `--set SECTION.KEY=VALUE` (any configuration key), `--save-config`,
  `--print-config`, `--list-disk-types`, `--new-disk TYPE PATH`

### Headless runs and automation

```
dunnock --type 6085 --hd vp.rd --floppy installer.imd --boot floppy --headless \
        --seconds 0 --type-text '\n@110' --screenshot out.png --shot-every 30
```

`--type-text TEXT@T`, `--key NAME@T` and `--swap PATH@T` schedule input at
emulated time T; `--seconds 0` runs until `quit` arrives on stdin.  While
running (headless or windowed), stdin accepts:

```
floppy PATH      insert a floppy        eject            remove it
type TEXT        type text (\n=Return)  key NAME         press a key
mouse DX DY      move the mouse         click [BUTTON]   click a button
press [BUTTON]   hold a button down     release [BUTTON] let it go
keydown NAME     hold a key down        keyup NAME       let it go
screenshot PATH  save the screen        reset            power-cycle
status           show status            quit             save and exit
dumpmem PREFIX   write memory images    peek SEG:OFF LEN show 6085 IOP memory (hex)
```

With `--seconds 0`, the end of stdin saves the disks and exits, as do SIGINT
and SIGTERM in any mode.

On the 6085 a floppy change leaves the drive empty for three seconds, as an
operator would, so the guest notices the change.

Debugging aids (environment variables): `DUNNOCK_RDC_LOG` (6085 rigid disk
commands), `DUNNOCK_KBD_LOG` (6085 keyboard UART), `DUNNOCK_PERF` (6085
per-second counters), `DUNNOCK_EVENT_WINDOW=START:LEN` (6085 interrupt and
disk timeline), `DUNNOCK_RS232_LOG` (6085 serial output), `DUNNOCK_OPHIST=N` (6085: the last N macro-opcode dispatches, printed at exit), `DUNNOCK_TRACE_IO`,
`DUNNOCK_TRACE_PORTS` (8010), `DUNNOCK_CP_TRACE_EB`, `DUNNOCK_CP_EVENTS`,
`DUNNOCK_FDC_LOG` (6085 floppy commands), `DUNNOCK_PCE_LOG` (6085 PC option
board: the IOP's accesses, the PC's traps and IN results),
`DUNNOCK_WATCH_PC=ADDR,...` (6085: IOP registers at those addresses).
`DUNNOCK_ROMS` points at the ROM folder.

### Keyboard mapping

**Help ▸ Keyboard** shows the mapping as a picture of the host keyboard.

| Host key | 6085 (1186 label) | 8010 |
|---|---|---|
| F1–F10 | CENTER, BOLD, ITALIC, CASE, STRIKEOUT, UNDERLINE, SUPER/SUB, LARGER/SMALLER, MARGINS, FONT (LOOKS) | CENTER, BOLD, ITALICS, T1, T10, UNDERLINE, SUPERSCRIPT, LARGER/SMALLER, MARGINS, FONT |
| F11, F12 | CLEAR (PrtSc / DO IT, keypad), AGAIN | HELP, AGAIN |
| Insert, Pause | – | SUBSCRIPT, DEFAULTS |
| Esc | STOP | STOP |
| `` ` `` (left of 1) | ESC (a symbol key on the 6085) | `` ` `` |
| Backspace / Delete | BACK SPACE / DELETE | BACK SPACE / DELETE |
| Right Alt / Left Alt | DEFINE/EXPAND (EXPAND) / META (ALT) | DEFN/EXPAND / KEYBOARD |
| Ctrl | KEYBOARD (station 58; Ctrl under PC Emulation) | – |
| → ← ↑ ↓ | OPEN (HELP), PROPS (EDIT), COPY, MOVE | OPEN, PROPS, COPY, MOVE |
| PgUp / PgDn / End / Home | FIND / SAME / SKIP/NEXT (NEXT) / UNDO | FIND / SAME / SKIP/NEXT / UNDO |
| Tab, Caps Lock, Return | TAB, LOCK, RETURN | TAB, LOCK, RETURN |
| `\` | – | FONT (`\ \|` on the 8010) |

At power-on the 6085's F1 boots the rigid disk, F2 the floppy, F3 Ethernet
and F5–F7 the same with diagnostics.  **Ctrl+Alt** (Cmd+Alt on macOS)
releases a captured mouse.

### Disk image formats

* 8010 rigid disks use Darkstar's pack format (type byte + 24-bit word
  stream), so existing Darkstar packs work unchanged.
* 6085 rigid disks are the raw sector image followed by a Dunnock trailer
  holding the geometry, drive type, sector labels and formatted-sector map.
  Bare raw images and Doovke packs (raw image plus `.labels`/`.formatted`
  side files) are read as well.
* Floppies: ImageDisk `.imd` and `.dmk` (written back as `.imd`).

6085 disk and floppy operations take as long as on the real drives (seeks,
rotation, transfer at the media's data rate); **Configuration ▸ Uncap disk
and floppy speed**, `[disks] fast_disks = true` or `--fast-disks` makes
them finish at once.  (Booting the ViewPoint installer floppy takes about
2½ emulated minutes on a timed drive, 20 s uncapped.)

Disk changes are written to the image files while the emulator runs, not
only at exit: 6085 rigid-disk sectors as they are written, 8010 tracks
within a quarter second, floppies within a second.  A crash of the
emulator (or the host) loses at most those last moments.

## Packages

`scripts/package-linux.sh` builds an AppImage, `scripts/package-macos.sh` a
universal `Dunnock.app`, and `scripts/package-windows.ps1` a zipped folder
with `Dunnock.exe`; each carries the `roms/` directory, which Dunnock finds
next to its executable (`Contents/Resources/roms` in the app bundle,
`usr/share/dunnock/roms` in the AppImage). `DUNNOCK_ROMS` points elsewhere.
GitHub Actions run the tests on every push (`ci.yml`), on all three systems
on demand (`test.yml`), build the packages (`package.yml`) and publish a
release for a `vX.Y.Z` tag (`release.yml`).

## ROMs

The `roms/` directory holds the firmware: `roms/8010/` the IOP PROMs
537P03029, 537P03030, 537P03700, 537P03032 (from the Darkstar distribution);
`roms/6085/iop-v2-1988.bin` the 6085 IOP boot ROM (07-Feb-88),
`iop-v1-1985.bin` the earlier version, and the dumped 93C46 EEPROMs in
`roms/6085/eeprom/` (from bitsavers' `6085_IOP_Firmware.zip`).

## Layout

```
src/cpu/          Intel 8085 and 80186 (with PCB) cores
src/cp/           shared 48-bit microword decoder and AM2901 ALU
src/machine/      dandelion/ (8010), daybreak/ (6085 and 6085-2), duke.rs (6085-2 differences)
src/media/        floppy image model (IMD read/write, DMK read)
src/frontend/     egui window and stdin console
src/config.rs     configuration file and settings
docs/             hardware notes and emulation status
```

## Tests

`cargo test --release` runs unit tests, the 8085 exercisers (TST8080, 8080PRE,
CPUTEST, 8085EXM), a subset of the SingleStepTests 8088 suite for the 80186
(downloaded on first use; `SST_ALL=1` for all of it), boot smoke tests for
both machines, the EEPROM checksum against all dumped EEPROMs, and the
formatter's disk layout.

## Acknowledgments

Dunnock is licensed under the MIT license, see `license`.

"Xerox", "XSoft", "ViewPoint" and "GlobalView" are trademarks of Xerox Corporation, © Xerox Corporation and XSoft. This project is not affiliated with or endorsed by Xerox.

Thank you to [Darkstar](https://github.com/livingcomputermuseum/Darkstar) and [Darkstar-doovke](https://github.com/techfury90/Darkstar/tree/doovke) for providing the base references for this project!
