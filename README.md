# Dunnock

Dunnock is a multisystem emulator for the Xerox **8010/1108** ("Dandelion"), **6085/1186** ("Dove") and **6085-2** ("Duke") workstations in Rust.

## Status

| Machine | State |
|---|---|
| 8010/1108/1109 (Dandelion) | Runs Mesa, Lisp and Cedar 6.1. Serial and LSEP are incomplete. Trident and Tempest drives are pending. |
| 6085/1186 (Dove) | Working under Mesa, Lisp, Smalltalk. Every standard and optional hardware feature (MEB, LPO, SPO, PCE) implemented. |
| 6085-2 (Duke) | Working under Mesa. Same as 6085, but 386 PCX (PC Companion) is pending investigation and software. |
| 1132 (Dorado) | Boots Alto software and Interlisp-D. Cedar 6.1 reaches Iago over Ethernet on a blank T-300. [Software and setup](docs/dorado-software.md) |
| 1100 (Dolphin) | Boots AltoD0, Othello, Tajo, CoPilot and Interlisp-D through Intermezzo. JCAI enters Raid with 303Q. [Software and setup](docs/dolphin-software.md) |
| Alto I and Alto II XM | Both boot the Executive from Diablo disks. Alto II XM also runs Mesa and Smalltalk-80. Supports 3 Mb Ethernet, Trident TFS packs and the Orbit controller. |

### Screenshots

![Cedar 6.1 on the 8010](docs/img/8010-cedar-6.1.jpg)
![ViewPoint 2.0 on the 6085](docs/img/6085-vp2-pce.png)
![Interlisp Medley 1.1 on the 6085](docs/img/6085-medley.png)
![Smalltalk-80 DV6 on the 6085](docs/img/6085-st80.png)
![Interlisp-D Carol on the 1100](docs/img/1100-interlisp-carol.png)

### What is emulated

**8010:** Everything except (partial) Serial and LSEP

**6085:** MPB, IOP w/ DTE and DCE, 80186 PCE, MEB, DCM, 5.25" floppy,
rigid disk controller w/ 36 drive types, on-the-fly EEPROM generation and modification from configuration, Ethernet, speaker, LPO or SPO (LPO has 4045, SPO has 4045 + 7650)

**6085-2:** Same as above, but spicier. PCX pending investigation.

## Running

Grab a release from the releases page for your platform!

### Alto hardware

Select **Xerox Alto** in **New Machine**, then choose **Hardware**. Change it later under **Settings → System**. For headless runs use `--type alto --set alto.system_type=AltoI` or another value below.

| System type | Processor | Control ROM | Control RAM |
|---|---|---|---|
| `AltoI` | Alto I | 1K | 1K |
| `OneKRom` | Alto II XM | 1K | 1K |
| `TwoKRom` | Alto II XM | 2K including Mesa 5.0 | 1K |
| `ThreeKRam` (default) | Alto II XM | 1K | 3K |

Alto I has 64K words of main memory. Alto II XM accepts one to four 64K banks (`--set alto.memory_banks=4`). Choose `ThreeKRam` for Smalltalk-80 and later Mesa microcode.

### Boot media

Dunnock includes hardware ROM images. Use the [network boot presets](docs/local-network-services.md#network-boot-presets)
to mirror loadable microcode, germs and boot files. **Every Dorado needs
Bootstrap and Initial**, including for disk boot. For example, run
`python3 scripts/parc-mirror.py -o archive --preset 1132-cedar61` and
add the four boot volumes listed under **Connectivity → Local network
services → Pup File server → Cedar 6.1**. Expand an OS there for the
full install command and folder list. [Dorado setup](docs/dorado-software.md#cedar)

### Build from source

```
cargo build --release
```

or see the packaging scripts under `scripts/`.


## Usage

```
dunnock                          # the machine manager
dunnock -m "Desk 6085"           # open the manager and start a machine from the library
dunnock -config star.cfg -start  # run a configuration file outside the library
```

### The machine manager

Dunnock opens on a machine manager: a list of your machines on the left and
the selected machine's details and a live picture of its screen on the right.
Any number of machines can run at once, each in its own window and on its own
thread; closing a machine's window only hides it (it keeps running), and Show
brings it back.

- **New** makes a machine: give it a name, a type and, if you like, a new
  rigid disk, which is created in the machine's own folder.
- **Start/Show**, **Pause/Resume**, **Reset** and **Power Off** act on the
  selected machine. **Settings → Instructions** lists operating systems for
  that machine. Expand a release for its installation steps, media and boot
  settings. For network installs, use the named preset under **Connectivity**
  to add the boot files and shared volumes. Settings that need a restart say
  so and take effect at the next power-on.
- **Import** adds an existing configuration file (its disks stay where they
  are); right-click a machine to move it in the list, show its folder or
  remove it. Removing a machine deletes its folder, the disks made for it
  included; disks kept elsewhere are left alone.
- Quitting with machines running asks first; their disks are saved on the way out.

On first start, an existing `~/.config/dunnock/dunnock.cfg` from an earlier
version is imported as a machine.

### The machine library

Each machine is a folder holding its configuration and, by default, its disks:

```
<data dir>/
  gui.cfg                       # list order and selection
  machines/
    desk-6085/
      desk-6085.cfg
      disks/vp.rd
```

The data directory is `$XDG_DATA_HOME/dunnock` (usually `~/.local/share/dunnock`)
on Linux, `~/Library/Application Support/dunnock` on macOS and the folder
holding `dunnock.exe` on Windows; set `DUNNOCK_DATA_DIR` to use another.
Paths in a machine's configuration are relative to its folder, so a machine
folder can be moved or copied as a whole.

### Prebuilt disks

Read [Darkstar's](https://github.com/livingcomputermuseum/Darkstar) documentation and repository for disks. Additionally:
- A prebuilt disk for the 6085 with ViewPoint 2.0 preloaded is available here.
- A prebuilt disk for the 6085 with XGV 3.2 preloaded is available here.
- A prebuilt disk for the 6085 with Interlisp Medley 1.1 preloaded is available [here.](https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/Medley1.1.7z)
- A prebuilt disk for the 6085 with Smalltalk-80 DV6 + "The Analyst" V1.2 preloaded is available [here.](https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/ST80+Analyst.7z)
- A prebuilt disk for the 8010 with Cedar 6.1 preloaded is available [here.](https://github.com/iblowmymind/dunnock/releases/download/prebuilt-disks/Cedar61.7z)

### Features

On top of Darkstar, Dunnock offers some new and exciting features:
- Pre-formatted (NOT PARTITIONED!) disks upon creation, so you no longer need to go through diagnostics
- 29Mb disk for 8010
- Fixes for loading the Cedar microcode on the 8010
- RS-232 serial support
- 6085 and 6085-2
- LPO printing and SPO scanning for 6085 for local laser printing to a 4045 and scanning from a 7650
- PC Emulation board for 6085, featuring the 80186. Boots to DOS 3.10 with VP PC Emulation 2.0
- NetHub network support (Npcap network support WIP)
- Read/write IMD, DMK and raw floppy disk image support

### Configuration

Each machine in the library has its own configuration file (see above); one
outside the library can be run with `-config`. Without either, the command
line and headless runs use `~/.config/dunnock/dunnock.cfg`.

```
[machine]                    # [system] is accepted too
name = "Desk 6085"           # the name shown in the manager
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
* `-m`/`--machine NAME` (a machine from the library, by name or folder name;
  also works with `--headless`), `--list-machines`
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

**v1.1.0 (12/13/2026)**

- Add the Alto II, 1100 Dolphin and 1132 Dorado.
- Configure each machine's local network services separately. Settings from the old shared `localnet.cfg` do not carry over. Re-enter them under **Connectivity → Local network services**.
- Select [network boot presets](docs/local-network-services.md#network-boot-presets) backed by mirrored PARC volumes. Loadable files now come from the mirror or your own media.
- Use native file dialogs with an embedded fallback and keep emulation running during display updates.
- Mount up to eight Trident drives on the Alto II under **Trident drives**. For IFS, create a T-80 in Alto TFS format on unit 0 and start `IFS/C` on the IFS Diablo pack. Use `--set alto.trident0=PATH` to attach the pack from the command line.

**v1.0.3 (12/11/2026)**
- Corrections to Dandelion IOP clock speeds, implement dumpmem command
- Finish up LPO and SPO

**v1.0.2 (12/11/2026)**
- Cedar microcode boots (fetched from `[Cyan]<Cedar6.1>Top` on the CHM PARC archive, premade disk to be provided soon)

**v1.0.1 (12/07/2026)**
- Please build this time...

**v1.0.0 (12/07/2026)**
- Initial release

## Roadmap

- SPO: scanning software to test with (none found yet) and the second part of the diagnostics scanner loopback
- Npcap networking
- Add Tempest 80/300MB drive support to 8010, opens the way up for a Services File Service
- Alto tape controller and Spruce page output
- Dolphin RS-232 and printer support
- Dorado diagnostics and Cedar 5.2 boot

## Acknowledgments

Dunnock is licensed under the MIT license, see `license`.

"Xerox", "XSoft", "ViewPoint" and "GlobalView" are trademarks of Xerox Corporation, © Xerox Corporation and XSoft. This project is not affiliated with or endorsed by Xerox.

Thank you to [Darkstar](https://github.com/livingcomputermuseum/Darkstar) and [Darkstar-doovke](https://github.com/techfury90/Darkstar/tree/doovke) for providing the base references for this project!
