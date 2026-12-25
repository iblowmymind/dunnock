# Extra usage information

## Where things are kept

The manager keeps one folder per machine in its data folder:
`~/Library/Application Support/dunnock` on macOS, the folder holding
`dunnock.exe` on Windows, `$XDG_DATA_HOME/dunnock` or
`~/.local/share/dunnock` elsewhere. `DUNNOCK_DATA_DIR` names another.

```text
dunnock/
  gui.cfg              the manager's own preferences
  machines/
    my-star/
      my-star.cfg      the machine's configuration
      disks/           disks made for it by Settings or New Machine
```

Paths inside a machine's folder are saved relative to its configuration
file, so the folder can be moved or copied whole. Disks elsewhere are used
where they are.

## Configuration file format

A configuration is a text file of `[section]` headings and `key = value`
lines; `#` and `;` start comment lines. `dunnock --print-config` prints the
effective one with every key, which is the easiest reference:

```bash
dunnock --machine my-star --print-config
```

The sections are `[machine]` (name, type, memory, host ID), `[disks]`,
`[network]`, `[serial]`, `[time]`, `[display]`, `[boot]`, `[6085]` (the
6085's system configuration), and one per machine family for its own
settings (`[alto]`, `[dorado]`, `[dolphin]`, `[viewboard]`, `[localnet]`).
Any key can also be set for one run with `--set SECTION.KEY=VALUE`.

`[machine] speed_limit` is how fast the machine's window runs it: a percentage
of the real machine's speed from `25%` to `1000%`, or `unlimited` (`--fast`).

An 860 has two drives: `[disks] floppy` (or `--floppy`) is the disc in the left
one, which it starts from, and `floppy2` (`--floppy2`) the disc in the right one.
`[x860] page = partial` gives it the 25-line screen instead of the full page.
What is known of the machine is in [xerox-860.md](xerox-860.md).

A serial port (`[serial] rs232`, `dce`) is one of:

| Value | The port is |
|---|---|
| `none` | not connected |
| `console` | a terminal window, opened when the machine starts |
| `listen:PORT` | a TCP server on 127.0.0.1, one client at a time |
| `connect:HOST:PORT` | a TCP client, which dials again if the peer goes away |
| `file:PATH` | appended to a file |
| `printer[:PAPER]` | a character printer; the job is printed once the guest has been quiet for five seconds |
| `4045[:PAPER]` | a Xerox 4045 in Diablo 630 emulation |

A 6085 or 8010 guest may put its port into the bit-synchronous mode, as
ViewPoint's RemoteCom does for a remote workstation and a Mail Service for its
mail gateway. Over `listen` and `connect` each frame then has its length in two
bytes in front, high byte first. To dial into Drongo,
give its Internetwork Routing Service a dedicated circuit that answers at
`:PORT` and is part of a clusternet, and set the port to `connect:HOST:PORT`.

## Command line arguments

`dunnock --help` lists them all. With no arguments the manager opens;
`--machine NAME` or `-config FILE` names a machine, and `-start` starts it.

On Windows a shell does not wait for Dunnock, as for any program with windows
of its own: start it with `start /wait dunnock ...` in the Command Prompt when
the next command has to wait. Text goes to the shell's window until Dunnock
opens a window of its own.

## Headless runs and automation

`--headless` runs a machine without a window, for `--seconds S` of emulated
time (`0`: until `quit` on standard input, or until standard input closes).

| Option | Effect |
|---|---|
| `--screenshot PATH` | write the screen as PNG at the end |
| `--shot-every S` | also write `PATH.<n>.png` every S emulated seconds |
| `--type-text TEXT@T` | type TEXT at emulated time T (`\n` is Return), at the speed of Edit > Type Clipboard Text |
| `--key NAME@T` | press and release a key at time T |
| `--tty-text TEXT@T` | send TEXT to the maintenance TTY at time T |
| `--swap PATH@T` | change the floppy at time T |
| `--print-mp` | log maintenance-panel code changes |
| `--realtime` | run at the real machine's speed, for network peers that keep wall-clock time |

While a machine runs, with or without a window, commands can be typed on
standard input. In the window they go to the machine whose window last had
the focus.

| Command | Effect |
|---|---|
| `floppy PATH`, `eject` | change or remove the floppy |
| `floppy2 PATH`, `eject2` | the same for the second drive of an 860 |
| `type TEXT`, `tty TEXT` | type on the keyboard, or at the maintenance TTY |
| `key NAME`, `keydown NAME`, `keyup NAME` | press and release, hold, or let go of a key, named as on your keyboard (`F2`, `Up`, `ScrollLock`, `KP7`) |
| `scan CODE`, `scandown CODE`, `scanup CODE` | the same for a raw code of the emulated keyboard |
| `mouse DX DY` | move the mouse |
| `click [left\|middle\|right]`, `press`, `release` | mouse buttons |
| `screenshot PATH` | save the screen as PNG |
| `dumpmem PATH`, `peek ADDR [LEN]` | write or print the machine's memory (on an 8010 also the control store and the CP's registers) |
| `reset`, `status`, `quit` | power-cycle, print a status line, save the disks and exit |

Typed input is queued and played at a typist's pace as the machine runs; a
paused machine gets none of it until it is resumed.

## The keyboard while the mouse is captured

Clicking the screen gives the machine the mouse and the whole keyboard: neither
Dunnock's shortcuts nor the desktop's act until Ctrl-Alt (Cmd-Alt on macOS)
releases them. A few keys never reach a program:

| Host | Not taken |
|---|---|
| macOS | the globe key, the power button, and the top row's brightness and sound keys (hold fn for F1 to F12). No permission is needed |
| Windows | Ctrl+Alt+Del and Win+L |
| Linux, X11 | the console switches, Ctrl+Alt+F1 to F12 |
| Linux, Wayland | what the desktop keeps back. It may ask you first; the status bar says when it cannot be asked at all |

## Keys

Help > Keyboard shows your keyboard with what each key is on the machine, and
the machine's own keyboard with the keys that press it.

The 6085s, the 8010 and the ViewBoards share GVWin's layout:

| Key | Is | Key | Is |
|---|---|---|---|
| F1 | CENTER | Up | OPEN |
| F2 | BOLD | Down | UNDO |
| F3 | ITALIC | Left | EXPAND |
| F4 | CASE (8010: DEFAULTS) | Right | NEXT |
| F5 | STRIKEOUT (8010: SUBSCRIPT) | Page Up | COPY |
| F6 | UNDERLINE | Page Down | MOVE |
| F7 | SUPER/SUB (8010: SUPERSCRIPT) | Home | SAME |
| F8 | LARGER/SMALLER | End | FIND |
| F9 | MARGINS | Insert | AGAIN |
| F10 | FONT | Delete | DELETE |
| F11 | KEYBOARD | Esc | STOP |
| F12 | PROPS | Scroll Lock | HELP (not on the 6085) |

On the 6085s and the 8010, Ctrl is PROPS, which Lisp takes for its CTRL. Left
Alt is META on the 6085s and KEYBOARD on the 8010, where Lisp's META is OPEN.
On the Alto, the Dolphin and the Dorado, F1 to F3 are the three blank keys, F4
is LF, F5 to F9 the keyset, F10 to F12 the ADL keyboard's FL3, FL4 and FR5, and
Pause the boot button.

While the mouse is captured, Cmd (the Windows key on a PC) gives the keys a
laptop lacks, on every machine:

| With Cmd | Is |
|---|---|
| 0 to 9, `.`, `=`, `-`, X, `/` | the keypad's 0 to 9, `.`, `+`, `-`, `*`, `/` |
| `,` | the keypad's Enter |
| A | Insert (AGAIN) |
| B | Pause (the Alto's boot button) |
| C | Num Lock (CLEAR) |
| H | Scroll Lock (HELP) |
| `` ` `` | the 8010's TAB key left of 1 |

On a MacBook, fn with the arrow keys gives Page Up, Page Down, Home and End, and
fn with delete gives Delete.

## What the emulator guards

- **One machine per disk.** A machine holds its disk and floppy images
  while it runs (a hidden `.NAME.lock` file beside each). A second machine,
  in the same window or another copy of Dunnock, is told the image is in
  use instead of writing over it.
- **Saving.** Disks, floppies and configurations are replaced in one step,
  so a full disk or a crash part-way leaves the old file whole. If a disk
  cannot be saved at a reset, a power-off or on quitting, the machine stays
  on and you are asked before the unsaved writes are thrown away.
- **Floppy formats.** IMD and raw PC images are written back in place. A
  DMK image, or a raw one reformatted into a layout raw cannot hold, is
  saved as `NAME.imd` (or `NAME-2.imd`, never over another file) and the
  machine's configuration follows it there.
- **New floppies.** New Disk makes a blank, unformatted disc of a size the
  machine's drive takes, as an IMD image. Format it from the guest, as with a
  real disc out of the box: ViewPoint's Floppy Drive icon > Props > Format,
  Services' Test > Floppy > Format Diskette, or INITIALIZE on an 860. New Disk
  never writes over a file, and in Settings the file is made by OK, not by
  Cancel. Without the window, `--new-floppy TYPE PATH` makes one
  (`--list-disk-types` names the types).
- **Pausing.** A paused machine's network connections and print jobs wait
  with it: the built-in servers and the printers keep the machine's time.
- **Printing.** A finished job opens the system print dialog (macOS,
  Windows) or is saved as a PDF on the Desktop (elsewhere, and for jobs
  still open when Dunnock quits).

## Environment variables

| Variable | Effect |
|---|---|
| `DUNNOCK_DATA_DIR` | the manager's data folder |
| `XDG_DESKTOP_DIR` | where print jobs are saved where there is no print dialog |

The many other `DUNNOCK_*`, `D0*` and `AL*` variables in the source are
developer tracing switches for bringing software up on a machine; they are
not a stable interface.
