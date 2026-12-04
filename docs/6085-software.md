# Installing software on the emulated 6085

Step-by-step procedures that have been run end to end on Dunnock, with the
console commands used to drive them headless.  The same steps work in the
window (System ▸ Floppy Disk ▸ Load to change floppies).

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

`--print-mp` logs every maintenance-panel (cursor) code with its emulated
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

**Open problem (step 8).**  The boot ROM loads the Lisp microcode (MP 0199)
and then reads the Lisp volume's virtual-memory file (file 0101, 49,770
pages from disk page 4477) in 100-page runs, its "germ" boot entry pointing
at that file's page 1.  It reads the whole file and then asks for file page
49,770, one past the last page (whose label carries the end-of-chain link
FFFF FFFF), retries that read and gives up with MP 0201.  The Lisp
microcode never starts.

What the ROM does (disassembly of the 1988 IOP ROM, fcf00-fd400): a control
block at ES:DI drives the load; each 100-page run is one RDC command, and
for each page the ROM programs one 512-byte DMA (fd01b) and then reads the
DMA status register at 0210h.  Pages the loader's map marks resident go to
their real-memory address, the rest into a scratch page at 000200h, so the
whole VM file is walked.  A non-zero DMA status (error, or a DMA still
pending when the controller has finished: Dunnock now reports both) stops
the page loop.  The next run starts at the disk address and label page the
DOB holds after the previous run.  Measured on Dunnock: extending the file
by one page doesn't help; putting the end link into the DOB address doesn't
either (the ROM issues a run at FFFF/FF/FF).  Still unknown: how the ROM
learns the total, and what the controller reports at the end of the file.  The disk from
step 7 is enough to reproduce it in 40 emulated seconds with
`DUNNOCK_RDC_LOG=1`.

Pressing the right button at the "Insert floppy ... else click right button
to exit" prompt of the System Tool ends in MP 0935 (Pilot calls the
debugger) on Dunnock; whether real hardware does the same is not known.

## Mouse on the 6085

Mouse reports go through the 9600 bps keyboard link at one report per
character time, and Pilot accelerates large deltas: for exact positioning
send several small moves (`mouse 20 -10` repeated) rather than one large
one.  Buttons: left = Point, right = Adjust, middle = Menu.
