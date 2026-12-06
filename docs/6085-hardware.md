# Xerox 6085 PCS ("Daybreak") hardware notes for emulation

Compiled from the bitsavers `pdf/xerox/6085/`, `globalView/` and `viewpoint/` trees (see
[sources.md](sources.md)). Every fact carries a tag:

* **[S]** stated in a document (citation given),
* **[O]** observed in the eight real 93C46 EEPROM images shipped in `6085/firmware/6085_IOP_Firmware.zip`,
* **[I]** inferred by me (reasoning given), treat as a hypothesis.

Citation shorthand (all paths under `https://www.mirrorservice.org/sites/www.bitsavers.org/pdf/xerox/`):

| Short | Document | Path |
|---|---|---|
| **IOP-TR** | Dove IOP Board Technical Reference Manual v1.2, Jul 1987 | `6085/dove/Dove_IOP_Board_Technical_Reference_V1.2_Jul87/IOP_Ref*.pdf` |
| **IOP-TR85** | Dove IOP Technical Reference (preliminary), Feb 1985 | `6085/dove/Dove_IOP_Technical_Ref_Feb85.pdf` |
| **DBK-TR** | Daybreak Technical Reference Manual v1.0, Dec 1986 | `6085/daybreak/Daybreak_Technical_Reference_Manual_Dec86/TechRef_*.pdf` |
| **DIAG-HB** | Xerox 6085 PCS Diagnostics Handbook 700P02610, Mar 1990 | `6085/service/700P02610_6085_PCS_Diagnostics_Handbook_Mar90.pdf` |
| **SVC** | Xerox 6085 PCS Service Manual 700P05710, Oct 1988 | `6085/service/700P05710_6085_PCS_Service_Manual_Oct88.pdf` |
| **PSM/PSS** | 6085 PCS Product Support Manual / Supplement, Oct 1985 | `6085/service/6085_PCS_Product_Support_{Manual,Supplement}_Oct85.pdf` |
| **BOOTDIAG** | Dove Boot Diagnostics User's Manual v1.8, Feb 1986 | `6085/dove/Dove_Boot_Diag_Feb86.pdf` |
| **DIAGPLAN** | DOVE Program Diagnostic Strategy v5.0, Sep 1984 | `6085/dove/Dove_Diag_Plan_Sep84.pdf` |
| **SYSREQ** | Dove System Requirements Specification, Oct 1984 | `6085/dove/Dove_System_Requirements_Oct84.pdf` |
| **RD-REV** | Dove IOP Review: Rigid Disk Subsystem, 14 Jun 1984 | `6085/dove/Dove_IOP_Rigid_Disk_Jun84.pdf` |
| **FLYER** | The Xerox 6085 Professional Computer System (flyer) Apr 1985 | `6085/Xerox_6085_Flyer_Apr85.pdf` |
| **EEPROM-DUMPS** | 6085 IOP firmware archive (8 EEPROM images) | `6085/firmware/6085_IOP_Firmware.zip` |

Page numbers are the printed page labels (e.g. "IOP-TR 2-14") not PDF page indices.

---

## 1. Family and naming

* "Dove" is the common I/O architecture. **Daisy** (Xerox 8012-class, SDD design reviews) and **Daybreak**
  (the 6085) share one IOP board; they differ in the Mesa processor / display / memory boards
  (IOP-TR 1-1; `daisy/Daisy_Daybreak_Slots_May84.pdf`). IOP input-port bit 6 reads "DBrk/Daisy" so the IOP ROM can tell them apart
  (IOP-TR 2-15, Table 2.4) [S]. The polarity is not stated.
* Daybreak card cage, left to right (Slots sheet `BP02`, May 1984) [S]: MEB (slot C2), DCM, MPB (C3), IOP (C4), option slot (C5: PCO/PCX, LPO, SPO).
  SVC 6-49 / DIAG-HB glossary give: **MEB = C2, MPB = C3, IOP = C4, PCO/LPO/SPO/PCX = C5**; DCM is the remaining slot (C1) [I].
  Daybreak supports only **one** general option board (IOP-TR 1-3); Daisy supports three.
* **6085 PCS** (ViewPoint 1.x/2.x), **6085-2 PCS** (a.k.a. "6085-II"; the word "Duke" does not appear in any document I read)
  uses **IOP-2, DCM-2, MPB-2**, 4.0 MB RAM on the DCM-2 (no MEB), **16K control store**, Pilot "150" (labelless disk), Off-Line
  Diagnostics **v3.0**, optional **PCX** option (PC eXtension, connects a "Companion 386" console) in slot C5 and the 100 MB / 190 MB
  drives. (DIAG-HB 3-1, 4-15, 4-60, 4-71, 5-56, Glossary) [S]. The 6085-2 boot-diagnostic runtime is ~2.5x longer than the 6085 (DIAG-HB Table 3-1A).
  No schematic/technical reference for IOP-2/DCM-2/MPB-2 is on bitsavers; their register-level differences are **unknown**.
* **6085 Commercial Widebody / "Tempest"**: same processor with a **Removable Rigid Drive (RRD)**; cartridge-tape drive variant (SVC p. 1, 4-14, 6-34..).
* **1186 AIS**: Xerox Interlisp-D workstation "based on the 6085 PCS". Diagnostics are identical except: 3-button "AI mouse",
  the Online Diagnostics are entered from the Lisp "bouncing square" screen (right mouse button or Space) instead of the ViewPoint
  "bouncing keyboard" (DIAG-HB Appendix B, p. B-1..B-9) [S]. Keyboard photos `6085/photos/1186_Keyboard_110K00890/` and `6086_KB_8048.BIN` (1 KB 8048 keyboard MCU image) exist; no 1186 hardware manual is present.
* **Daylily** (`daylily/Daylily_Design_Review_Feb86.pdf`): an IBM-AT-bus board that runs Mesa software *and* emulates an EGA
  (the "ViewBoard" of GlobalView-for-PC; `globalView_PC/Viewboard*.jpg`). It is not a 6085 variant; memory/IO maps of an AT + "A chips".
* **GlobalView on 6085**: "VP 3.x" (GlobalView) installs on a **6085 or 6085-2 already running 2.0 software**, needs **>= 40 MB** rigid
  disk and ~8000 free disk pages for the upgrade; "6500 series" in those manuals is a different (Sun-based) workstation
  (`globalView/610E22380_*6085_Series*`, intro p. ix; `610E22350_*`) [S]. VP 1.1 needs >= 1.1 MB for network install (`viewpoint/VP_1.x/610E01482_*`, p. 6) [S].

## 2. Block diagram

```
 80186 bus ("A" bus, 16-bit data, 24-bit mapped address)         Mesa bus ("B" bus)
 ┌────── IOP board (slot C4) ────────────────────────┐   ┌─ MPB (C3): 4×AM2901 CPU + control store ─┐
 │ 80186 @ 8 MHz, 16K SRAM, 16K EPROM, EEPROM(93C46) │   │  writable CS 4K/8K×48, MDC, MBC, timers  │
 │ 3×8259A, 8254, 8251A(kbd/mouse/MP), 8274(RS232×2) │   └───────────────────────────────────────────┘
 │ 8272A+SMC9229 FDC, 82586+SEEQ8002 Ethernet,       │
 │ 8×305 RDC + AM2942 DMA + 512-word FIFO,           │   DCM (display + system memory): display ctlr gate arrays
 │ 8255 debugger port, arbiter, host-ID PROM         │   (Display Data/Cursor/Memory chips) + MCC memory ctlr
 └───────────────────────────────────────────────────┘   MEB (C2): 5 banks × 512 KB expansion memory
 Option slot C5: PCO (2nd 80186), PCX, LPO, SPO          Keyboard/mouse/display/floppy/rigid drive via cables
```
(IOP-TR 1-2; DBK-TR 1-1; SVC 6-50 fig 41.)

Clocks [S]: IOP 80186 CLK = 8 MHz system clock on backplane ("8MHzCLK" J?-029; DBK-TR 3 Table 3.1); 8254 CLK 4 MHz; 8251A CLK 2 MHz
(IOP-TR 8-?, 9 Table 9.1); Mesa microcycle = 125 ns, "click" = 3 cycles = 375 ns (SVC 6-52); memory controller refresh counts down a 16 MHz raw clock (DBK-TR 4-10).

## 3. IOP (Intel 80186) memory map

* 80186 reset vector FFFF0h; chip selects as below (IOP-TR 2-12). **IOP local memory**: 16 KB SRAM at 00000-03FFFh (0 wait states), 16 KB EPROM at FC000-FFFFFh;
  low 1 KB of SRAM holds the interrupt vector table (IOP-TR 3-1, 3-6) [S].
* The IOP address bus is 24 bits (A.23-A.00) but the 80186 only drives 20; A.23-A.20 are forced high before mapping (IOP-TR 3-1) [S].
* **IOP-side map registers**: eight map registers at **I/O E018h-E01Fh**. Window n (n=0..7) is 128 KB at `n*20000h`;
  map reg 8+n (E018+n) holds the **7-bit value that replaces A.23-A.17** (IOP-TR Fig 3.1/3.2) [S]. Window 0 (E018h) is 112 KB because SRAM occupies
  its low 16 KB; window 7 (E01Fh) is 112 KB because EPROM occupies its top 16 KB. All 80186 addresses except SRAM/EPROM are mapped.
  The I/O space E018h is on the *Mesa-processor/memory* part of the I/O map (see 5.1 below) rather than in the PCS decode.
* Real (system) memory addressing (DBK-TR 4-4 table; DBK-TR 3-3): real memory is 22 bits of word address on the Mesa side; in 80186 byte
  terms: **0-512 KB = display RAM block (DCM bank 0; only the first 128 KB is used by the display, "64 KW" = 128 KB; 256 KW = 512 KB with 256 K DRAMs)**, **512 KB - 1536 KB = DCM system RAM (two 512 KB banks, "Bank 1/2")**, **1536 KB - 4096 KB = MEB banks 1..5 (5 × 512 KB)** [S].
  I.e. base 6085 = **1152 KB** (128 KB display + 1024 KB system) = "1.1 MB"; each MEB row of ICs adds 512 KB => 1664/2176/2688/3200/3712 KB = 1.6/2.1/2.6/3.2/3.7 MB
  (SVC 6-31; PSM table 6-3 "1152 KB Memory"; FLYER "expand to 3,712 Kb in 512 Kb increments") [S].
  The FLYER's "640 Kb" is the user-visible figure of the base machine [S].
* **6085-2**: DCM-2 carries 4.0 MB (DIAG-HB 4-65) [S]; layout unknown.
* Parity: byte parity generated/checked by the MCC memory controller; IOP access -> parity error interrupt to IOP (master IR0), Mesa access -> Mesa trap (DBK-TR 4-10) [S].
  Memory status registers (read) / parity-mode (write) at I/O **ED20h** (MCC#1, DCM), **ED22h** (MCC#2, DCM), **ED24h** (MCC#3, MEB); ED26 reserved for MCC#4. The even address's read is the high byte (b7 PEINT', b6-4 port A/B/C enable', b3-0 fault address A21-A18), the odd address's the low byte (A17-A10); a write to the even address sets the parity mode (b0: 0 odd = normal, 1 even = special, writes bad parity), a write to the odd address clears PEINT'. The register freezes on an error until read; parity is odd after reset
  (DBK-TR 4.3, Fig 4.5/4.6, Table 4.3; the DCM decode table, DBK-TR DCM p. 2440 of the text, confirms ED00-ED1F CURS' and ED20-ED2F MEMS', and Pilot writes the cursor at ED00-ED1F, so the address is ED20, not E020).

## 4. IOP I/O space (80186 PCS decode)

IOP-TR 2-14 Table 2.3 (page image verified) [S]. `PCS0`=I/O 00-7Fh (1 wait state), `PCS1`=80-FFh, `PCS2/3`=100-1FFh (PCE), `PCS4`=200-27Fh (rigid disk/DMA, 0 w.s.), `PCS5/6` unused. F8-FFh reserved by Intel.

| I/O addr | Read | Write |
|---|---|---|
| 00 / 02 | master 8259A IRR,ISR / IMR | ICW1,OCW2,OCW3 / ICW2-4,OCW1 |
| 10 / 12 | slave 8259A (same) | same |
| 20,22,24,26 | 8254 counters 0,1,2 / - | counters 0,1,2 / mode |
| 30 / 32 | 8251A rx data / status | tx data / command (kbd+mouse UART) |
| 40,42,44,46 | 8274 ChA rx, ChB rx, ChA status, ChB status | ChA tx, ChB tx, ChA cmd/param, ChB cmd/param |
| 50 / 52 / 54 | 8272A main status / data stack / DMA read from FDC | - / data stack / DMA write to FDC |
| 60 / 62 | expansion 8259A IRR,ISR / IMR | ICW / OCW |
| 70,72,74,76 | 8255A debugger port A,B,C / (illegal) | port A,B,C / control word |
| 80 | **Input port** | **Control register** |
| 90 | **Host-address PROM** (90,92,...,9E; bits 7-0 only) | **Hex LED display** |
| A0 | clear ring-indicator latch | ENet "Attn" (82586 channel attention) |
| B0 | clear Mesa interrupt latch | **Mesa processor / control-store register** |
| C0 | clear ENet interrupt latch | **Reset-control register** |
| D0 | clear vertical-retrace interrupt latch | **EEPROM-config + diag-LED register** |
| E0 | reserved | unused |
| F0 | arbiter commands | F2 = HoldIOPCmd, F4 = AllowRDCmd, F8 = AllowPCCmd (written, data ignored) |
| 200-216 | rigid-disk DMA/RDC (see [6085-rigid-disks.md](6085-rigid-disks.md) section 7) | |

Register bit maps (IOP-TR 2-15, Table 2.4, page image verified) [S]:

**Input port (read 80h)**: b13 data from control store (1 bit, shifted); b11 data from config EEPROM (DO pin); b10 RS232 ChA DSR' (low active); b9 RS232 ChA ring indicator (low active, cleared by IN A0h);
b8 RS232 ChB DTR' (low active); b6 DBrk/Daisy; b5 SpareID'.

**Control register (write 80h)**: b15 BlockSysMem' (memory lock); b14 EnSpkr; b13 FD motor on; b12 FD in-use; b11 AllowTmrTC (timer1 output -> FDC TC);
b10 FD speed (**1 = low speed 300 rpm, 0 = high speed 360 rpm**, SA475 only); b9 select RS232 DTE internal clock (8254 timer0); b8 enable RS232 ChB (DCE) to drive clocks;
b7-4 FD drive select 3..0 (one-hot); b3 FD data rate (**1 = 250 kb/s ("5H/8L"), 0 = 500 kb/s**); b2-0 FD write-precomp (250 ns = 010 for SA455/465 and SA475@low speed; 125 ns for SA475@high speed; step 125 ns low speed, 62.5 ns high speed)
(IOP-TR 7-14..7-15) [S].

**LED register (write 90h)**: 4 hex digits, 4 bits each (digit 3 = b15-12 ... digit 0 = b3-0) [S].

**Mesa-processor/control-store register (write B0h)**: b15 control-store write enable; b14 CS load/shift' ; b13 control-store buffer enable; b12 data-to-control-store (1 bit);
b11 control-store shift clock; b10 IOPRdNIA; b9 halt Mesa processor (L-active); b8 interrupt Mesa processor.

**Reset-control register (write C0h; 0 = reset asserted for the controller bits)**: b15 enable Ethernet loopback; b14 enable keyboard loopback; b10 reset Expansion channel'; b9 reset DMA-FIFO';
b8 reset RDC'; b7 reset PCE-80186'; b6 reset Mesa proc'; b5 reset keyboard'; b4 reset 8255 debugger ctlr; b3 reset 8251A keyboard UART; b2 reset FDC 8272A (hold >= 4 us);
b1 reset 8274; b0 reset 82586 (IOP-TR 7-16, 9-5, Table 2.4). Polarity: text for b3 and b2 says "driving to 0 resets" [S].

**EEPROM/diag-LED register (write D0h)**: b15 EEPROM DI; b13 EEPROM CLK; b12 EEPROM enable (CS); b10..b8 diag LED 3..1 (the three red pre-boot lamps) (Table 2.4) [S]; data back via input-port b11.
(IOP-TR85's preliminary table also lists a "Serial EEPromRdy" bit 6 that was dropped in v1.2.)

**Ethernet host address**: 8 reads at 90h,92h,...,9Eh each returning one byte in bits 7-0 from an 82S123 32-byte PROM (IOP-TR 2-15; firmware zip `Ethernet_ID_82S123/*.bin`, 32 bytes) [S/I].

## 5. IOP interrupts

* 80186 INT0 <- master 8259A (non-buffered, cascade, special-fully-nested, edge-triggered inputs); the 80186's own timer/DMA interrupt controller runs in iRMX mode as a slave of the master (via **IR6**) (IOP-TR 3-3, 3-4; IOP-TR85 2.1.3) [S].
* **Master 8259A** (I/O 00/02) inputs [S, IOP-TR 3-3]: IR0 memory parity error; IR1 debugger-in (DebugInIntr); IR2 debugger-out (DebugOutIntr); IR3 keyboard UART rx (KbrdInputReq);
  IR4 8274 RS232 (slave device, RS232CIntReq); IR5 from the slave 8259A (inferred from the Feb85 figure); IR6 80186 internal sources; IR7 unlisted.
* **Slave 8259A** (I/O 10/12) [I]: Table 3.2 lists, in order after the master sources: VertRetrIntr, ENetIntrReq, RDiskDmaIntr', RDiskCtlrIntr, FDCIntrReq, MesaIntrReq, ExpIntrReq, A/MEBIntr'.
  The Feb85 figure (OCR) numbers the slave inputs 0..7 as: 0 display vertical retrace, 1 Ethernet, 2 RDC DMA, 3 RDC controller, 4 FDC, 5 Mesa processor, 6 expansion (cascade from the expansion PIC), 7 (Daybreak MEB). This matches the table order, so I treat slave IR0..7 = that order **[I]**.
* **Expansion 8259A** (I/O 60/62): XIntrReq0..XIntrReq7 from option boards via the IOP expansion channel (IOP-TR 1-7, J13 pins). The configuration option "Override Expansion Interrupt Allocations" lets the EEPROM assign them (see configuration doc).
* Interrupt vector table = 4-byte (IP:CS) entries in the low 1 KB of SRAM; IOP interrupt types start at vector 32 (IOP-TR85 2.1.3.1) [S].
* Floppy rule: the FDC interrupt must be drained with Sense-Interrupt until ST0 = 80h (IOP-TR 7-16) [S].

## 6. Rigid disk / floppy / Ethernet / serial / keyboard

* **Rigid disk**: SX305-based RDC + AM2942 DMA + 512x17-bit FIFO, ST-506 5 Mb/s (200 ns/bit) MFM; full detail in [6085-rigid-disks.md](6085-rigid-disks.md).
* **Floppy** (IOP-TR ch. 7; SYSREQ 6.3.1.6) [S]: Intel 8272A + SMC FDC9229 data separator, DMA via 80186 DMA channel 0 (regs FFC0..FFCA; source ptr FFC0/FFC2, dest ptr FFC4/FFC6, count FFC8, control FFCA); **80186 timer 1 counts DMA cycles and generates TC** (timer regs FF58 count, FF5A max-count A, FF5C max-count B, FF5E control; enable by control-register b11). Supports up to 4 drives; only one fits. Diskette types:

| Type | tracks/side | sectors/trk | bytes/sec | rpm | rate | capacity | EEPROM nibble |
|---|---|---|---|---|---|---|---|
| SA455 48 tpi (IBM PC format) | 40 | 9 | 512 | 300 | 250 kb/s | 368.64 KB ("360 KB") | 4 |
| SA465 96 tpi | 80 | 9 | 512 | 300 | 250 kb/s | 737.28 KB (720 KB) | - (not in menu) |
| SA475 96 tpi | 80 | 15 | 512 | 360 | 500 kb/s | 1.2288 MB ("1.2 MB") | 6 |

  MFM; format: index gap 80x4Eh, 12x00, 3xC2+FC, gap 50x4Eh, then per sector ID field (12x00, 3xA1+FE, C/H/R/N, CRC), gap2 22x4E, data field (12x00, 3xA1+FB, 512, CRC), gap3 (54 bytes suggested 48tpi/ 452 for the other, Fig 7.9 footnotes) (IOP-TR 7-17). Cartridge tape = "floppy drive 1" on the same FDC cable (daisy-chained to the floppy; needs VP 2.0 and "B2" hardware) (SVC note 4 p. 5-?, REP 4.11.1; DIAG-HB 4-69) [S/I]. Tape has 12 serpentine streams (DIAG-HB 10-3).
* **Ethernet** (IOP-TR ch. 6; SYSREQ 6.3.1.5) [S]: Intel 82586 data-link controller + SEEQ 8002/MCC 8023A serial interface, IEEE 802.3, bus master. The 82586 fetches its SCP from the fixed address **FFFFF6h-FFFFFFh** on its 24-bit bus; during boot the SCP actually comes from local EPROM at 0FFFF6h-0FFFFFh (extra decode on the six high address bits + ENetHoldAck) and the ISCP/SCB live in local SRAM with main memory inhibited (control-register 'BlockSysMem' b15 / IOPUCS'). After boot the IOP re-resets the 82586 (reset-control b0 = 0) and the SCB moves to shared main memory (IOP-TR 6-14, 6-15). Channel attention = write to I/O A0h; interrupt latch clear = read C0h; host address in PROM (see 4).
* **RS232C** (IOP-TR ch. 8) [S]: Intel 8274 two-channel async/BISYNC/SDLC controller. Channel A = **DTE port** (modem), Channel B = **DCE port** (local printer). 8254 provides baud clocks (x16): counter0 -> DTE, counter1 -> DCE, counter2 -> keyboard UART. Time constants for the 4 MHz input: 9600=26, 4800=52, 2400=104, 1200=208, 600=417, 300=833, 150=1667, 110=2272, 75=3333, 50=5000. Control bit 9 selects internal vs external DTE clocks; bit 8 enables DCE clock drivers.
* **Keyboard/mouse** (IOP-TR ch. 9; SVC 6-54) [S]: Intel 8251A at I/O 30h (data) / 32h (status/command), **9600 baud, 8 bits, 1 stop, no parity**, rx only (differential 75176 receiver); IRQ = master IR3. Keyboard sends 1-byte key codes, or a 3-byte code when mouse data are present;
  when idle it re-sends mouse coordinates every 400-500 ms; if the IOP sees no byte for 1 s it sends a reset command. +5 V for keyboard and mouse is supplied through the cable. Keyboard reset line = reset-control b5; the UART reset = b3; loopback = b14. The keyboard MCU image is `6086_KB_8048.BIN` (Intel 8048, 1 KB).
* **Keyboard station codes** [O]: the keyboard's 8048 (`6086_KB_8048.BIN`) has no translation table: it sends the key's station code on make and code|80h on break, and the IOP passes the codes to Pilot unchanged; Pilot's key bitmap (DRAM F2872h, active low, MSB-first words, LevelIV order with Five = bit 16) gives each code its key. Read off the machine by holding each code and diffing the bitmap: 1-3 mouse Point/Adjust/Menu; 4 ESC; 5-14 `1`..`0`; 15 `-`; 16 `=`; **17 BS (← Back Space)**; 18 PARATAB (→ tab key); 19-28 Q..P; 29 `[`; 30 `]`; 31 NewPara (Return); 33-41 A..L; 42 `;`; 43 `'`; 44 `` ` `` (DoubleQuote position); 45 LeftShift; 46 LeftShiftAlt (META/ALT); 47-53 Z..M; 54 `,`; 55 `.`; 56 `/`; 57 RightShift; 58 Special; 59 Katakana; 60 Hiragana; 61 Space; 62 English; 63 EXPAND; 69-71 keypad 7-9; 72 NEXT; 73-75 keypad 4-6; 77 keypad 1; 80 keypad 0; 81 RightShiftAlt; 82 keypad `.`; 83 keypad `,`; **84 STOP; 85 DELETE**; 86 UNDO; 87 AGAIN; 88 FIND; 89 COPY; 91 SAME; 92 MOVE; 93 OPEN; 94 PROPS; 99 CENTER (F1); 100 BOLD (F2); 101 ITALICS (F3); 102 CASE (F4); 103 STRIKEOUT (F5); 104 UNDERLINE (F6); 105 SUPER/SUB (F7); 106 LARGER/SMALLER (F8); 107 MARGINS (F9); 108 FONT/LOCKS (F10); 109, 110 LOCK. Codes 32, 64-68, 76, 78-79, 90, 95-98, 111-127 set no LevelIV key on this layout (HELP, EDIT and some keypad keys are among them or report outside the named range). In the installer's TTY, BS deletes one character and DELETE clears the field.
* **Maintenance Panel (MP)**: 16-character LCD on the same UART's **TxD** line (8251A transmit), also 9600 8N1, reset by the keyboard-reset line; 80-char buffer, 16 visible. Protocol (IOP-TR 9-6..9-8) [S]: bytes `<code> <args...> 1Bh`; message codes 00 "Ex Status XXXX", 01 "Ob Status XXXX", 02 "Ex Data", 03 "Ob Data", 04 "To XXXXXX", 05 "From XXXXXX", 06 "Test Number XXXX", 07 "Fault Code XXXX", 08 "Loc XXXXXX", 09 "IO Command XXXX", 0A "Data XXXX", 0B "Status XXXX", 0C "Parity Err XXXX"; bit 7 of the code = append instead of clear; FB define char (ID 00-03 + 11 bytes), FC clear, FD rotate, FE raw LCD command, FF literal ASCII text. No TxEmpty interrupt, so software polls TxE (status bit 2).
  On a 6085 PCS the "MP code" is shown as the **cursor code** (4 hex digits in a box at top centre of the display) rather than on a physical LCD (DIAG-HB 3-2).
* **Debugger port**: 8255A-5 at I/O 70h-76h, with debugger reset/NMI outputs (IOP-TR ch. 10).
* **Speaker**: 3-inch speaker in the display pedestal; driven by 80186 Timer 0 (internal 2 MHz clock; dual-max-count mode with ALT bit high: timer output high while using max-count A, low while using max-count B), gated by control-register (80h) bit 14 EnSpkr; the PCE uses 8254-style timer 2 instead (IOP-TR Addendum, Ad-1) [S].

## 7. Display (DCM, Daybreak)

* Two B&W CRTs: **15 in** (display area 11.0 x 8.7 in) and **19 in** (15.2 x 11.6 in), "80 pixels/inch" (FLYER). The 6085 identifies which is connected by a grounded pin in the display cable connector (19" grounds it) (SVC 6-54; PSS 6-?) [S]. Colour on Daybreak is mentioned only as the unused F000-F7FF colour-display I/O page and the "Small screen (B&W = 15 inch, Color = 13 inch)" configuration text (DIAG-HB 5-51) - **no colour hardware documented**.
* Geometry [S, DBK-TR 3-2; SVC 6-51/6-52]:

| | 15" | 19" |
|---|---|---|
| Active bitmap | 13 quadwords x 633 lines = **832 x 633** | 17 quadwords x 861 lines = **1088 x 861** |
| Visible incl. border | 896 x 697 (32 lines top/bottom, 32 bits each side) | (same 32/32 border rule [I] -> 1152 x 925) |
| Total frame | 737 lines x 1120 bits (SVC says 736) | 981 lines x **1520** bits (DBK-TR) - SVC prints 1120 which cannot hold 1152 visible pixels, treat as a typo [I] |
| Refresh | nominally 38 frames/s interlaced; the vertical event interrupt comes once per field. Boot diagnostics test A400 counts 143-144 interrupts over a 1000 x 1000 `LOOP` delay (2.004 s), i.e. 13.99 ms per field = 737 x 1120 bits at **29.4912 MHz** [I] | A400 expects 145-146, i.e. 13.81 ms per field = 981 x 1520 bits at **54 MHz** [I] |
| Pixel clock | 29.4912 MHz [I] | 54 MHz [I] (the DDC maximum is 56.66 MHz) |

  Display memory is the first 64 KW (128 KB) of RAM block 0 (the first 512 KB block; "uses only the first 128 KB" - SVC 6-52). Optional 256 KW with 256K DRAMs. Bitmap is 1 bpp; the display FIFO (64 x 16 words) converts Intel bit order to Mesa bit order (bit 0 = MSB) (DBK-TR 3-29).
* Display refresh fetches **quadwords** (4 x 16 bits) using DRAM nibble mode; priority: refresh > display > IOP > Mesa (DBK-TR 4-10).
* Registers (IOP I/O, Mono-display page E800-EFFF; DBK-TR Fig 2.9, 3.21-3.26) [S]: **EC80** DDC control (write) - b7-4 cursor/data mix function, b3 picture/border, b2 "half line / full line blank", b1 video enable, b0 interlace(0)/non-interlace(1) (as printed); EC80 read = DDC status; **EC81/EC82** border pattern 0/1; **EC83** cursor word number; **EC84** cursor bit offset (DCC; read = status); **EC85/EC86** cursor line number low/high; **EC88** horizontal active quadwords (low), **EC89/EC8A** bitmap start address (PMA 5-12 / 13-20); vertical/horizontal control-store PROMs are also I/O-mapped (RAM-like) and hold two parameter sets, selected by hardware signal XTALSELO' (1 => 15" set, 0 => 19" set). Cursor: 16x16 bit-aligned hardware cursor, 32x8 cursor RAM. The standard-cell **DDC** replaces the three gate arrays in later Daybreaks with these software differences (DBK-TR Appendix A, memo of 6-Dec-85): control-store PROM contents differ; control stores and cursor buffer become readable; border registers order swaps; cursor line number widths 6+4 bits -> 8+2 bits; cursor offset bit 7 = NCURSOR (0 = cursor enabled); on DDC video-disable does not stop vertical interrupts; **display size/controller-type status port at "ECCC" (as printed; probably ECC0?) bit 1: 1 = gate-array DCM, 0 = DDC**.
* Vertical-retrace interrupt -> slave IR0; cleared by IN D0h. The Dove safe-default scheme times retrace intervals to discover the display type (DIAGPLAN App A).

## 8. Mesa processor (MPB) interface

* 4 x AM2901C bit-slice (16 bit), 125 ns cycle, 3-cycle click; 160 TTL chips; control store **4K x 48** standard (24 x 4K x 4 RAM in two banks), **8K** with upgrade kit (needed for SPO and Versatec expert systems), **16K** on the 6085-2 (SVC 6-52, DIAG-HB 5-60).
* Control store is loaded by the IOP over the I/O bus: writable CS appears in I/O space at **8000-DFFFh in three 8 KB windows** (and the Mesa processor register page E000-E7FF); the 1-bit serial shift path via B0h bits (see 4) is the "boot mode" path (DBK-TR Fig 2.9, 2.8) [S].
* The IOP starts/halts the Mesa processor through B0h (halt b9, interrupt b8) and C0h b6 (reset); Mesa->IOP interrupt = slave IR5 (Table 3.2).
* IOP and Mesa share memory only through the MCC arbiters; the IOP sees real memory through the map registers (section 3).
* Boot microcode (initial microcode) is part of the boot PROMs/IOP EPROM and is loaded into the control store (SVC 6-52).

## 9. Boot sequence and boot keys (SVC 6-51; DIAG-HB 1-5..1-9) [S]

1. Power-on or **B RESET** button: IOP starts **Pre-Boot** (two PROMs on IOP; ~5 s). The three red LEDs (diag LED bits in D0h) count down: ■■■ (start, lamp test), then
   ■■□ IOP, ■□■ IOP, ■□□ keyboard/IOP, □■■ keyboard/IOP, □■□ IOP, □□■ IOP + host-ID PROM; **all off = success**. A failure stops the sequence and the IOP beeps (DIAG-HB Table 2-1).
2. **Boot softkeys** are drawn at the bottom of the display for **20 s** (the PSS/PSM text says 30 s). Keys F1..F10 (only configured ones are shown; F4, F8, F9, F10 blank):
   **F1** boot rigid disk, **F2** floppy, **F3** Ethernet (Network Executive menu: 1 Help, 2 Installer, 3 Offline Diagnostics), **F5/F6/F7** Boot Diagnostics from rigid/floppy/Ethernet (once = short, twice = long). F4 = RS232C boot [I - EEPROM has an RS232C-boot-allowed bit]. The EEPROM's default boot device is highlighted and auto-selected when the timer expires.
   **Holding F9 while rebooting** forces the safe default configuration (PSS 6-33, "If the processor will not boot ... reboot while pressing the F9 function key") [S].
3. Boot device load: the boot ROM reads the boot file via the IOP's boot ROM drivers into the 16 KB IOP SRAM (first stage), then loads further stages ("booting progress shown through maintenance/cursor codes", e.g. 2222 when asking for floppy #2).
4. If the EEPROM's "default boot diagnostics" = short/long and a non-diagnostic key is chosen, the short (resp. long) Boot Diagnostics run first; selecting any diagnostic softkey always runs the **long** version regardless.
5. Software boot: Pilot boot file from the rigid disk root page -> ViewPoint "bouncing keyboard" while starting.
* Boot Diagnostics MP/cursor codes (BOOTDIAG 6-9; DIAG-HB 3-19..3-21) [S]: A400-A40A IOP/CS tests (display vertical interrupt, IOP/PCO map-register test, host PROM test, control-store pattern tests), B500-B507/B800-B905/BB06-BB07 CP tests, CA00-CA14 memory tests, 0D00-0D06 Ethernet, 0E00-0E0B floppy, 0F00-0F09 RS232C, 1A00-1A07 system, 1B00-1B07 rigid disk, 1C00-1C0A PCO, 1D00-1D04 printer, 1E00-1E0B LPO/SPO, 1F00-1F0E PCX. `XX99` = waiting for keyboard input; keys 1,5,T,F,STOP,SKIP,L,N,O,E,Z,R,Q,M as listed in BOOTDIAG 3.5. Application-start failure codes 9999/76xx/77xx in DIAG-HB App A.
* Diagnostic cursor-code positions: top centre of screen; `M` moves it to bottom centre.

## 10. Other options

* **PCO** (Personal Computer Option, slot C5): second 80186 sharing the IOP bus; all its I/O is trapped by the I/O Trapper and serviced by the IOP; a 16 KB "display trapper" bitmap region with 50 dirty-bit areas feeds Mesa microcode that paints the PC window; PCE chip selects PCS2/3 (I/O 100-1FFh); bus switching via arbiter commands F2/F4/F8 (IOP-TR ch. 4; SYSREQ 6.3.1.9) [S]. EEPROM has "PC Option Hardware 1/2" attributes; the "PC option" on a 6085 requires 23-bit VM.
* **PCX** (6085-2): PC eXtension, a connection board to a "Companion 386" console (DIAG-HB glossary, 1F00-1F0E tests) [S]; no hardware docs.
* **LPO** (Local Printer Option): IOP-bus board in C5 driving the 4045 Laser CP through a byte/word parallel port; IOP DMA moves compressed video; test codes 1D00-1D04/1E00-1E04 (SVC 6-53) [S].
* **SPO** (Scanner/Printer Option): C5 board with two ports, one printer, one scanner or printer (7650 Pro Imager); needs 80 MB disk, >= 2.6 MB RAM, **8K control store, 24-bit VM, 19" display** (SVC 4-42 note) [S].
* **P12/P32 CQI draft printer** attaches to the DCE RS232C port via a Quadram print buffer (SVC 6-46).

## 11. Gaps (not answerable from the bitsavers docs)

* Exact register/port maps of IOP-2, DCM-2, MPB-2, PCX and the 6085-2 memory; 6085-2 boot diagnostic codes; colour display hardware; "Duke".
* The `FUJI Xerox` rigid disk list, the "Set Universal Option" encodings and "PC Option Hardware" encodings (see [6085-configuration.md](6085-configuration.md)).
* Schematics `TechRef_b0_MPB`, `TechRef_b1_DCM`, `TechRef_b2_MEB`, `Daisy_IOP_Schematic_Jun84` are scanned drawings with an OCR layer that is mostly noise; not usable as text.
