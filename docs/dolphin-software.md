# Xerox 1100 (Dolphin, D0): software that runs, and how it was installed

This page lists every Dolphin software set Dunnock has been tested with,
how each was installed and booted, and what happened. The emulator was
written from Xerox's hardware documentation, logic drawings and microcode
sources (CHM `cyan/d0docs`, `cyan/d0logic`, `cyan/d0source`, `cyan/d0`), not
from another emulator.

The examples use the headless test harness, which shows the machine without
the UI:

```
cargo test --release --lib --no-run      # builds target/release/deps/dunnock-<hash>
B=target/release/deps/dunnock-<hash>
```

`$B mp_history --ignored --nocapture` runs the machine. Environment variables
choose what is mounted:

| Variable | Meaning |
| --- | --- |
| `D0ROMDIR` | ROM and boot-server directory. Default `roms/1100`. Boot server files are `boot/<octal BFN>.eb` (512-byte header, then the file). |
| `D0BOOT` | Keyboard boot selection: `alto-disk`, `alto-disk-2`, `pilot-disk`, `pilot-ether`, `alto-ether`, `alphamesa-ether`, `storage-test`. |
| `D0BOOTFILE` | Mount an SA4000 whose boot chain is this `.eb` microcode file (for example `InitialAltoD0.eb`). |
| `D0ALTODISK` | Install an Alto disk image (`.dsk`/`.bfs`) as Alto partition 1 of that SA4000. |
| `D0BLANKDISK` | Mount a freshly formatted, empty SA4000. |
| `D0LOADDISK` / `D0SAVEDISK` | Load an SA4000 image saved earlier; write the SA4000 to this path at the end (or on `save`). |
| `D0FTPDIR` | Directory served by the emulated Pup file server (name lookup, boot server, FTP retrieve and store). |
| `D0CARDS` | Storage cards in K words, for example `128,128,128,128`. Default four 96K cards. |
| `D0TERM=lf` | Large-format (LF) monitor instead of the CSL monitor. |
| `D0CTL` | Persistent session directory. Append commands to `<dir>/cmd`: `type <text>` (`\|` is Return, `^X` is Ctrl-X), `key <NAME> down\|up`, `shot <png>`, `save`, `state`, `mesa on\|off`, `quit`. `<dir>/status` holds the emulated time and the MP. |
| `D0STEPS` | Instruction limit for a non-interactive run (instructions, not milliseconds). |

## Results

| Software | Result |
| --- | --- |
| Interlisp-D Chorus, Carol, Fugue 4/5/6, Harmony, Intermezzo | Boots to the Lisp top level. |
| Interlisp-D JCAI sysout | Falls into Raid, "Called from uCode 303Q" (open). |
| Interlisp-D Koto, Lyric, Medley | Not supported on the Dolphin by Xerox (Koto's Lisp.run says "Dolphin not supported"). |
| Alto emulation, Mesa 6 (AltoD0/AMesa microcode) | Alto Executive; the Mesa compiler compiles programs. |
| Pilot Othello 11.0i (Apr-84) and 11.0 (Sep-84), ether boot | Reaches MP 990. Online, Create Physical Volume, List Logical Volumes, Open/Fetch Boot File/Germ Fetch over the emulated Pup FTP server all work. |
| Pilot Othello 10.0 (Sierra, Jun-83), via Alto NetExec and MesaNetExec 8.0 | Reaches MP 990. Create Physical Volume is under investigation (MP 915 afterwards). |
| Pilot Tajo and CoPilot (Portola Klamath, Sep-84) | Boot to their displays, then stall: Pilot's cached label for the temporary-file list (file 12) is marked permanent while the disk label says temporary, so writes of its page 0 never pass the label check. The IOCB label is Pilot's own, so this is not an RDC fault; still under investigation. Every component must come from one release: labels written by the Apr-84 Othello have the file ID in a different word than the Sep-84 germ and Pilot expect (MP 915/921). |
| EDmicroDiagnostics (Rev 1.1) | EDALU, EDTimex, EDCym, EDRMex, EDTNF, EDTask, EDMemEx, EDMemAbort, EDField, EDCSex, EDSmallMem, EDBitBlt and EDPackets pass. |

## Interlisp-D

Each Lisp release is an Alto-emulator program (`Lisp.run`), its Lisp
microcode (`DolphinLispMC.eb`) and a sysout. The harness builds an SA4000
from the Mesa 6 basic disk and adds the release's files:

```
D0BOOTFILE=InitialAltoD0.eb D0ALTODISK=Mesa6-14.bfs D0TERM=lf D0CARDS=128,128,128,128 \
D0ALTOADD=Lisp.run,DolphinLispMC.eb,AltoD0MC.eb D0ALTOVMEM=max \
D0FTPDIR=<dir holding LISP.SYSOUT> D0TYPE='38000:lisp {DUNNOCK}<LISP>LISP.SYSOUT|' \
D0STEPS=4300000000 $B mp_history --ignored --nocapture
```

The sysout is fetched from the emulated file server. A run takes about 425
emulated seconds to reach "Please enter name of system init file".

## Alto Mesa

```
D0CTL=<dir> D0BOOTFILE=InitialAltoD0.eb D0ALTODISK=Mesa6-14.bfs D0TERM=lf \
D0CARDS=128,128,128,128 $B mp_history --ignored --nocapture
```

Then type `compiler charIOPack|` and `type compiler.log|`.

## Pilot (Othello, Tajo, CoPilot)

Othello is booted over the Ethernet (`D0BOOT=pilot-ether`). The boot server
gives it the germ (BFN 4010) and Othello (BFN 4011) from `D0ROMDIR/boot`.
To use the Sep-84 Portola Klamath release, put its `D0.germ` and
`OthelloD0.boot` there, each behind a 512-byte header, and serve
`TajoD0.boot`, `CoPilotD0.boot` and `D0.germ` from `D0FTPDIR`.

In Othello:

1. `Online`, drive `RD0`.
2. `Create Physical Volume`: name `Pilot`, three logical volumes: Othello
   (3000 pages, debugger), Tajo (26000, normal), CoPilot (the rest,
   debugger); no Alto volume, no diagnostic cylinder. The label sweep over
   all 202 cylinders takes a few emulated minutes, and Othello stays busy for
   a while after it.
3. `Open` any host (the emulated server answers every name), then
   `Fetch Boot File` into Tajo and CoPilot, and `Germ Fetch` the matching
   germ into each.
4. `Boot`, logical volume `CoPilot`.

In Sep-84 Othello, Backspace aborts the command being typed.

### Pilot 8.0 to 10.0 (Trinity to Sierra): through the Alto NetExec

Pilot 8 to 10 need a germ that the 11.0 Initial microcode cannot start
(MP 905), and their own Initial (`InitialPilot.eb`) boots only from the disk.
As on a real Dolphin, the way in is the 3 Mb Alto ether boot. Put these files
in `D0ROMDIR/boot`:

| File | Contents |
| --- | --- |
| `3400.eb` | `Initial.eb` from [Indigo]<D0>Trinity (the 3 Mb boot-server Initial). |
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
990. Othello 10 finds no time server, so give the time by hand.

## Microdiagnostics

`$B microdiag --ignored --nocapture` runs the Xerox EDmicroDiagnostics the
way Midas does: it loads `kernel.MB`, lets the Kernel's timer task run
refresh, then loads the test and starts it at `GO`. `D0DIAG` names the
`.MB` file, optional RM symbol settings and a stop label, for example
`D0DIAG='edfield.MB@PASSED-EDFIELD-TEST'`. The stop labels are the ones the
Midas `*Log.midas` scripts test for.
