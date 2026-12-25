# The Xerox 860

The 860 Information Processing System (1979) is a word processor: an Intel 8085, 128 KB of memory, two 8-inch
floppy drives, a page-sized screen, and a touch pad (the CAT) beside the keyboard.

No hardware manual and no boot ROM is known to survive. Everything here is read off the system software, by
disassembling it and by watching what it does with the machine in `src/machine/x860`. Addresses in brackets are where
revision 6.3 has the code that shows it.

Each statement is one of three kinds:

- **Seen**: the software depends on it, and works.
- **Reasoned**: fits what the software does, but another answer might too.
- **Unknown**: not found out.

## What runs

Seen, with the discs on bitsavers (`bits/Xerox/860`):

- System disc 6.3: date, options, word processing. Documents are created, typed, stored and opened again after a restart.
- INITIALIZE formats and checks single- and double-sided discs, without a flawed sector.
- Documents of 1983 open from the right drive (`DM435.IMD`).
- Documents print on the 860's own printer, one PDF for each document.
- The Ethernet disc of 1987 ("Ethernet Services 10.0") logs on to Drongo, lists and opens file drawers, stores and
  fetches documents, prints on Drongo's printer, and sends and reads mail. Drongo's Clock Offset and the date typed on
  the 860 have to agree. Not tried: making a folder.
- System disc 6.2 (`DM433.IMD`) starts. It was made for the partial-page screen (`[x860] page = partial`).
- The Ethernet master disc makes a system disc, on a disc that INITIALIZE made. The 6.0 and 6.3 word processing masters
  come as far as the same page.
- The diagnostics (`DM439.IMD`) call the boot ROM, so the machine stops and says so.

Not done: the communications board for telephone lines, and the rigid disk. There is no speaker to emulate: neither the
word processor nor the diagnostics drive one.

## Processor and memory

- 8085 at 3 MHz. Seen: 3000 counts of timer counter 0 are the software's millisecond.
- 128 KB in 1 KB pages. The map is at 30C0-30FF, one register for each page of the address space. It takes the
  complement of 80h plus the page and reads as what was meant. Seen.
- FFFF is not mapped. Seen.
- `OUT 2B` enters kernel mode: ROM at 0000-2FFF, system memory of its own at 3000-3FFF. `OUT 2C` leaves it. Seen.
- Restarts go to vectors in system memory: RST 5.5 at 3817, 6.5 at 381D, 7.5 at 3823, TRAP at 3826. The first three
  arrive with the flags pushed. RST 5.5 is the communications or Ethernet board's, and bit 5 of port 23 lets it in.
  Seen. Dunnock supplies the few ROM bytes that do this, and no more of the ROM.

| Interrupt | From |
|---|---|
| RST 7.5 | timer counter 0, each millisecond |
| RST 6.5 | the keyboard |
| INTR, 8259A at 80-81, CALL FE00 + 8 × line | 0 and 1: the first and the second DMA chip done, 2: timer counter 2, 3: the CAT, 4: vertical retrace, 5: floppy, 6: printer, 7: debugger |

DMA is two 8237As at B0-BF and A0-AF, and their addresses go through the map. Channel 0 of the first is the floppy,
channel 1 the display. On the second, channel 0 receives from the Ethernet, 1 sends to it, and 3 is the printer.

Port 24 resets the keyboard (bit 0) and the printer (bit 2). Reasoned.

## Diagnostic panel

Under the cover of the on/off switch the controller has two buttons, four lights and four hexadecimal figures (Operator
Manual, Book One, 1-29). Button 1 is RESTART and button 2 runs the diagnostics. Dunnock shows the figures as the
machine's MP code, and `--print-mp` logs them.

The software sets them through the boot ROM: `CALL 0084` shows HL. The diagnostics pass 9999 [their sector 7,5], which is
what the manual says a passed test shows. Seen: system disc 6.3 without its cylinders from 8 on shows E300 there, and
without those from 14 on, when it has its page up, it says LOAD ERROR - E300 on the screen instead. Unknown: which port the ROM writes, and what drives the lights. No code
was found on the discs that writes the figures itself.

| Code | Meaning | From |
|---|---|---|
| 0000 | the machine's own test has passed | Reference Manual, 4-5 |
| 9999 | the diagnostics have passed; any other number is a fault | Reference Manual, 4-5 |
| E1xx | some of the information on the disc is not understood | Reference Manual, 2-10 |
| E2xx, E8xx, E9xx | possible hardware fault | same, 2-10 and 2-11 |
| E3xx | nothing on the disc can be read | same, 2-10 |
| E4xx | the information was not stored properly on the disc | same |
| E5xx | not a system disc; E599 is also a disc put in wrongly | same, 2-10 and 5-9 |
| E6xx | not a diagnostic disc | same, 2-11 |
| E7xx | a problem with the disc | same |
| E0xx | the system software stopped; not in the manual | read in the code [AC5F, 67B0] |
| EA00 | the software found no working memory behind its bank window as it started; not in the manual | read in the code [6218] |

In place of the ROM, Dunnock shows 0000 on the XEROX page and leaves it there when the software starts. A disc that is no
system disc gives E599, and a damaged one E100. Reasoned: the software itself writes E100, E200 and E300 with zeros,
and what the ROM puts in the last two figures is not known.

## Identity

Port 31 reads as a byte that is the machine's own. A system disc holds the serial number and that byte (in two
characters, for example `2?` for 2F) and works on no other machine: "INCORRECT SYSTEM DISC". Dunnock takes the byte
from the system disc it starts, or, when that has none, from the disc in the right drive. Master discs have none.

A master disc changes only a blank disc or a system disc of the machine it runs on. Seen: with the byte of the right
disc, "INCORRECT SYSTEM DISC" becomes the page DISC CREATION AND MODIFICATION.

## Discs

- Cylinder 0: 26 sectors of 128 bytes with labels in EBCDIC. Cylinders 1-76: 8 sectors of 512 bytes. Single density.
- A sector starts with 8 bytes: type, previous cylinder and sector, next cylinder and sector, 28 (program) or 80
  (document), flags (bit 0 ends a segment), FF.
- The label HDR1 (cylinder 0, sector 8) says in columns 86 to 90 where the program chain starts: two digits of cylinder,
  one of side, two of sector. A label without them means cylinder 1, sector 4. In a link, bit 7 of the sector is the
  second side.
- The sectors of that chain end in a CRC-CCITT (from FFFF) over their first 510 bytes. Overlays have none.
- The chain holds load records: `09` address, `03` count and bytes, `06` value and count, `07` value and long count,
  `08` entry point, `10` end. A count of 0 is 256.

The controller is at 60-6E, and `src/machine/x860/floppy.rs` lists its ports. All seen, except: which bit of the
status (6E) means what, the reads and writes through port 64, and all timing, which is reasoned from an ordinary
8-inch drive.

## Display

70 rows of 102 characters (25 on the partial-page display), from 16 KB of memory of the controller's own that DMA fills. Rows are 208 bytes and linked:

| Byte | |
|---|---|
| 0 | 08, or 88 for a row twice as tall: the command line, and the line being typed with ZOOM |
| 1, 2 | address of the next row, high byte first |
| 3, 4, and so on | attribute and character for each column |

Attributes: 01 blink, 08 reverse, 10 underline, 06 the rest of the page is empty. Seen on the page.

Port 5E bit 0 is set on the partial-page display. There a copy takes its address with the command that starts it: 52 the
high byte, latch 58 the low. Seen, with 6.2.

Reasoned: retrace at 70 Hz. The software waits for a retrace before each display command, so this sets how fast text
appears.

### The characters

The character ROM is missing. The shapes were measured in the pictures of a running 860 at the DigiBarn museum
(<https://www.digibarn.com/collections/systems/xerox860/index.html>):

- Frames of the video's five close-ups were laid over one another, and a page of the same text was fitted to each through
  a model of the camera. A cell is 18 lines (the software moves its cursor by 18 for a row; seen) of 10 dots (the best of
  9, 10 and 11; reasoned). Uprights are two dots wide, bars one line high.
- Each character is the shape that leaves the least difference, among the public domain "misc-fixed" one with its uprights
  widened and variants of it.
- As a check, the Activity Page was put through a model of the still photo's camera (position, curve of the tube, blur,
  light, colour) fitted on half of the character cells, and compared pixel by pixel on the other half. The correlation of
  the text with the photo is 0.89, and 0.84 with plain misc-fixed. Taking each letter and digit of the photo for the
  character that fits it best names 749 of 981 rightly, against 549. Before the photo was used for any shape it was 0.88
  and 694; it then settled about fifteen that the video left open.

| Characters | |
|---|---|
| Letters and digits except those below, `" # ' , - / :`, the rule and the bar | measured |
| `( ) F J K x z` | measured, but seen once or twice |
| `Q Z j q`, `! $ % & * + . ; < = > ? @ [ ]` and the rest, the screen symbols (Reference Manual, 2-33) | drawn to match |

Doubtful: 0 and O came out the same. S and 8, M and N, and the corners of 2 and 3 are close calls. A code that has not
been seen shows as a grey block.

## Printer

A daisy-wheel printer on a serial line of its own: an 8274 at CC and CD, clocked by an 8254 at C4-C7, 4800 baud, 8 bits
and odd parity. `OUT 37` lets a transfer of commands go. Each is three bytes: a command and a number, low byte first.

| Command | |
|---|---|
| 01 | tell the status: 80 ready, 40 and 20 faults |
| 06 | restore: carriage home, which starts a sheet |
| 08 | strike the character at a position of the wheel, bit 15 lifts the ribbon |
| 10 | carriage, in 1/120 inch, bit 15 to the left |
| 20 | paper, in 1/48 inch, bit 15 back |
| 40 | echo the last byte |
| 80 | self test, C0 passed |
| 00, 02 | unknown |

Seen, but the meaning of the fault bits and of 06 as a new sheet is reasoned. The wheel's order is the word processor's
table for the standard wheel.

## Ethernet

The board is at 40-4F, and `src/machine/x860/ethernet.rs` lists its ports. All seen. The software starts the transmitter
before it sets up the DMA channel, sends the preamble itself, and expects the CRC behind what it receives.

There was another board for telephone lines at the same place, which takes messages at 40-43 instead. The 850/860 gateway
of the network services needs it. Its software came on the Communications Master Disc, and neither that disc nor the
board's own program is known to survive.

## Keyboard and CAT

- `IN D0` is a key's code, with bit 7 set when the key comes up. The codes are the 8010's. The software's table is at
  FD00. MARK, PARA, LINE, WORD, SCROLL and UND were placed partly by elimination.
- `IN E0` is the CAT: two signed 4-bit steps, right in the low half and down in the high one. The software moves the
  cursor by the square of a step, and ignores steps that come while it is still moving it. Reasoned: a report every
  90 ms, which loses nothing.

## Working on it

`dunnock --type 860 --headless --fast --fast-disks --floppy DISC --type-text ...` runs a script, and `dumpmem PATH`
writes the main memory, the display's memory and the screen's text. The discs are Xerox's: never add one to the
repository. The tests make their own (`src/machine/x860/tests.rs`).

If the boot ROM or a hardware manual turns up, check first: the ROM's own loader, port 6E's bits, the display commands
03, 2B and 5B at port 54, and the characters. A sharp close-up of a real screen would settle the characters as well.
