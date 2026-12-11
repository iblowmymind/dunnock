# Installing software on the emulated 6085

Step-by-step procedures that have been run end to end on Dunnock, with the
console commands used to drive them headless.  The same steps work in the
window (File ▸ Floppy Disk ▸ Load to change floppies).

Floppy images: the bitsavers ViewPoint 2.0 set (`130P264xx`, DMK) and the
1186 Medley 1.1 set (`009_xxx` Lisp sysout, `010_xxx` installation floppies).
A floppy's label is in the FM sectors of cylinder 0 head 0; DMK files store
FM bytes twice, so read every other byte to find it.

## Starting a run that a script can drive

```
mkfifo ctl
tail -f ctl | dunnock --type 6085 --hd disk.rd --floppy F.imd --boot floppy \
                      --headless --seconds 0 --print-mp > run.log 2>&1 &
echo "status" > ctl            # prints [  emulated-seconds] and the machine state
echo "screenshot s.png" > ctl
```

Add `--fast-disks` to scripted installs: by default the floppy and rigid
disk take real-drive time, and the installer floppies then load several
times slower.  `--print-mp` logs every maintenance-panel (cursor) code with its emulated
time, which is how a script waits for codes such as 7504.  Closing the
pipe, `quit`, SIGINT or SIGTERM saves the rigid disk.

A new rigid disk is created on first use (as the diagnostics' formatter
leaves it); `--disk-type` or `[6085] disk_type` picks its drive type.

## ViewPoint 2.0 (standalone workstation)

| Floppy | Label |
|---|---|
| installer1.imd / 130P26405 | 6085 Xerox ViewPoint: Installer #1 |
| 130P26406 | Installer #2 |
| 130P26407–26414 | BasicWorkstation #1–#8 |
| 130P26415–26418 | Common Software #1–#4 |
| 130P26419 | Essential Applications |
| 130P26420 / 26421–26422 | NetCom / RemoteCom Common Software (not used standalone) |
| 130P26423 | VP Standalone: Common Software |
| 130P26424 | VP Document Editor 2.0 #1 (#2–#4 are not in the bitsavers set; 130P27201–27204 are Document Editor 2.0.5 #1–#4) |

1. Boot Installer #1 (`--boot floppy`); insert Installer #2 when asked;
   answer the time-zone prompts with Return and give a date
   (`4-Dec-95 10:00:00`; a 1990s date avoids expiry checks).
2. Main menu **3** (Partition Workstation Disk), **1**, **Y**, **Y**.
   Partitioning a 60 MB disk takes a few emulated seconds.
3. Main menu **2**, then **3** (Install STANDALONE 6085 WORKSTATION), **Y**,
   and insert each floppy as the installer names it.  Each prompt ends in
   "Is the requested floppy disk now loaded? (Y/N)"; a script can wait for
   that line, insert the next image and press Return.
4. The installer then asks for VP Document Editor #2.  With the bitsavers set
   that floppy does not exist; stop here (or use the 2.0.5 set).  The
   physical volume's boot file is only set at the very end of the install,
   so in that case set it explicitly: boot Installer #1 again, main menu
   **5** (Special Installation and Error Recovery), **13** (Install Set Time
   Utility on Standalone 6085 Workstation), **Y**, insert VP Standalone:
   Common Software.  Option **35** (List Microcode and Bootfiles) must now
   show "(PV) Boot File: SetTimeDove.boot" in the Scavenger volume.
   Without a PV boot file the germ stops at MP **0921**.
5. Boot from the rigid disk (`--boot rigid`, or F1 at the boot icons).  The
   Set Time Utility runs; answer as in step 1.  It loads BWSDove.boot.
6. On the first start after installing, MP **7504** appears: hold **I** and
   **V** together for a second (`keydown I`, `keydown V`, wait, `keyup V`,
   `keyup I`).
7. About 15 emulated minutes later the bouncing keyboard appears.  Click to
   get the Workstation Administration window (Desktop Creation, Deletion,
   Changes).

## Local Laser Printing (LPO and a 4045)

With `[6085] option1 = lp` the option slot holds the laser printing option
(LPO), with a Xerox 4045 Laser CP on its printer port.  ViewPoint 2.0's
Local Laser Printing drives it; it is in bitsavers' `Xerox/6085/Fonts` set
(130P26544, VP Local Laser Printing) with the 300 dpi printer fonts.

1. Install ViewPoint 2.0 and Document Editor 2.0.5 as above, log on, and
   copy Local Laser Printing from its floppy to the Loader.
2. Copy the printer fonts to Local Laser Printing's font folder: Required
   Fonts 300DPI #1–#4 (Modern in roman, bold, italic and bold italic),
   Classic (XC1-1-1, two floppies) and Xerox.Graphics.Newvec.
3. Copy the 4045 printer icon to the desktop from Directory ▸ Workstation ▸
   Local Devices.
4. Run Local Laser Printing from the Loader (its Auto Run is off, so after
   each boot).
5. Select a document, press COPY (↑ on the host keyboard) and point at the
   printer icon; in the option sheet, choose Start.  ViewPoint shows
   "printing completed" in its message area.

Each job becomes one PDF, at Letter, A4 or Legal size by the length of its
pages: with a window the print dialog opens; headless, the PDF is saved on
the Desktop (`XDG_DESKTOP_DIR`), and the log says where.

The LPO's printer stream is not documented in what survives.  What
`src/print/laser4045.rs` understands was read off Local Laser Printing's
output (`DUNNOCK_LPO_LOG` logs it) and the boot diagnostics' compressed test
pages (mesa-archive `MoonPPO.asm`): `ESC + 01` enters the 4045's bitmap
mode, where each byte is a count and an operation (white, black or repeated
words, raw pixel words, end of scan line, filler, and commands with a
two-byte argument that start a document, end each page and leave bitmap
mode); `ESC CR P` (reset) ends the job.  Pages are 300 dpi scan lines from the sheet's top-left
corner.

Getting there needed one processor fix.  Local Laser Printing renders each
band with the BandBLT opcode, whose microcode forms the band list address
with `MAR ← Map ← [rh, r + 0]`: a MAR← that also loads the map.  The CP
model skipped the MAR← address splice (upper byte from the B register) when
the map was loaded too, so BandBLT returned the wrong band list address.
The next band then read glyph rasters as its band list, every page came out
white, and later prints crashed (MP 8888/9999).

## Pro Imager diagnostics (SPO and a 7650 scanner)

With `[6085] option1 = sp` (and `control_store = 8k`) the option slot holds
the scanner/printer option (SPO), with a Xerox 7650 Pro Imager on its
scanner port.  No ViewPoint software that scans has turned up; the offline
Pro Imager diagnostics drive it.  They are in bitsavers'
`Xerox/1186/1186_floppies.zip`:

1. Boot `006_001` (Offline Diagnostics 2.0) with `--boot floppy`.  When it
   asks for the Pro Imager diagnostics disk, load `006_004` and press
   Return.
2. Pick 3 (Technical Support) and give its password, `rexifsn` (the 6085
   service manual's).
3. Answer the time zone and daylight-saving prompts, give the date and the
   time, and answer y to the questions that follow.  The Scanner
   Diagnostics menu comes up: Reset, Calibrate, Loopback Tests, Get Options,
   Get Faults.

| Test | Result |
| --- | --- |
| Reset ▸ Send Software Reset | passes |
| Reset ▸ Activate Hardware Reset | passes: the diagnostics pulse the scanner's reset line and download the controller's 8051 firmware, which the model acknowledges a record at a time and drops |
| Calibrate | passes |
| Get Options, Get Faults | pass (no options, no faults) |
| Loopback Tests ▸ Basic Scanner Loopback | part 1 (8-bit video) passes; part 2 (the 1-bit window test) scans all its lines and fails the data compare, problem F1 |
| Loopback Tests ▸ Filter Board Option Loopback | needs the basic loopback to pass first |

The loopback's second part compares the controller's 1-bit output with an
image stored in the diagnostics.  That image has a 23 by 9 pixel white
block and a 32 pixel shift that the host's own test lines do not contain,
so it records behaviour of the real video controller that is not modelled.

The boot diagnostics' SPO tests (`--boot floppy-diagnostics` with the boot
diagnostics floppy, `006_005`: at A499 press F and O for the PPO file, then
S B and Return) pass: 1E08 to 1E0B, then 1E99.

A scan from the scan head reads the page that File ▸ Scanner ▸ Place Page
puts on the glass, at 400 dpi.  `DUNNOCK_LPO_LOG` logs the packets the host
sends the scanner and marks any it does not understand.

## Medley 1.1 (Interlisp on the 1186)

1. Boot 010_001 (Installation Utility); Return through the prompts, date
   `12/04/95 10:00:00`.
2. Partition: option **5** (80 MB disk: one 25 MB Lisp volume and one
   LispFiles volume), **Y**.
3. Option **9** (Initialize Workstation SystemTools Volume) and insert
   System Files #1–#5 (010_002–010_006) as asked.
4. Option **12** (Boot SystemTools volume): Tajo 12.3 starts.  Open the
   Executive icon (middle button ▸ Window Mgr ▸ Zoom), insert 010_006 and
   type `Floppy Read Init.cm;@Init.cm`.  The SystemTools volume then boots
   into the ENVOS Medley idle box.
5. Click for the Lisp System Tool.  Set **Device: Floppy** and the
   **File:** field to `lisp.sysout`: the sysout floppies' file is named
   `lisp.sysout` (its leader page holds the Mesa string "lisp.sysout", with
   stray bytes ";1" after the string's length, which is easy to misread as
   "dlisp.sysout;1").  To replace the field, Point at its start, Adjust at
   its end, press Delete (the 6085 Delete key deletes the selection) and
   type.
6. Insert Lisp Sysout #1 (009_001), click **Sysin!**, and confirm each
   prompt with the left button.  Each floppy holds 684 pages; insert #2–#15
   as asked.  The tool reports `lisp.sysout[9576..9907]... copied` at the
   end (VMem Size = 9908).
   Aborting the tool from its window menu ends in MP **0935**: Pilot's
   `cCantTeledebug` ("need ethernet debuggee server but boot loader being
   used does not have that capability", mesa-archive `PilotMP.mesa`), i.e.
   the abort calls the debugger, no CoPilot volume is installed and the
   floppy boot loader cannot teledebug. A real 6085 does the same.
7. Boot the installer again and choose option **19** (Install Lisp
   Microcode Only) with System Files #1 (010_002): "Lisp microcode installed
   on LispFiles".  Without it the physical volume has no microcode and germ
   for the Lisp volume and a rigid boot stops at MP **0201**.
8. Boot from the rigid disk (or option **18**).

**Step 8, how the Lisp volume boots.**  The boot ROM reads the disk's own
boot loader (cylinder 0, head 1, sectors 0-3) and jumps to it; that loader
runs the Lisp microcode file's records, and IOP code from that file loads the
VM file in 100-page runs, expecting a zero boot-chain link in each label.  The
file's last page carries the end link FFFF FFFF, so the run ends with a
label-verify error (0x23 in DOB word 13); the loader then reads that label,
sees the end link and starts Lisp.  (Found with a disassembly of the loader;
until Dunnock reported 0x23 in the last-error word, every run end looked
like a retryable error and the boot stopped at MP 0201.)

**Page crossings and MesaIntRq.**  Lisp first stopped at MP **9321**
("Unknown UFN"): a `RETURN` landed on a 00 byte because the caller's `FN0`
had saved its pc one page short, computed (uPC 291) from U register 22h,
the code page, which still held the previous page.  The Lisp microcode
updates U22 lazily.  When the instruction prefetch (RefillNE, uPC 500)
crosses into the next page, the shared page-cross handler (12a..bee, 414)
exits through 2da: it maps the next page into R6, loads its first word into
the IB, sets U2b = FFFF ("the IB is ahead of the code page") and, at 17a,
executes **MesaIntRq** (fY = 4 with fS(Y) = Norm).  That request diverts the
next IBDisp to the interrupt refill vector (6xx/7xx), which tests U2b and,
when the pc is about to enter the new page (1ed: `PgCarryBr` on R5 + pc16),
re-enters the handler with link 8 (168, 3a3).  That exit (2d8) loads R5 and
U22 with the new page.  Dunnock ignored fY = 4, so the divert never happened
and U22 stayed stale until the next call saved a wrong pc.  MesaIntRq is now
an interrupt source of its own: it feeds the IBDisp divert and `MesaIntBr`,
shows as bit 2 (X[13]) of `<-IntStat` and is cleared by reading IntStat.
Pilot's microcode uses it too (once per boot).

**MAR<- and the forced upper slices.**  Lisp then stopped at MP **9305**
("Invalid address").  A `CDR` (uPC 45e..4a8) took the "indirect" path for
a cell whose cdr code was 79h, which means "the cdr is held in the cell at
page offset F2h", and dereferenced the car.  The CDR microcode separates
code 0 from codes 1..7Fh with a `CarryBr` on a MAR<- instruction (a27), and
then rebuilds the holder cell's offset from a register that the same MAR<-
wrote.  Both depend on the Dandelion's MAR<- rule, which the Daybreak
shares: the upper byte of the ALU (slices 2 and 3) runs the forced function
aF|3 on (0, B), so the upper byte of F, and of any register written from
it, is B's (or ~B's), and the carry is those slices' carry.  Dunnock already
formed the address that way but let the register write and the carry come
from the ordinary ALU result.  Pilot never depends on either.  Also: with
the RAMA destination the address comes from the A register (Y = A), which
the CAR/CDR code uses to address the cell from one register while writing
another.

With these, Medley 1.1 (12-Jan-89) boots to the Exec and asks for the name
of a system init file:

![Medley on the emulated 6085](img/6085-medley.png)

Return at that prompt skips the init file and leaves the XCL Exec
(`(+ 1 2)` gives 3; Interlisp functions need the `IL:` prefix there).  The
6085 has no battery clock, so without a network time server Lisp starts with
"[Time not set]"; set it with `(IL:SETTIME "5-Dec-26 10:00:00")`.

Debug switches used (all off unless set): `DUNNOCK_OPHIST=N` (last N
opcode dispatches with the IB word address), `DUNNOCK_MAPHIST` (last 400
`Map<-` references with the entry read), `DUNNOCK_FLAGHIST` (map-flag
dispatches), `DUNNOCK_UTRACE` (last 150 microinstructions, printed at the
first opcode 00 or at `DUNNOCK_UTRACE_AT=addr`), `DUNNOCK_WATCH=addr,...`
(CP writes to real word addresses; `DUNNOCK_WATCH_VAL=v` dumps the trace
when that value is written), `DUNNOCK_DUMP_CS=path` (control store at
exit), `DUNNOCK_UTRACE_UPC=upc:instr` (register trace from the first time
that uPC runs after that instruction count: the 60 instructions before and
`DUNNOCK_UTRACE_AFTER=n` after), `DUNNOCK_UWATCH=22,2b[:instr]` (writes to
those U registers), `DUNNOCK_OPCOUNT` (macro-opcode counts at
exit), `DUNNOCK_MAPWATCH=vpage` (the first `Map<-` reference to a page, with
recent opcodes and microinstructions), `DUNNOCK_FEAT=path` (every
microinstruction situation met: cycle, memory op, ALU destination and
function, special functions, IB state), `DUNNOCK_DUMP_MEM=sec:path` and the console `dumpmem PATH`.

## Smalltalk-80 DV6 (1186, Dec 1987)

The 16 floppies (bitsavers `Xerox/1186/1186_Smalltalk-80_DV6_Dec87.zip`)
install an XDE 5.0 (Tajo 12.3) system with Smalltalk's own microcode
(`ST80MesaDove.db`, "Initial, Germ, Pilot" floppy) and run Smalltalk as a
Mesa program: `ST80/m~c ST80-DV6` (the content of `ST80.cm`) in the
Executive, after reading `ST80.bcd`, `ST80.TIP`, the image (DISK 3-5) and
the sources (DISK 6-10) from the floppies.  The installer script is the
file `ST80-DV6-Installation.doveScript` on the installer floppy (Othello
commands: `Germ Othello Dove.germ`, `Initial RD0 DiskInitialDove.db`,
`Pilot Othello ST80MesaDove.db`, then the Othello and Tajo boot files).

**Memory.**  Smalltalk's object memory is real memory that Pilot does not
use.  On the 6085, Pilot's share is decided by the IOP's `MesaVM.asm`
(listing in bitsavers `8010_dandelion/smalltalk/Dlion_stklst.pdf`,
pp. 515-522): it reads the memory descriptors from the EEPROM and maps every
described bank (except the display bank, the map and the IO region) into
the virtual memory map, from which Pilot learns its memory.  Memory that is
fitted but not described stays hidden from Pilot, and `ST80` reports it as
"Hidden memory for ST80"; with everything described it stops with "Must
reboot with less memory for Pilot."  So describe less than is fitted:

```
dunnock --type 6085 --hd st.rd --set 6085.memory=2.6 --set 6085.installed_memory=3.7
```

(`[6085] installed_memory` is the memory fitted; `memory` is what the
EEPROM says, as the System Configuration Utility sets it.)  Then boot Tajo
from Othello (`Boot`, `Tajo`), open the Executive and run
`ST80/m~c ST80-DV6`:

![Smalltalk-80 DV6 on the emulated 6085](img/6085-smalltalk-80.png)

The same listing has the 8010 Smalltalk's `ST80MemImplA.mesa` (object
memory from `ST80Pilot.imageSize` / `memoryHoleSize`) and fragments of
`InitDaybreak.mc` (map at real 40000h, IO region at 52000h).

## Mouse on the 6085

Mouse reports go through the 9600 bps keyboard link, three bytes each.
Dunnock sends pending host motion a quarter at a time per report, so the
motion of one host frame arrives as several small steps (as from a real
mouse) instead of one jump, which Pilot's acceleration would magnify.  For
exact positioning in scripts, small `mouse` moves are still the most
predictable.  Buttons: left = Point, right = Adjust, middle = Menu.
