# Dunnock

Dunnock is an emulator for the Xerox **8010** ("Dandelion", also sold as the
1108) and **6085** ("Daybreak", internally "Dove"; also the 1186) workstations,
written from scratch in Rust.  The **6085-II** ("Duke") is reserved in the
machine model and configuration but not yet emulated.

It was written using the [Darkstar](https://github.com/techfury90/Darkstar)
emulator (8010) and its `doovke` branch (6085) as references for hardware
behaviour, but it is a new implementation with its own architecture.

## Status

| Machine | State |
|---|---|
| 8010 Dandelion | Boots ViewPoint from rigid disk, passes the power-on diagnostics (including the RTC test), runs ViewPoint to the desktop/screen saver.  Interlisp-D and XDE packs boot as well. |
| 6085 Daybreak | Runs the boot ROM's self-tests and boot-device selection, boots the ViewPoint 2.0 installer floppy into Pilot, partitions/formats the rigid disk and installs from the 20-floppy set. |
| 6085-II Duke | Reserved (`--model 6085-ii` explains what is missing). |

### What is emulated

**8010:** the CP (four AM2901 slices, 4K-word writable control store, eight
microcode tasks with click/round scheduling, instruction buffer, stack, error
traps), the Intel 8085 IOP with its 8257 DMA, WD1797 floppy controller and 8"
drive, keyboard/mouse latches, TOD clock, maintenance panel, beeper, the
SA1000/Quantum rigid disk (SA1004, Q2040, Q2080 geometries), the display
controller (border, interlace, retrace-driven display task), the 10 Mb
Ethernet controller and the LSEP print-server wakeup chain (opt-in).

**6085:** the Daybreak Mesa processor (Dandelion-derived microengine, 4 banks
of control store, MAPA-based map, interrupt register, Mesa-bus 8254 timer),
the 80186 IOP with its integrated peripherals (timers, iRMX-mode interrupt
controller, DMA), three 8259s, the 8254, the 93C46 configuration EEPROM, the
8251 keyboard/mouse UART, the 8272 floppy controller, the rigid disk
controller (8X305/AM2942, label-verifying DOB interface) with a Micropolis 1325,
the 82586 Ethernet coprocessor and the DCM/DDC display controller with its
hardware cursor.

The 6085's keyboard and mouse share a **9600 bps** serial link.  Dunnock models
that rate: keyboard bytes and mouse reports are paced at one character per
1.04 ms through the 8251, and host mouse motion is coalesced into a single
report while the link is busy, so continuous mouse movement cannot flood the
IOP with input interrupts.

## Building

```
cargo build --release
```

The windowed front end uses SDL2 (`libsdl2-dev` on Debian/Ubuntu).  To build
without it: `cargo build --release --no-default-features` (headless only).

## ROMs

The `roms/` directory holds the firmware:

* `roms/8010/` — the IOP PROMs 537P03029, 537P03030, 537P03700, 537P03032
  (from the Darkstar distribution).
* `roms/6085/iop-v2-1988.bin` — the 6085 IOP boot ROM (U196/U223 interleaved,
  07-Feb-88), `iop-v1-1985.bin` the earlier version, and `eeprom.bin` the
  93C46 configuration EEPROM (serial 071888, 8K control store, 3.7 MB),
  with the other dumped EEPROMs in `roms/6085/eeprom/`.  These come from
  bitsavers' `6085_IOP_Firmware.zip`.

## Running

```
dunnock --model 8010 --hd ViewPoint.img
dunnock --model 6085 --hd vp20.rd --floppy "130P26405_6085_Xerox_ViewPoint_Installer_#1.imd"
```

Common options (`dunnock --help` lists them all):

* `--model 8010|6085|6085-ii`
* `--hd PATH` rigid disk (created blank if missing)
* `--floppy PATH` floppy image: ImageDisk `.imd` or `.dmk` (written back as `.imd`)
* `--alt-boot N` (8010) hold AltBoot N seconds at power-on; 1 = rigid disk
  without diagnostics, 2 = floppy, 3 = Ethernet
* `--boot-floppy` boot from floppy (8010: AltBoot 2; 6085: hold F2)
* `--net nethub:HOST:PORT` attach the Ethernet to a Dodo NetHub
* `--tod y2k|host|unset|SECONDS` time of day at power-on (8010)
* `--fast` run unthrottled

### Window controls

Click in the window to capture the mouse (relative motion is passed to the
guest); press **Ctrl+Alt** to release it.  **Ctrl+Alt+R** resets,
**Ctrl+Alt+S** saves a screenshot, **Ctrl+Alt+Q** quits (disks are saved).

Commands can also be typed on standard input while the emulator runs:

```
floppy PATH      insert a floppy        eject            remove it
type TEXT        type text (\n=Return)  key NAME         press a key
screenshot PATH  save the screen        reset            power-cycle
status           show status            quit             save and exit
```

On the 6085 a floppy change leaves the drive empty for three seconds, as an
operator would, so the guest notices the change.

### Keyboard mapping

8010: F1 Again, F2 Delete, F3 Find, F4 Copy, F5 Same, F6 Move, F7 Open,
F8 Props, F9 Center, F10 Bold, F11 Italics, F12 Underline, Home Skip/Next,
PgUp Undo, End/Esc Defn/Expand, PgDn Stop, Up Help, Left Margins,
Right (K48), Down Keyboard, `\` Font; Ctrl = Props, Alt = Open.

6085: Esc Stop, F12 Undo, PgUp Again, Home Find, PgDn Copy, End Same,
Insert Open, Menu/Win Props, Ctrl Font, F1–F10 the top-row keys (F2 at
power-on selects the floppy boot icon), Backspace/Delete Delete.

### Headless / scripted runs

```
dunnock --model 8010 --hd vp.img --headless --seconds 120 --print-mp \
        --type '\n@30' --screenshot out.png --shot-every 10
```

`--key NAME@T`, `--type TEXT@T` and `--swap PATH@T` schedule input at emulated
time T; `--seconds 0` runs until `quit` arrives on stdin.

### Disk image formats

* 8010 rigid disks use Darkstar's pack format (type byte + 24-bit word
  stream), so existing Darkstar packs work unchanged.
* 6085 rigid disks are the raw 62,914,560-byte sector image followed by a
  Dunnock trailer holding sector labels and the formatted-sector map.  Doovke
  packs (raw image plus `.labels`/`.formatted` side files) are read and
  written back in their own format.

## Layout

```
src/cpu/          Intel 8085 and 80186 (with PCB) cores
src/cp/           shared 48-bit microword decoder and AM2901 ALU
src/machine/      dandelion/ (8010), daybreak/ (6085), duke.rs (6085-II stub)
src/media/        floppy image model (IMD read/write, DMK read)
src/frontend/     SDL2 window and stdin console
src/sched.rs      event scheduler      src/net.rs  NetHub link
```

## Tests

`cargo test --release` runs unit tests, the 8085 exercisers (TST8080, 8080PRE,
CPUTEST, 8085EXM) and a subset of the SingleStepTests 8088 suite for the 80186
(downloaded on first use; `SST_ALL=1` for all of it).

## License

BSD 2-Clause.
