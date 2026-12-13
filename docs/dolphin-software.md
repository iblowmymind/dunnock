# Xerox 1100 (Dolphin, D0): software that runs, and how it was installed

This page lists every Dolphin software set Dunnock has been tested with,
how each was installed and booted, and what happened. The emulator was
written from Xerox's hardware documentation, logic drawings and microcode
sources (CHM `cyan/d0docs`, `cyan/d0logic`, `cyan/d0source`, `cyan/d0`), not
from another emulator.

For normal use, [mirror a network boot preset](local-network-services.md#network-boot-presets)
and expand the matching entry under Connectivity → Pup File server.
Enable the listed volumes, including `[Cyan]<D0>`, `[IO]<Murray>`
and `[Indigo]<PupGateway>`. Pilot also needs `[_CD8_]<portola>`. Use `1100-alto` for Alto or Lisp
(including the InitialAltoD0 file for disk imports), `1100-pilot` for
April Othello, `1100-klamath` for September Tajo and CoPilot, or
`1100-cedar52` for BasicCedar. Select Local network services,
enable Pup boot and add the matching preset under Boot server.
At BCPL Net Executive use `NetCedar` for Cedar Net Executive.

The examples below use the headless test harness, which shows the machine without
the UI:

```
cargo test --release --lib --no-run      # builds target/release/deps/dunnock-<hash>
B=target/release/deps/dunnock-<hash>
```

`$B mp_history --ignored --nocapture` runs the machine. Environment variables
choose what is mounted:

| Variable | Meaning |
| --- | --- |
| `D0ROMDIR` | The harness defaults to `roms/1100` for EPROMs. For network boots supply a separate directory containing copies of the EPROMs and your own `boot/<octal BFN>.eb` (512-byte header, then the file). |
| `D0BOOT` | Keyboard boot selection: `alto-disk`, `alto-disk-2`, `pilot-disk`, `pilot-ether`, `alto-ether`, `alphamesa-ether`, `storage-test`. |
| `D0BOOTFILE` | Mount an SA4000 whose boot chain is this `.eb` microcode file (for example `InitialAltoD0.eb`). |
| `D0ALTODISK` | Install an Alto disk image (`.dsk`/`.bfs`) as Alto partition 1 of that SA4000. |
| `D0ALTOKEEP`, `D0ALTODEL`, `D0ALTOADD`, `D0ALTOVMEM`, `D0ALTOLS` | Change that Alto pack before installing it: keep only the named files, delete the named files, add host files (a trailing `.1` is dropped), make a `Lisp.VirtualMem` of N pages (or `max`), list the files. |
| `D0BLANKDISK` | Mount a freshly formatted, empty SA4000. |
| `D0LOADDISK` / `D0SAVEDISK` | Load an SA4000 image saved earlier; write the SA4000 to this path at the end (or on `save`). |
| `D0FTPDIR` | Folders published by the emulated Pup file server, as `NAME=folder` entries separated as in `PATH` (a bare folder is published under its own name). `<NAME>sub>file` is `folder/sub/file`; nothing else is looked up. |
| `D0CARDS` | Storage cards in K words, for example `128,128,128,128`. Default four 96K cards. |
| `D0TERM=lf` | Large-format (LF) monitor instead of the CSL monitor. |
| `D0CTL` | Persistent session directory. Append commands to `<dir>/cmd`: `type <text>` (`\|` is Return, `^X` is Ctrl-X), `key <NAME> down\|up`, `mouse <dx> <dy>`, `click\|press\|release l\|m\|r`, `shot <png>`, `dump <file>`, `save`, `state`, `mesa on\|off`, `quit`. `<dir>/status` holds the emulated time and the MP. |
| `D0SPINUP` | Milliseconds before the SA4000 comes ready. Boot reads Initial from a ready disk and ether-boots only when the disk is not ready, so this lets a machine with an installed disk ether-boot (on a real Dolphin, by switching the disk off and on). |
| `D0STEPS` | Instruction limit for a non-interactive run (instructions, not milliseconds). |

## Results

| Software | Result |
| --- | --- |
| Interlisp-D Chorus, Carol, Fugue 4/5/6, Harmony, Intermezzo | Boots to the Lisp top level. |
| Interlisp-D JCAI sysout | Falls into Raid with "Called from uCode 303Q" (FaultInFault) using the February 1985 Intermezzo microcode. A matching Dolphin microcode file is still missing. |
| Interlisp-D Koto | The early loaders reach Raid, "Called from uCode 42524Q". Later loaders say "Dolphin not supported". |
| Interlisp-D Lyric, Medley | No working Dolphin release found. |
| Alto emulation, Mesa 6 (AltoD0/AMesa microcode) | Alto Executive; the Mesa compiler compiles programs. |
| Pilot Othello 11.0i (Apr-84) and 11.0 (Sep-84), ether boot | Reaches MP 990. Online, Create Physical Volume, List Logical Volumes, Open/Fetch Boot File/Germ Fetch over the emulated Pup FTP server all work. |
| Pilot Othello 10.0 (Sierra, Jun-83), via Alto NetExec and MesaNetExec 8.0 | Sets its clock from the emulated time server. Create Physical Volume, Fetch Boot File, Germ Fetch, Initial and Pilot Microcode Fetch, Set Physical Volume Boot Files and Boot all work. Needs 512K words (`D0CARDS=128,128,128,128`); with 384K, Create Physical Volume calls the debugger (MP 915). |
| Pilot Tajo 10.0 and CoPilot 10.0 (Sierra, Mar-83) | Boot from the disk to their desktops (about 140 emulated seconds). The Executive opens from its tiny window, and its commands run. Setting the debugger pointers (Tajo to CoPilot) is still open. |
| Pilot Tajo and CoPilot (Portola Klamath, Sep-84) | Tajo 11.0 boots from disk in about 140 emulated seconds. Executive commands and switching between Tajo and CoPilot work. Pilot recovers from the temporary-file list label mismatch on file 12. Mixing April Othello with the September germ and Pilot can give MP 915/921. |
| Smalltalk-80, 1100 Customer Version 3 (15-Nov-82) | Under Alto emulation: loads its microcode, boots the image to the full-width desktop, browses classes and method source, and compiles and evaluates expressions (`30 factorial printIt` gives the right 33-digit answer). |
| Cedar 5.2 (BasicCedar, Murray set), via CedarNetExec 6.0c | Boots and initializes the VM, storage, file and communication layers (MP 845 to 870), then looks for a `BasicLoadees` command file it cannot find: the 5.3 loadees and `.bcd` files are not set up (open). The Murray set's `CedarOthelloD0` stops with MP 823 because its boot file is version 101 and its germ wants 102; the files themselves don't match. |
| Alto boot files from the NetExec | AstroRoids, Invaders, Galaxian, MazeWar, Reversi, PinBall, PPong (Polish Pong), MissileCommand, Calculator, Chat, CopyDisk, DiEx, DMT, CRTTest, KeyTest, EtherWatch, Messenger, Neptune, NewOs, Scavenger, ShowAIS and What all start; FTP and Fly start with an Alto disk mounted. Clock, Kal, Pool, StarWars and Trek stop in TeleSwat with or without one (still open; they will be compared on the Alto). |
| EDmicroDiagnostics (Rev 1.1) | EDALU, EDTimex, EDCym, EDRMex, EDTNF, EDTask, EDMemEx, EDMemAbort, EDField, EDCSex, EDSmallMem, EDBitBlt, EDPackets and EDTMP pass. (EDRDCD and EDUTVFC1 are in the archive only as source.) |

Retest after the hardware audit (13-Dec-26): Othello 11.0i Create Physical
Volume (three logical volumes, label sweep, List Logical Volumes), Alto Mesa
6 (compiles `charIOPack`), Smalltalk-80, Interlisp-D Chorus, Carol 9.6 and
Harmony pass again. All eight Interlisp-D releases (Chorus, Fugue 4, 5 and 6, Carol, Carol 9.6, Harmony and Intermezzo) again boot to the Lisp top level and ask for the init file.

The Dorado hardware notes gathered for the next emulator are in
[`dorado/`](dorado/): processor, memory and IFU, I/O and boot.

## Interlisp-D

In Settings, Storage, choose a fresh copy of `Mesa6-14.bfs` as the rigid
disk and tick "Build an SA4000 from the selected Alto pack". The three
import fields below are Keep only, Add files and Lisp.VirtualMem. For
[Harmony](https://xeroxparcarchive.computerhistory.org/eris/lisp/harmony/basics/.index.html)
use the 21-Dec-84 sysout, with the version suffix removed. Share its folder
as LISP on the local Pup File server.

```sh
dunnock --type 1100 --hd Mesa6-14.bfs --set dolphin.import_alto=true \
  --set dolphin.storage_boards=4 --set dolphin.storage_card_kwords=128 \
  --set dolphin.alto_keep=Sys.Boot,Executive.Run,Swat,Swatee,Sys.Errors,SysFont.al,User.cm,Ftp.Run,Com.cm,Rem.cm \
  --set dolphin.alto_add=LISP.RUN,DOLPHINLISPMC.EB,AltoD0MC.eb --set dolphin.alto_vmem=max \
  --net local --set localnet.file_server=true --set localnet.file_share.1.on=true \
  --set localnet.file_share.1.name=LISP --set localnet.file_share.1.dir=/path/to/sysouts
```

At the Executive type `lisp {DUNNOCK}<LISP>LISP.SYSOUT`. Harmony reaches
the system init file prompt. The first start writes InitialAltoD0 and the
Alto partition to `Mesa6-14.bfs.sa4000`. Later starts use that disk, so
use another pack name to try a different release. Remove files by name
with `dolphin.alto_del`. The import also accepts single-drive 12-sector
packs. BasicMesa.disk and MesaProg.BFS both reach the Executive.

With the [Koto sysout of 7-Feb-86](https://xeroxparcarchive.computerhistory.org/eris/lisp/koto/basics/.index.html)
and its DolphinLispMC.eb, both Lisp.run!1 and Lisp.run!2 enter Raid after
the transfer. The [Phylum copies](https://xeroxparcarchive.computerhistory.org/phylum/lisp/koto/basics/.index.html)
of Lisp.run!3 through !5 contain the explicit Dolphin rejection.

### Test harness

Each Lisp release is an Alto-emulator program (`Lisp.run`), its Lisp
microcode (`DolphinLispMC.eb`) and a sysout. The harness builds an SA4000
from the Mesa 6 basic disk and adds the release's files:

```
D0BOOTFILE=InitialAltoD0.eb D0ALTODISK=Mesa6-14.bfs D0TERM=lf D0CARDS=128,128,128,128 \
D0ALTOKEEP=Sys.Boot,Executive.Run,Swat,Swatee,Sys.Errors,SysFont.al,User.cm,Ftp.Run,Com.cm,Rem.cm \
D0ALTOADD=Lisp.run,DolphinLispMC.eb,AltoD0MC.eb D0ALTOVMEM=max \
D0FTPDIR=LISP=<dir holding LISP.SYSOUT> D0TYPE='38000:lisp {DUNNOCK}<LISP>LISP.SYSOUT|' \
D0STEPS=4300000000 $B mp_history --ignored --nocapture
```

Use the release's own `AltoD0MC.eb`. `D0ALTOKEEP` trims the Mesa 6 pack
so that `Lisp.VirtualMem` gets about 8000 pages. A run on the full pack
(under 2000 pages) with the staged `AltoD0MC.eb` stops in Swat with
"Trap instruction 67404".
The sysout is fetched from the emulated file server. A run takes about 425
emulated seconds to reach "Please enter name of system init file".

## Alto Mesa

```
D0CTL=<dir> D0BOOTFILE=InitialAltoD0.eb D0ALTODISK=Mesa6-14.bfs D0TERM=lf \
D0CARDS=128,128,128,128 $B mp_history --ignored --nocapture
```

Then type `compiler charIOPack|` and `type compiler.log|`.

## Smalltalk-80

The Xerox 1100 Smalltalk-80 release (Customer Version 3, 15-Nov-82) runs
under the Alto emulator. Its `.sources` file is split across two archive
disks: join part 1 (204 KB) and part 2 (1.15 MB), in that order, to get the
1,355,954-byte file. The Alto Mesa pack has room once its four largest
images are deleted:

```
D0CTL=<dir> D0BOOTFILE=InitialAltoD0.eb D0ALTODISK=Mesa6-14.bfs D0TERM=lf \
D0CARDS=128,128,128,128 \
D0ALTODEL=XDebug.image,Laurel.image,Compiler.image,Bravo.Run \
D0ALTOADD=mc1100st80-82-11-15-customer.run.1,1100st80-82-11-15-customer.run.1,\
st80-82-11-15-customer.im.1,st80-82-11-15-customer.sources.1 \
$B mp_history --ignored --nocapture
```

At the Executive, type `mc1100st80-82-11-15-customer.run` (it loads the
Smalltalk microcode and restarts the Executive on the full-width display),
then `1100st80-82-11-15-customer.run st80-82-11-15-customer.im`. The
desktop appears after about 40 emulated seconds. The left button selects,
the middle button gives the text menu (`printIt`, `doIt`, `accept` and so on).

`D0ALTODEL` deletes files from the Alto pack, and `D0ALTOLS` lists its
files with their sizes in pages. Keeping only a minimal file set
(`D0ALTOKEEP`) is not enough for Smalltalk: its interpreter stops in Swat
with an unrecoverable disk error at address 0 (check error, command 120).
This happens only when the space the interpreter allocates comes from pages
that `D0ALTOKEEP` freed. If a filler file occupies those pages, Smalltalk
starts, with the image in the same place. The cause is still open.

![Smalltalk-80 on the Dolphin](img/img-d0-smalltalk80.png)

## Alto boot files and Cedar through the NetExec

With the Murray set of boot files in `D0ROMDIR` (Initial, the Alto NetExec
and `BootDirectory`), the boot server lists all the boot files in its
directory: the boot directory reply is split into packets of at most 532
bytes. Type a boot file name at the NetExec to start it, for example
`Invaders.boot`. FTP needs an Alto file system: mount one with
`D0BOOTFILE=InitialAltoD0.eb D0ALTODISK=...` (with `InitialAltoD0.eb` in
`D0ROMDIR/boot`) and keep `D0BOOT=alto-ether`.

`CedarNetExec.boot` (6.0c) boots `BasicCedar` (Cedar 5.2); see the results
table. The `dump <file>` session command writes the first 2 MiB of real
memory (big-endian words) followed by the map, for looking at a stopped
world.

## Pilot (Othello, Tajo, CoPilot)

For the September 1984 release, run
`python3 scripts/parc-mirror.py -o archive --preset 1100-klamath`.
Choose **Klamath 11.0 / AlphaMesa (September 1984)** under both Pup File
server and Boot server. Enable the four volumes above, Pup boot and Pup FTP.
Start a blank SA4000 with six 96K boards and **alphamesa-ether** (BS V).
Initial loads Pilot, the germ and Othello from Murray (43001–43003 octal).
The last two files include the Ethernet header. Their payloads match the
Portola disk files byte for byte. Check for **Othello 11.0 of 30-Sep-84**
before labelling the disk. The older **Pilot / Othello 11** preset with
`pilot-ether` starts April's 11.0i.

In Othello:

1. `Online`, drive `RD0`. Press Ctrl-P at `NeedsScavenging` on the blank disk.
2. `Create Physical Volume`: name `Pilot`, three logical volumes: Othello
   (3000 pages, debugger), Tajo (26000, normal), CoPilot (the rest,
   debugger); no Alto volume, no diagnostic cylinder. The label sweep over
   all 202 cylinders takes a few emulated minutes, and Othello stays busy for
   a while after it.
3. `Open` any host (the emulated server answers every name), then
   `Fetch Boot File` into Tajo and CoPilot, and `Germ Fetch` the matching
   germ into each. Use `<portola>Klamath>TajoD0.boot`,
   `<portola>Klamath>CoPilotD0.boot` and `<portola>Klamath>D0.germ`.
   Use Tajo's germ for the physical volume.
4. Fetch `<portola>Klamath>InitialPilotD0.eb` into RD0 and
   `<portola>Klamath>PilotD0.eb` into both volumes. Use Tajo's Pilot
   microcode for the physical volume. Set Physical Volume Boot Files
   from Tajo, selecting the boot file, Pilot microcode and germ.
5. `Boot`, logical volume `CoPilot`. The first boot creates the debugger
   and debuggee outload files and switches to Tajo. Keep the same memory
   size on subsequent boots. A 512K outload can halt at MP 200 on a 576K machine.
6. Cold boot with `pilot-disk` and Pup boot enabled. In Tajo, choose **Exec Ops → CoPilot → GO**.
   When CoPilot asks `You called?`, type `P` and Return to resume Tajo.

In Sep-84 Othello, Backspace aborts the command being typed. Ctrl-W
removes a suggested word. On a blank SA4000, allow about 40 emulated
seconds at MP 0048 before Initial loads over Ethernet.

### Other Pilot 11 media

For Calaveras Tajo 11.1, add the December image to the same mirror.

```sh
python3 scripts/parc-mirror.py -o archive --preset 1100-klamath --shallow --match 'TajoD0.boot!1' _cd8_/portola/calaveras
```

On a fresh disk repeat steps 1–4 above, substituting
`<portola>Calaveras>TajoD0.boot` for the Tajo boot file only. Boot Tajo
with empty switches and cold-start with `pilot-disk` and Pup boot enabled.
Executive 11.1 came up with the install shares removed. Switching to the
September CoPilot from this build is untested.

| Set | Installation and disk boot |
| --- | --- |
| Cyan, December 1983 | April Othello 11.0i installed both worlds. Tajo entered teledebug at MP 0915 after MP 0960. CoPilot with `D0.germ!1` stopped at MP 0923 (label check). |
| Portola Klamath ENX, July 1984 | Othello 11.0l reached MP 0990, then trapped on Open at MP 0020. September Othello installed CoPilot ENX. Disk boot stopped at MP 0937. |
| Calaveras ENX, February 1985 | Both Portola and PupGateway Tajo images installed and stopped at MP 0937. ENX expects 10 Mb Ethernet. Dunnock's Dolphin has 3 Mb EthernetOne. |

MP 0937 means time unavailable. On the working September release check
that **Pup boot server** is still enabled, even when booting from disk.
The standalone XDE sets found on Bitsavers target the 8010 and 6085.

### Pilot 8.0 to 10.0 through the Alto NetExec

For Sierra in the regular emulator start with the **Pilot / Othello 11**
preset, four 128K boards and a blank SA4000. Mirror the additional files.

```sh
python3 scripts/parc-mirror.py -o archive --preset 1100-pilot --shallow --match 'Initial.eb!*' --match 'InitialPilot.eb!*' --match '*D0.*' cyan/d0/trinity _cd8_/portola/sierra
```

Use the four preset volumes. Set Pup 3400 to `[Cyan]<D0>Trinity>Initial.eb`,
3421 to `[_CD8_]<portola>Sierra>PilotD0.eb` and 4010 and 4011 to copies
of Sierra's germ and Othello with Ethernet headers. Choose `alto-ether`,
enter `MesaNetExec.boot`, then `Othello`. Othello 10.0 fetched both boot
files from `<portola>Sierra>`. Choosing the CoPilot germ for the physical
volume stopped at MP 0915. Declining let the first transfer finish and
the second germ stopped at the same code.

#### Separate harness procedure

Pilot 8 to 10 need a germ that the 11.0 Initial microcode cannot start
(MP 905), and their own Initial (`InitialPilot.eb`) boots only from the disk.
As on a real Dolphin, the way in is the 3 Mb Alto ether boot. Put these files
in `D0ROMDIR/boot`:

| File | Contents |
| --- | --- |
| `3400.eb` | `Initial.eb` from `[Cyan]<D0>Trinity>` (the 3 Mb boot-server Initial). |
| `3411.eb` | `AltoD0.eb`. |
| `3421.eb` | The release's `PilotD0.eb`. |
| `4010.eb`, `4011.eb` | The release's germ and `OthelloD0.boot`, each behind a 512-byte header. |
| `10.eb` | The Alto `NetExec.Boot` ([Indigo]<AltoSource>, 1-Jul-83). |
| `100.eb` | `MesaNetExec.boot` (8.0 to 10.0). |
| `BreathOfLife` | The 254-word Alto Ethernet boot loader, as the words of `bootLoaderProgram` in [Indigo]<PupGateway>EtherBoot.mesa. |
| `BootDirectory` | Boot file numbers and names, in the format of [Indigo]<Portola>BootDirectory.txt. |

The boot server broadcasts the loader as a Breath of Life packet (type 602b)
every five seconds. Initial loads the Alto emulator (MP 114) and gets the
NetExec (boot file 10). Type `MesaNetExec.boot`, then `Othello` and Return
to confirm. The NetExec reaches MP 1536; Othello 10.0 (22-Jun-83) reaches MP
990. It gets the time from the emulated time server.

To install Sierra on a blank disk, boot with `D0CARDS=128,128,128,128
D0BLANKDISK=1`, with `CoPilotD0.boot`, `TajoD0.boot`, `D0.germ`,
`PilotD0.eb` and the release's `InitialPilot.eb` in a share of `D0FTPDIR`
named `BOOT` (each file name below is typed as `<BOOT>name`). In Othello:

1. `Online` `RD0`; type Ctrl-P at `NeedsScavenging`.
2. `Create Physical Volume`: drive `RD0`, no bad page table, name `Sierra`,
   three logical volumes, no Alto volume, no diagnostic cylinder; `CoPilot`,
   `Tajo` and `User` at the default 15007 pages, type normal.
3. `Open` any host. `Fetch Boot File` `CoPilot` `CoPilotD0.boot` and `Tajo`
   `TajoD0.boot`. `Germ Fetch` `D0.germ` into both (for the physical volume
   from CoPilot). `Initial Microcode Fetch` `RD0` `InitialPilot.eb`. `Pilot
   Microcode Fetch` `PilotD0.eb` into both.
4. `Set Physical Volume Boot Files` from `Tajo` (boot file, Pilot microcode
   and germ).

After that, `D0BOOT=pilot-disk` boots Tajo from the disk. Pilot 10 broadcasts
an NS routing request at start-up and waits (with the hourglass) until a
router answers; the emulated server answers for network 1. To return to
Othello, ether-boot with `D0SPINUP=100000 D0BOOT=alto-ether`.

In Othello 10, a new character replaces some defaults but appends to others,
so type Backspace (`^H`) over a default before giving a new name. Commands
complete on Return (`Set P` then Return is `Set Physical Volume Boot
Files`).

## Microdiagnostics

`$B microdiag --ignored --nocapture` runs the Xerox EDmicroDiagnostics the
way Midas does: it loads `kernel.MB`, lets the Kernel's timer task run
refresh, then loads the test and starts it at `GO`. `D0DIAG` names the
`.MB` file, optional RM symbol settings and a stop label, for example
`D0DIAG='edfield.MB@PASSED-EDFIELD-TEST'`. The stop labels are the ones the
Midas `*Log.midas` scripts test for.

EDPACKETS expects the memory to be set up by EDMEMEX first, as its Midas
chain does; without that it stops at `BADOUTSTATUS`. Chain them:

```
D0DIAG="edmemex.MB?MAXMAPPASS=1@FULLMODULE;edpackets.MB@PASSED-EDPACKETS-TEST" \
$B microdiag --ignored --nocapture
```

EDMEMEX and EDMEMABORT need `D0STEPS` above 200 million. A failing test stops
at a `BREAK at <addr> <label>` line naming the error label.

EDTMP tests the TMS1000 time-of-day and power controller and the
maintenance panel, and needs an operator. Run it as its Midas files do:

```
D0DIAG='edtmp.MB@PASSED-EDTMP-TEST' D0DIAGWAIT=WAIT1MIN=61 \
D0DIAGRESTART=D0POWERON $B microdiag --ignored --nocapture
```

`D0DIAGWAIT` lets the operator wait 61 seconds at the `Wait1min` breakpoint
while the TMS1000 keeps counting. The test then sets an alarm and turns the
D0 off; the TMS1000 turns it back on a minute later, and `D0DIAGRESTART`
does what `EDTMP2.midas` does (Boot, load EDTMP, start at `D0POWERON`). The
TMS1000 model follows the protocol in EDTMP's own comments. Its firmware is
not in the archives.
