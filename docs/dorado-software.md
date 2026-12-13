# Xerox 1132 (Dorado, D1): software that runs, and how it was set up

This page lists the Dorado software Dunnock has been tested with. The
emulator was written from the Dorado Hardware Manual and PARC's microcode
sources (AEmu, DMesa, Bootstrap/Initial, TriDisk); alanswx/xerox-dorado is
used only to cross-check behaviour.

## The machine

- Processor, control store (4K words), 16 tasks, ALU/ALUFM, shifter,
  stack, IFU and memory system (map, cache, pipe, base registers) at the
  64 ns cycle.
- Display controller (DispY, and DispM when `dorado.dispm` is set) with the
  terminal back channel for keyboard, mouse and keyset.
- Trident disk controller (T-80 and T-300 drives).
- 3 Mb Ethernet with the same emulated Pup boot, name and file server the
  Dolphin uses.

The machine boots the way a real Dorado does. At power-on (and at a boot
from the boot button) the baseboard loads Bootstrap and Initial into the
control store and starts Initial. Initial reads the keys held down: M, S,
L, C or T ask the Ethernet for boot file 110 to 114 (Alto/Mesa, Smalltalk,
Lisp, Cedar, Test). With none held it reads the microcode in the disk's
Initial region, and if the disk has none, asks the Ethernet for 110.
Choose the keys held at power-on in the machine settings (Boot ▸ Power-on
keys, `dorado.boot_keys`).

For every Dorado, including a disk-only machine, mirror Bootstrap and
Initial. Run `python3 scripts/parc-mirror.py -o archive --preset 1132-alto`
or use another 1132 preset below. Under Connectivity → Pup File server add
`archive/_CD8_/dorado` as `[_CD8_]<dorado>` and check **On**.
Expand the OS under **Pup File server** and add every other volume
listed for that preset. For example, Alto / Mesa also uses
`[IO]<Murray>` and `[Indigo]<PupGateway>`.
For Ethernet boots choose Local network services, enable Pup boot and pick
the matching [network boot preset](local-network-services.md#network-boot-presets).
The server builds the directory from the numbered files. The Smalltalk
preset needs a separately supplied DSemu Ethernet image for 3111.

An Alto pack (raw `.dsk` or `.diablo`, or a `.bfs` or `.disk` CopyDisk dump) mounted as the hard disk is
copied once into a T-300 image beside it (`<name>.dorado`), into the Alto
partition chosen in Storage (`dorado.alto_partition`, default 19, the
partition AltoMesaDorado boots from by default). The mapping from
Diablo addresses to Trident sectors is AltoDiabloDisk.mc's.

Storage also offers "All empty partitions" (`dorado.alto_partition=all`).
The import options apply when filling an empty partition. For example,
to run Harmony on a fresh Mesa 6 pack, choose the second drive, add the
three files and set Lisp.VirtualMem to `max`. The equivalent options are
`--set dorado.alto_disks=2 --set dorado.alto_add=LISP.RUN,DORADOLISPMC.EB,AltoD1MC.eb --set dorado.alto_vmem=max`.
Use 4 MW and the large-format monitor. With Pup boot enabled and the
sysout shared as LISP, type `lisp {DUNNOCK}<LISP>LISP.SYSOUT` at the
Executive. The Boot server folder in Connectivity (`dorado.boot_dir`) accepts
a manually prepared directory of numbered boot files.

## Results

| Software | Result |
| --- | --- |
| Alto OS 20/16, Alto Executive 12 (Mesa 6 basic disk), AltoMesaDorado microcode | Boots from the Trident to the Executive; `?` lists files. |
| Bravo 7.6 | Starts, inserts text, quits back to the Executive. |
| Alto Ethernet boot (no disk) | AEmu falls back to the Ethernet and boots boot file 0, DMT, which runs its memory test and bouncing logo and broadcasts its status. |
| Alto Mesa 6 (Mesa Compiler 6.1) | `compiler charIOPack` compiles (660 tokens, 390 code bytes) and returns to the Executive; `type compiler.log` shows the log. |

| Alto boot files over the Ethernet (BCPL Net Executive/13, booted by holding Backspace and `'` with the boot button) | Invaders, Pinball, Boggs, Calculator, Chat, CRTTest, Fly, Galaxian, KeyTest, MazeWar, Neptune, PPong, Reversi, Scavenger, TriEx, What, Johnsson, Messenger, DiEx, EtherWatch, FileStat, BFSTest, PupTest, ShowAIS, Murray (Mesa Net Executive 8.0c) and EDP run. MadTest reports RAM errors (it tests Alto RAM boards). AstroRoids, Clock, Kal, Pool, MissileCommand, StarWars and Trek stop in TeleSwat. |
| Interlisp-D Fugue.6 (9-Apr-84), DoradoLispMC | Boots to the top level on the large-format display; `(TIMES 6 7)` = 42. |
| Interlisp-D Harmony (20-Dec-84), DoradoLispMC | Boots to the top level; `(PLUS 3 4)` = 7. |
| Interlisp-D Koto (7-Feb-86), DoradoLispMC | Boots to the Interlisp-D Executive; `(EXPT 2 40)` = 1099511627776. |
| Interlisp-D Lyric (Xerox Lisp 27-Apr-87), DoradoLispMC with Koto's Lisp.run | Boots to the Exec (XCL); `(reduce (function +) (list 1 2 3 4 5))` = 15. |
| Contralto's archived Alto disks (`games`, `bcpl`, `nonprog`, `diag`) as `D1DISK` | Boot the Alto OS (version 20/16) to the Executive. `music` and `animation` start their own programs at boot, and `bravox54` stops in Swat with `BFSInit failed`; these three will be compared on the Alto emulator. |
| Smalltalk-76 (XM Smalltalk, `xmsmall.boot`), DSemu microcode (`SmalltalkDorado.eb`, 1981) | The Alto Executive/12 boots under DSemu; `Bootfrom xmsmall.boot` brings up Top View, the Classes browser and a UserView workspace. Expressions typed in Top View and ended with DOIT (the Alto LF key, F4 on the host) evaluate: `3+4` = 7, `30 factorial` = 265252859812191058636308480000000. |
| Cedar Net Executive 6.0c (from the Alto NetExec, `CedarNetExec`) | Runs; `?` lists its commands and the boot server's files. |
| Cedar 6.1 BasicCedar, ether-booted by CedarNetExec's `Cedar` command | Reaches the Cedar 6.1.0 login prompt on a blank T-300. Needs the DispM board for the 60 Hz process tick. |
| Murray set Cedar 5.2 (`BasicCedarDorado.pb`) and `CedarOthelloDorado.pb` | 5.2 drops into the germ's teledebug server (MP 815); Othello stops with MP 823 (boot file version 101, germ 102), as `CedarOthelloD0` does on the Dolphin. |

Only Fugue.6, Harmony, Koto and Lyric have Dorado Lisp microcode
(`DoradoLispMC.eb`) in the archives; Chorus, Carol, Fugue 4/5 and
Intermezzo survive with Dolphin microcode only.

![Alto Executive on the Dorado](img/img-d1-alto-exec.png)

![Bravo on the Dorado](img/img-d1-bravo.png)

![The Mesa compiler's log on the Dorado](img/img-d1-mesa-compiler.png)

## Interlisp-D

On a Dorado of 1983-86, Interlisp-D ran under the ordinary Alto/Mesa
microcode, and Lisp.run loaded its own microcode: MainInit (Fugue.5
LISPBCPLFILES.DM, July 1983) reads `DoradoLispMc.eb` from the Alto disk,
checks its version words and calls LoadRam (Alto opcode 61036, S-Group.mc)
with the jump flag, which starts it at RestartEmulator (1070) over the
running Alto emulator; at exit it loads `AltoD1Mc.eb` back the same way.
The L boot key (boot file 112) was already obsolete (DoradoBooting,
Jan-84): DoradoLispMC has no InitMap of its own, so cold-started by Initial
it halts at 300, as it would on the real machine.

So put Lisp.run, DoradoLispMC.eb and AltoD1Mc.eb on the Alto disk (or
`ftp Dunnock retrieve` them), and type `Lisp` with a sysout:

```
D1CTL=<dir> D1DISK=Mesa6.bfs D1MW=4 D1MONITOR=lf D0FTPDIR=LISP=<dir with LISP.SYSOUT> \
D1ALTODISKS=2 D1ALTOADD=Lisp.run,DoradoLispMC.eb,AltoD1Mc.eb D1ALTOVMEM=max \
$B --ignored dorado_session --nocapture
# then: type lisp {DUNNOCK}<LISP>LISP.SYSOUT|
```

- `D1MW=4`: Lisp places pages up to bank 26, so it needs at least 3 MW of
  real memory (4 modules of 64K chips; the microcode reads the module and
  chip-size bits from Config).
- `D1MONITOR=lf`: Lisp drives the 1024 x 808 large-format monitor.
- `D1ALTODISKS=2`: the Mesa 6 pack is one Diablo 44 (11368 pages); a sysout
  of 5000+ pages needs a Lisp.VirtualMem at least that large, so the pack
  is made a two-disk Alto file system (the second drive of the same AEmu
  partition) before `D1ALTOVMEM=max` makes the VirtualMem.

![Interlisp-D Fugue.6 on the Dorado](img/img-d1-lisp-fugue6.png)

![Interlisp-D Harmony on the Dorado](img/img-d1-lisp-harmony.png)

![Interlisp-D Koto on the Dorado](img/img-d1-lisp-koto.png)

![Xerox Lisp (Lyric) on the Dorado](img/img-d1-lisp-lyric.png)

## Smalltalk-76

`SmalltalkDorado.eb` is DSemu (January 1981): the Alto emulator plus the
Dorado Smalltalk-76 microcode, boot file 111. Hold S at power-on
(`D1KEYS=S`) with the boot server on. Its Alto emulator dates from the
T-80 Dorados: it knows only Alto partitions 1 to 5 (digit keys 1-5 pick
one) and boots partition 5 with no digit held, where AltoMesaDorado's
later emulator boots 19 and also takes 6-9 for 16-19 (AEm0.mc 154-193).
So copy the pack onto partition 5 (Settings > Storage, "Alto pack goes
in", or `D1PART=5`), or hold a digit for the partition it is on
(Settings > System, "Partition key", or `D1KEYS="S 3"`):

```
D1CTL=<dir> D1DISK=xmsmall.dsk D1PART=5 D1KEYS=S \
$B --ignored dorado_session --nocapture
# then: type Bootfrom xmsmall.boot|
```

`xmsmall.dsk` is PARC's XM Smalltalk pack, kept with the Contralto
disk images. Keys go to the view under the cursor; DOIT is the Alto LF key.

![Smalltalk-76 on the Dorado](img/img-d1-smalltalk76.png)

## Cedar

The PARC catalogue and Bitsavers searches found no Dorado Tajo, CoPilot
or XDE installation set. The June 1983 `OthelloDorado.pb!8` is a Cedar
4.x installer. With `Dorado.eg!3`, both `DoradoCedar.eb!6` and
`DoradoMesa.eb!4` stopped in the germ's teledebug server at MP 0915.

Holding C at power-on boots `CedarDorado.eb` (boot file 113) from the
Ethernet; that microcode then boots the installed germ from the disk, and
with no Cedar volume on the disk it stops at GermBootFailed (IM 6702 in
Cedar 6.1's Cedar.mb), as the real microcode does.

For a Cedar 6.1 Ethernet boot, use 4 MW, DispY + DispM, Large format,
a new T-300 and Power-on keys **NetExec (Backspace + quote)**. Enable
Local network services and Pup boot. Run
`python3 scripts/parc-mirror.py -o archive --preset 1132-cedar61`,
add the four enabled boot volumes in the example below and
choose **Network boot presets → Cedar 6.1**. Dunnock advertises
`CedarNetExec.boot` as `NetCedar.boot` so the Cedar command is unambiguous.
The preset supplies startup and boot files. For installation files add
`--cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts` to the mirror command
and share each volume with Pup File server enabled.

```ini
[dorado]
memory_mw = 4
dispm = true
monitor = lf
boot_keys = BS QUOTE
[localnet]
pup_boot = true
file_share.1.server = Cyan
file_share.1.name = Cedar6.1
file_share.1.dir = /path/to/archive/Cyan/Cedar6.1
file_share.2.server = IO
file_share.2.name = Murray
file_share.2.dir = /path/to/archive/IO/Murray
file_share.3.server = _CD8_
file_share.3.name = dorado
file_share.3.dir = /path/to/archive/_CD8_/dorado
file_share.4.server = Indigo
file_share.4.name = PupGateway
file_share.4.dir = /path/to/archive/Indigo/PupGateway
boot_preset = 1132-cedar61
```

At the BCPL Net Executive prompt enter `NetCedar`, then at Cedar Net
Executive 6.0c enter `Cedar`. The .eg and .pb already have their Ethernet
headers. The transfer reaches MP 812 and Cedar requests gateway information.
On a blank T-300 the display clears briefly, then shows `No System Volume`
and the login prompt.

For a new, empty T-300, enable the Pup File server before booting. Share
the three Cyan volumes above and an ordinary writable directory as
`[Ivy]<CedarUser>`. The [installer fonts](local-network-services.md#cedar-61-installer-fonts)
are part of the CedarFonts share.
Volumes with `MANIFEST.tsv` are read-only.

1. In Connectivity enable **Grapevine registration server**. Use **+**
   to add an enabled `CedarUser.pa` row with the kit password. Log in
   with that account. Cedar displays `GV...ok`. Answer **N** to automatic
   initialization.
2. At Iago, enter `set p`, then `Cedar Cyan Cyan` at the next prompt.
   Repeat with `User Ivy Ivy` and `Fonts $ Cyan`. Check all three with
   `list p`. Iago keeps them in memory until a system volume exists.
3. Enter `create u`. For a disk dedicated to Cedar, accept zero Alto
   partitions, answer **N** to previously formatted and **N** to password
   protection. Return accepts 32,000 VM pages on the 4 MW Dorado.
4. Check the proposed operations. **Y** erases RD0 and starts the format.

On the T-300, formatting and both verification passes completed without
errors. Iago created the Cedar volume and started creating the VM file.
On a separate T-80, the new volume booted and BringOver started. The
display later showed 815. A full desktop remains unverified.
On a separate T-80 the new volume booted, fetched the basic packages
from Cyan and prompted for a personal profile. Return at the filename
and declining another profile started BringOver. The run later displayed
815, the germ's teledebug server. Completion and the installed desktop remain unverified.

## Headless sessions

Save the required Pup volumes and boot rows in the machine configuration
and pass its path in `D1CONFIG`.

```
cargo test --release --lib --no-run
B=target/release/deps/dunnock-<hash>
D1CONFIG=dorado.cfg D1CTL=<dir> D1DISK=Mesa6.bfs $B --ignored dorado_session --nocapture
```

Commands are appended to `<dir>/cmd` (`type TEXT`, `key NAME down|up`,
`mouse DX DY`, `click l|m|r`, `shot FILE.png`, `save`, `quit`, and the
debugging commands `pc`, `hist N`, `until PC RING`, `va ADDR`, `br N OFF`,
`dev`, `im ADDR`, `ifum SET BYTE`, and `loadmc FILE.eb`, which loads a
microcode image into the control store and starts it). `boot` pushes the
boot button. `D1KEYS` holds boot keys at power-on (M, S, L, C, T),
`D1NOBOOTSERVER` leaves the built-in boot server off, `D1BOOTDIR` gives it
another directory, `D0FTPDIR` (`NAME=folder` entries, separated as in `PATH`) turns the file
server on for those folders.

## Cross-check against alanswx/xerox-dorado

The processor, memory and IFU were compared, area by area, with the
reference emulator's behaviour and the primary sources. Fixed from that
review: branch condition FF 067 tests Overflow' (D1Lang `~OVERFLOW'`, as 062
tests Carry'), which every signed Mesa jump uses; a BrkIns opcode is
consumed only when the IFU actually dispatches it, not on a NotReady trap;
BDispatch and BigBDispatch load Link from B (HM 1893-1895). Where the two
disagree and the Hardware Manual sides with Dunnock (StkError holds, FF
A-source ORed onto the shifter output, FF 266 reading the adjusted StkP),
Dunnock's behaviour was kept.

The second pass covered the I/O devices and the memory model:

- **Register maps agree.** Display TIOAs 0370-0377, disk 010-014, Ethernet
  015/016, the task numbers, and every Ethernet control and status bit match.
  The disk muffler decode (KSTATE, KSTAT, KRAM, KTAG) matches bit for bit.
  The reference reports a check-compare failure through ReadDataErr (031);
  Dunnock already does the same.
- **Where Dunnock follows the hardware more closely than the reference,
  Dunnock's version was kept:**
  - DispM terminal registers 0360-0367 drive a separate terminal controller
    (the reference folds them onto the DispY registers).
  - Memory references hold the processor for cache-hit and miss timing.
  - The cache picks its victim with Victim/NextV, not true LRU.
  - Mcr is decoded bit by bit.
  - TaskingOn takes effect two cycles later.
  - Pipe4 polarity is taken from the fault microcode.
  - The display, disk and Ethernet wake their tasks from modelled timing,
    not fixed cycle intervals.
- No new discrepancies needed fixing.
