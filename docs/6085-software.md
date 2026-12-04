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

**Open problem.**  Lisp then starts (MP 1188, display enabled) and stops at
MP **9321**, "Unknown UFN: attempt to execute an unimplemented opcode ...
often a microcode bug": a CP emulation gap still to be found.  The opcode
history (`DUNNOCK_OPHIST=60`) shows a `RETURN` (10h) followed by opcode 00
at the return address: Lisp returns into a page of zeros.  At that point
about 6,870 virtual pages are mapped and the rest of the 9,908-page sysout
is vacant (map at real 40000h, vacant = 0060h), yet no page-fault disk I/O
happens after Lisp starts, so the next thing to check is how a vacant
page reaches the microcode's fault path on an instruction fetch.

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

**Open problem.**  On Dunnock `ST80` stops with "Must reboot with less
memory for Pilot." before printing its memory report ("Hidden memory for
ST80: N Kbytes = M segments for objects.  Pilot memory: P segments.").
Smalltalk's object memory is real memory that Pilot does not use.  On the
6085, Pilot's share is decided by the IOP's `MesaVM.asm` (listing in
bitsavers `8010_dandelion/smalltalk/Dlion_stklst.pdf`, pp. 515-522): it
reads the memory descriptors from the EEPROM (`eePromLowMem`,
`eePromHighMem`; it searches memory only if the EEPROM is bad) and maps
every described bank, except the display bank, the map itself and the IO
region, into the virtual memory map, from which Pilot learns its memory.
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
