# Dunnock

Dunnock is a multisystem emulator for the Xerox **8010/1108** ("Dandelion"), **6085/1186** ("Dove") and **6085-2** ("Duke") workstations in Rust.

## Status

| Machine | State |
|---|---|
| 8010 Dandelion | Working under Mesa, Lisp. Cedar 6.1 pending investigation. Serial implemented but untested, LSEP not implemented |
| 6085 Dove | Working under Mesa, Lisp, Smalltalk. LPO prints from ViewPoint 2.0's Local Laser Printing to an emulated 4045. SPO drives an emulated 7650 Pro Imager scanner, tested with the offline Pro Imager diagnostics. PCE is implemented. |
| 6085-2 Duke | Working under Mesa. LPO and SPO as on the 6085 (tested there). PCE is implemented. 386 PCX (PC Companion) is pending investigation and software. |
| Dorado | Maybe one day... |

![ViewPoint 2.0 on the emulated 6085](docs/img/6085-viewpoint-2.0.png)
(Add Cedar6.1 screenshot from 8010)

### What is emulated

**8010:** CP, IOP, 8" floppy, beeper, SA1004/Q2040/Q2080/SA4008 rigid disks, display, 10 Mb Ethernet, serial

**6085:** MPB, IOP w/ DTE and DCE, 80186 PCE, MEB (up to 3.7 MB), DCM, 5.25" floppy,
rigid disk controller w/ 36 drive types, on-the-fly EEPROM generation and modification from configuration, Ethernet, speaker, LPO or SPO (the LPO drives an emulated 4045 Laser CP; the SPO an emulated 7650 Pro Imager scanner)

**6085-2:* Same as above, but spicier.

## Running

Grab a release from the releases page. (Might be out of date, working on that)

### Build from source

```
cargo build --release
```

or see the packaging scripts under `scripts/`.


## Usage

```
dunnock
dunnock -config star.cfg -start  # another configuration, started at once
```

### Prebuilt disks

Read [Darkstar's](https://github.com/livingcomputermuseum/Darkstar) documentation and repository for disks. Additionally:
- A prebuilt disk for the 6085 with ViewPoint 2.0 preloaded is available here:
- A prebuilt disk for the 6085 with XGV 3.2 preloaded is available here:
- A prebuilt disk for the 6085 with Interlisp Medley 1.1 preloaded is available here: https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/Medley1.1.7z
- A prebuilt disk for the 6085 with Smalltalk-80 DV6 + "The Analyst" V1.2 preloaded is available here: https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/ST80+Analyst.7z
- A prebuilt disk for the 8010 with Cedar 6.1 preloaded is available here: https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/cedar61-dlion-installed.zip

### Features

On top of Darkstar, Dunnock offers some new and exciting features:
- Pre-formatted (NOT PARTITIONED!) disks upon creation, so you no longer need to go through diagnostics!
- RS232 serial support
- 6085 and 6085-2...
- LPO printing: ViewPoint 2.0's Local Laser Printing prints to an emulated 4045 Laser CP, and each job becomes a PDF
- SPO scanning: an emulated 7650 Pro Imager passes the offline Pro Imager diagnostics' reset, calibration, options, faults and first loopback test; a scan reads the page placed on its glass (untried without scanning software)
- PC Emulation board, featuring the 80186. Boots to DOS 3.10 with VP PC Emulation 2.0!
- NetHub network support (Npcap network support WIP)
- Read/write IMD, DMK and raw floppy disk image support

### Configuration

Dunnock uses `~/.config/dunnock/dunnock.cfg` for its configuration by default, unless another configuration is specified from the command line with `-config`.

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
option1 = none               # lp (LPO, with a 4045 on its printer port) or sp (SPO, which also needs control_store = 8k)
...
```

### Command line

`dunnock --help`:

* `-config FILE`, `-start`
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

Debugging aids (environment variables): `DUNNOCK_RDC_LOG` (6085 rigid disk
commands), `DUNNOCK_KBD_LOG` (6085 keyboard UART), `DUNNOCK_PERF` (6085
per-second counters), `DUNNOCK_EVENT_WINDOW=START:LEN` (6085 interrupt and
disk timeline), `DUNNOCK_RS232_LOG` (6085 serial output), `DUNNOCK_OPHIST=N` (6085: the last N macro-opcode dispatches, printed at exit), `DUNNOCK_TRACE_IO`,
`DUNNOCK_TRACE_PORTS` (8010), `DUNNOCK_CP_TRACE_EB`, `DUNNOCK_CP_EVENTS`,
`DUNNOCK_FDC_LOG` (6085 floppy commands), `DUNNOCK_PCE_LOG` (6085 PC option
board: the IOP's accesses, the PC's traps and IN results),
`DUNNOCK_WATCH_PC=ADDR,...` (6085: IOP registers at those addresses),
`DUNNOCK_LPO_LOG` (6085 LPO/SPO register accesses and the bytes sent to the printer).

## Changelog 

**v1.0.2 (12/11/2026)**
- Cedar microcode boots (fetched from `[Cyan]<Cedar6.1>Top` on the CHM PARC archive, premade disk to be provided soon)

**v1.0.1 (12/07/2026)**
- Please build this time...

**v1.0.0 (12/07/2026)**
- Initial release

## Roadmap

- SPO: scanning software to test with (none found yet) and the second part of the diagnostics' scanner loopback
- Npcap networking
- Add Tempest 80/300MB drive support to 8010, opens the way for a Services File Service

## Acknowledgments

Dunnock is licensed under the MIT license, see `license`.

"Xerox", "XSoft", "ViewPoint" and "GlobalView" are trademarks of Xerox Corporation, © Xerox Corporation and XSoft. This project is not affiliated with or endorsed by Xerox.

Thank you to [Darkstar](https://github.com/livingcomputermuseum/Darkstar) and [Darkstar-doovke](https://github.com/techfury90/Darkstar/tree/doovke) for providing the base references for this project!
