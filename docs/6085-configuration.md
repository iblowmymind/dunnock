# 6085 system configuration (EEPROM) and what each option means for the emulator

Tags: **[S]** stated in a document, **[O]** observed in the eight real EEPROM images in
`6085/firmware/6085_IOP_Firmware.zip` (`EEPROM_93C46/U128_IOP_sn_*.bin`, 128 bytes each), **[I]** inferred.
Citations use the shorthand defined in [6085-hardware.md](6085-hardware.md); "DIAG-HB" = Diagnostics Handbook 700P02610 (Mar 1990).

## 0. Container format

* IC "U128" on the IOP board: a 64 x 16 serial EEPROM (National NMC9346 in the 1984-85 design, 93C46 in later builds; 128 bytes on the service manual p. 6-50) [S].
  Accessed via IOP register D0h (CS b12, CLK b13, DI b15) and read back on input-port b11 (see hardware doc section 4). The in-memory image shown by the diagnostics is "Word1..Word64" (1-based).
* **Byte order in the .bin dumps is little-endian** (low byte first): word *n* (1-based) = `bin[2n-2] | bin[2n-1] << 8`. With this order the diagnostics' displayed values match
  (e.g. word 4 = `00E1`, word 13 = `1102`, word 22 = `4000`). [O]
* **Checksum (verified on all eight images) [O]**: start `s = 0`; for each of words 1..62: `s += w` (16-bit **ones-complement** add, i.e. end-around carry: `if s > 0xFFFF { s = (s & 0xFFFF) + 1 }`),
  then **rotate `s` left by 1 bit** (after every word, not once at the end). **Word 63 = s; word 64 = ~s** (`DIAGPLAN` App A calls them "checksum and its complement";
  SVC/DIAG-HB print "Checksum: 95CEH, Inverted Checksum"). If the check fails the IOP ROM posts an error, waits for a key and falls back to the safe default configuration (DIAGPLAN A.3) [S].
* Diagnostics say the "Show modified EEPROM contents" screen displays "words 1 through 24" as configuration (DIAG-HB 4-72) and "Set RAM Bad Page" edits **26 words (index 1-26)** = EEPROM words 37-62; words 25-36 are unused and zero in every dump [S/O].
* Safe default when the EEPROM is invalid or **F9 is held at boot** (PSS 6-33; DIAGPLAN A.3): smallest memory, display "experiment" (the boot code times vertical-retrace intervals to guess the crystal/display), both floppy types present, Ethernet present [S].
  Setting a rigid-disk type also writes a description of the disk to the **SDD page** (cyl 0, page 14); with Off-Line Diagnostics >= 2.0.1 the boot code prefers the SDD page over the EEPROM disk fields (DIAG-HB 4-14, 5-24) [S].

## 1. Word map (best current knowledge)

| Word | Contents | Evidence |
|---|---|---|
| 1 | EEPROM format version (1) | "EEPROM Version Number" first field of fig 5-55; = 0001 in all dumps [O] |
| 2 | RAM version number (1) | "Ram Version Number: 1" [S]; 0001 [O] |
| 3 | Bad-page-table version (1) | "Bad Page Versi(on)"; 0001 [O] |
| 4 | **Boot parameters** (below) | [S]+[O] |
| 5 | **Display** (below) | [O]/[I] |
| 6 | **Keyboard** (hi byte) / Y-alignment (lo byte = 0x10) | [O]; fig 5-55 shows "Xalignment: 1  Yalignment: 16" |
| 7 | rigid disk **heads << 8 \| sectors/track** (0x0810 = 8 heads x 16; 0x0410 = 4 x 16) | [S] fig 5-54 `0410`, [O] |
| 8 | rigid disk **cylinders** (0x0132 = 306 etc.) | [S]/[O] |
| 9 | reduced-write-current cylinder (FFFF = none; "Reduce drive current Cyl: 65535") | [S]/[O] |
| 10 | write-precompensation cylinder (0x0080 ST212, 0x0100 Q540; 7FFF/FFFF = none) | [S]/[O] |
| 11 | **rigid disk type code** (not the menu number) | [O] |
| 12 | constant 0xFF03 in all eight dumps; hidden in the manual's figure (probably landing-zone/RPM/VCM descriptor: manual shows "Landing Zone: 0, RPM: 3600, VCM Disk: No") | [O] unknown meaning |
| 13 | **CS size / VM size / memory size** (below) | [S]+[O] |
| 14 | hi byte = default boot diagnostics (0 short, 1 long, 2 none); lo byte = 02 in all dumps ("Default Diagnostics: NORMAL") | [S]/[O] |
| 15-18 | RS232C **DCE** device type, DCE attributes, **DTE** device type, DTE attributes (fig 5-55 order) | [I]; word 17 = 0101 in one dump, rest 0 |
| 19 | **Universal option 1** descriptor (type/attributes/interrupt allocation packed); **0x1101 = SP Option** (SVC REP 4.28 step 11 sets WORD 19 to 1101); 0x0880 seen on a floppy-less 40 MB unit (likely LP option, unconfirmed) | [S]/[O]/[I] |
| 20, 21 | universal option 2, 3 descriptors (menu "Override Expansion Interrupt Allocations") | [I]; always 0 in dumps |
| 22 | floppy drives 0-3, one nibble each, drive 0 in bits 15-12 (0 none, 4 = 360 KB, 6 = 1.2 MB, 8 = cartridge tape) | [S] fig 5-54 `4000`; [O] |
| 23, 24 | PC option board / PC hardware attribute words (observed: 24 = FFFF in two dumps) | [I] |
| 25-36 | unused (0) | [O] |
| 37-62 | RAM bad page map (26 words; "Bad Memory Page Map (in Decimal)"); keep all zero | [S]; bit-to-page mapping **not documented** |
| 63 / 64 | checksum / ~checksum | [O] verified |

## 2. Word 4 - boot parameters

`bits 3-0` default boot device: **0 none, 1 rigid disk, 2 floppy, 3 Ethernet** (menu numbers 1-4 minus 1); menu also has "5 - New Boot Device" (user-entered code) [S: DIAG-HB 5-50].
`bit 4` = **no boot icons** (0 = "Icons at Boot: Present"). `bit 5` rigid-disk boot allowed, `bit 6` floppy boot allowed, `bit 7` Ethernet boot allowed, `bit 8` RS232C boot allowed. [S] by the sample screen: `00E1` shows Default Boot Device Rigid, Icons Present, Rigid/Floppy/Ethernet Allowed, RS232C Not Allowed (fig 5-41/5-55).
[O]: all dumps `00E1` except the floppy-less unit `00A1` (floppy boot bit 6 clear) and one `01E1` (RS232C boot allowed).
**Emulator**: if rigid bit set, show F1 softkey; F2 only if bit 6 and a floppy is configured; F3 if Ethernet allowed; F4 (RS232) if bit 8; default key highlighted after the 20 s timer. "Icons at boot" selects whether the boot icons (rigid disk / floppy / network) are drawn on the softkey bar.

## 3. Word 5 - display (screen) and word 6 keyboard

Menu: **Present / Not Present**; "Screen is set to Black & White (Y/N)"; "Bit Mapped"; "Small screen (B&W = 15 inch, Color = 13 inch)" vs large (19" B&W / 15" colour) (DIAG-HB 5-51; PSS 6-34 shows the shipping default "Present, Black&White, Bit Mapped, Small Screen") [S].
Bits: **bit 8 present** [S: caller's decode agrees with all dumps: hi byte 01]; **bit 2 large screen** (19": `0105` in 7 dumps; the 15" machine sn_816349 has `0101`) [O]; **bit 7 not-bit-mapped** (character-mode display) and **bit 1 colour** per the caller's notes (never set in any dump; no colour Daybreak display is documented) [I].
**Bit 0 is set in every dump** (0x05 / 0x01 low byte) and is probably the "X alignment = 1" shown on the Show-EEPROM screen (alignment feature is "not supported" by the diagnostics, DIAG-HB/FE training "Display Alignment command is not supported for this system") [I].
**Emulator**: Dunnock models only the B&W bit-mapped displays: small = 832x633 active in a 896x697 raster (15"), large = 1088x861 (19"); see hardware doc section 7. The IOP boot ROM also probes the display type through the vertical-retrace interval when the EEPROM is invalid.

Word 6 hi byte **keyboard**: menu "1 No Keyboard, 2 U.S., 3 European, 4 Japanese, 5 Lear-Siegler, 6 Enter new type" (DIAG-HB 5-54) and user-level prompt only U.S./Japanese/European. Code = menu number - 1 => 0 none, **1 US** [O], 2 European [I], **3 Japanese** [caller], 4 Lear-Siegler [I].
Keycap kit/part tables: US 650/-, Japanese 940/-, European -/930 (PSM table 6-1) [S]. Low byte 0x10 = 16 = "Yalignment" [O/I].

## 4. Words 7-11 - rigid disk geometry

Heads/sectors/cylinders/precomp/reduced-current as in the table above; see [6085-rigid-disks.md](6085-rigid-disks.md) for the type table and the "Mod" scheme.
Initial shipping configuration is "Rigid disk: not present / 10MB Mod 1" until the SCU is run (DIAG-HB 4-62, SVC 6-30) [S].
DCB uses "(No. of heads)+1" and "(No. of cylinders)+1" fields, i.e. the EEPROM word is the count and the DCB carries the count+1 convention of the 8x305 microcode (IOP-TR A-2) [I].

## 5. Word 13 - control store / virtual memory / memory size

`bits 15-12` **control store size**: one-hot 1 = 4K, 2 = 8K, **4 = 16K** (6085-2; 3 before Oct 1988) [S: mesa-archive EEpromDefs.mesa]; `bits 11-8` **virtual memory**: 1 = 22 bits (8 MB), 2 = 23 bits (16 MB), 3 = 24 bits (32 MB); `bits 7-0` **memory size code**.
[S] DIAG-HB 5-60 (menu: VM 22/23/24; control store 4K/8K/16K; "VM and Control Store Settings: Virtual Memory Size: 23 bits = 16MB; Control Store Size: 4K") and 5-65 (`1102` = 22 bits/4K/1.1 MB).
[O] decode of the dumps: `120C` (4K, 23-bit, 3.7 MB) ; `230C` (8K, 24-bit, 3.7 MB, the SP-option build) ; `220C` (filename says "8kCS_3.7mb": 8K, 23-bit) ; `1306` (4K, 24-bit, 2.1 MB) ; `120A` (4K, 23-bit, 3.2 MB); `1204` (4K, 23-bit, 1.6 MB).

Memory size code = 2 x (1 + number of populated MEB IC rows): **0x02 = 1.1 MB (1152 KB, DCM only), 0x04 = 1.6 MB, 0x06 = 2.1 MB, 0x08 = 2.6 MB, 0x0A = 3.2 MB, 0x0C = 3.7 MB** (0x02, 0x04, 0x0A, 0x0C and 0x06 observed; 0x08 interpolated) [O/I]. The IOP source (mesa-archive `MesaVM.asm`, `VMMDefs.asm`) reads the byte as 256 KB units above the first megabyte, capped at 4 MB, so 0x0C is the 6085-2's 4.0 MB; the SCU labels show usable memory after the display bank [I].
Menu: "1.1 (standard), 1.6, 2.1, 2.6, 3.2, 3.7 MB"; the MEB board's "Memory Matrix Label" letters (none/A/B/C/D) give 1.6/2.1/2.6/3.2/3.7; no label => no MEB => 1.1 MB (DIAG-HB 4-64, 5-56; SVC 6-31) [S].
Real sizes: 1152, 1664, 2176, 2688, 3200, 3712 KB (hardware doc section 3). **Version 3.0 diagnostics (6085-2)** offer only "2.0 MB / 4.0 MB" memory settings (DIAG-HB fig 5-46A; the DCM-2 has 4.0 MB) [S]; the encoding for those is unknown.
VM rules (DIAG-HB 4-60, 5-60): keep **23 bits** with PC option or LP option; **24 bits** with SP option; larger is not faster (map uses real memory: matters at 1.1 MB). Control store: 4K default; SP option and Versatec Expert System need **8K**; 6085-2 requires **16K**.
Emulator: the Mesa processor model needs control-store size and the real-memory size; microcode loaded by the IOP decides (4K vs 8K microcode); VM size is only read by Pilot software (24-bit VM needs 8K microcode).

## 6. Word 14 - boot diagnostics

Menu: 1 Set Boot Diagnostics to Short, 2 Long, 3 No Boot Diagnostics -> hi byte 0 / 1 / 2; the user-level prompt "Do you want Diagnostics to be run automatically when you reset or turn on your processor? [Y/N]" sets short (Y) or none (N) (DIAG-HB 4-66) [S].
"Default Diagnostics" low byte observed constant 02 ("NORMAL") [O].

## 7. Word 22 - floppy drives (and cartridge tape)

Menu "Set Floppy Disk Parameters: 1 360 KB, 2 1.2 MB, 3 Cartridge Tape, 4 Not Present, 5 Enter value for new disk type, 6 Default configuration, 7 Do not change", asked for drive zero, then drive one (tape) (DIAG-HB 5-53) [S].
Nibble codes: 0 none, **4 = 360 KB (SA455 48 tpi)**, **6 = 1.2 MB (SA475 96 tpi 15 sector, 500 kb/s, 360 rpm)**, **8 = cartridge tape**. Drive N occupies bits (15-4N)..(12-4N) (drive 0 = top nibble). Example screen "Floppy Drive Zero: 360 KB, One: Cartridge Tape, Two/Three: Not Present" = `4800` [I]; dumps `4000` [O].
User-level prompts: "Which floppy disk drive? NONE / 360 KB / 1.2 MB", "Cartridge Tape option? [Y/N]". Tape drive requires VP 2.0 or later software and hardware version B2 (SVC note 4).
**Emulator**: with word22 = 0 there is no floppy; the Boot softkey F2 is dimmed. The 80186-DMA/FDC model must support both 250 kb/s 9-sector (360K, 720K) and 500 kb/s 15-sector (1.2M) formats; select through control register 80h bits 3 and 10.

## 8. Option boards (PC option, universal option, interrupts)

SCU menu "Set PC and Other Option Boards": 1 PC Option Board Parameters ("Do you have a PC Option Board? Attributes for PC Option Board Hardware 1 / 2"), 2 Universal Option Board Parameters (**LP Option, SP Option, Not Present, Enter value for new option type, Default configuration, Do not change**), 3 **Override Expansion Interrupt Allocations**, 4 return; "Option Board Information" lists "PC Option Board / PC Hardware 1 / PC Hardware 2; Universal Option 1..3: Attributes, Interrupt Allocation" (DIAG-HB 5-57, 4-70) [S].
* **LP Option (LPO)**: Local Printer Option board in slot C5 ("universal option" slot = the single general option slot on Daybreak) drives the 4045 Laser CP via an 8-bit/16-bit parallel port; VM stays 23 bits. **SP Option (SPO)**: Scanner/Printer Option, two ports (printer, scanner or printer) for the 7650 Pro Imager, requires 8K CS + 24-bit VM + 80 MB disk + >= 2.6 MB RAM + 19" display (SVC 4-41).
  "Universal" = a generic IOP-expansion-channel option (J13: A.00-A.15, data, IORd'/IOWr', XIntrReq0-7, ExpDmaReq') whose type/attributes/interrupt allocation are carried in the EEPROM so the IOP OS can bind a driver (IOP-TR Table 1.2; DIAG-HB 5-57) [S/I].
* **Interrupt allocation**: option boards raise **XIntrReq0-7**, which funnel through the expansion 8259A (I/O 60/62) into the slave 8259A. The per-option "Interrupt Allocation" field assigns which XIntrReq the option uses; "Override" lets service pick (Dunnock may default to the value in word 19-21 and else XIntrReq0) [I].
* **PC option (PCO)** = PC emulation 80186 board; **PCX** (6085-2) connects to a "Companion 386". EEPROM keeps two hardware attribute words. [S/I]
* Boot Diagnostics "System Configuration check" test codes 1C00 (PCO), 1D00 (printer), 1E00 (LPO/SPO), 1F00 (PCX) read these EEPROM fields (DIAG-HB 3-18) [S].

## 9. Hardware version and misc

* "Set Hardware Version Number": 1 **B0/B1**, 2 **B2**, 3 set new, 4 return; sample "Hardware Version Number: B2" (DIAG-HB 5-61, 5-65). B1 vs B2 are board spins (B1 used a different backplane/DCM/IOP layout in PSS; B2 and later are what the IOP-TR describes: "this manual corresponds to B2 and later builds") [S]. Storage location unknown (not in word 1-24 dumps as an obvious field; maybe word 12 or packed in 1-3) [I].
* Display of the Show screen also lists "DCE device type/attributes, DTE device type/attributes" = RS232C channel A/B types.
* "Recalculate and Display EEPROM Checksum" has a "Checksum Override TRUE/FALSE" choice (TRUE actually writes the new checksum) (DIAG-HB 4-71).
* SCU access levels: Normal User (Show/Set Configuration), System Administrator, Technical Support (passwords "fie" or "rexifsn" are printed in PSS 6-34 and SVC 4-42) giving the 18-item menu: 1 Set RAM Bad Page, 2 Boot Device, 3 Default Boot Diagnostics, 4 Display, 5 Floppy/Cartridge Tape, 6 Keyboard, 7 Memory Size, 8 PC and Other Option Boards, 9 Rigid Disk, 10 VM and Control Store, 11 Hardware Version, 12 Recalculate checksum, 13 Read actual EEPROM (abort changes), 14 Show modified EEPROM (hex), 15 Show modified EEPROM, 16 Write EEPROM with manufacturing defaults, 17 Write EEPROM, 18 previous menu [S].

## 10. Observed EEPROM images (all numbers are little-endian words, 1-based)

| File (serial_checksum) | w4 | w5 | w6 | w7 | w8 | w9 | w10 | w11 | w13 | w14 | w17 | w19 | w22 | w24 | w63 | note |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| sn_040786_0935 | 00E1 | 0105 | 0110 | 0810 | 03C0 | FFFF | FFFF | 0008 | 1306 | 0002 | 0 | 0 | 4000 | 0 | E153 | Apr 1986, 960 cyl, 4K CS, 24-bit VM, 2.1 MB |
| sn_051387_0771 | 00A1 | 0105 | 0110 | 0810 | 01E0 | FFFF | 0100 | 0005 | 230C | 0002 | 0 | **0880** | 0 | 0 | 5141 | May 1987, 480 cyl Q540, no floppy, 8K CS, 24-bit VM |
| sn_012188_0802 | 00E1 | 0105 | 0110 | 0810 | 0400 | FFFF | 7FFF | 000D | 120C | **0202** | 0 | 0 | 4000 | 0 | 01AC | Jan 1988, 1024 cyl / 8 heads, boot diag none |
| sn_021688_08CD | 00E1 | 0105 | 0110 | 0810 | 03C0 | FFFF | 7FFF | 0008 | 230C | 0002 | **0101** | 0 | 4000 | 0 | 619C | Feb 1988 |
| sn_071888_08CA_8kCS_3.7mb | 00E1 | 0105 | 0110 | 0810 | 03C0 | FFFF | 7FFF | 0008 | 220C | 0002 | 0 | 0 | 4000 | 0 | 1D5C | Jul 1988 |
| sn_091688_094E | 00E1 | 0105 | 0110 | 0810 | 01E0 | FFFF | 0100 | 0005 | 1204 | 0002 | 0 | 0 | 4000 | FFFF | 0D1B | Sep 1988, Q540, 1.6 MB |
| sn_810219_0AC9 | 00E1 | 0105 | 0110 | 0810 | 03C0 | FFFF | 7FFF | 0008 | 230C | 0002 | 0 | 0 | 4000 | FFFF | 215C | |
| sn_816349_08B5 | 01E1 | 0101 | 0110 | 0810 | 03C0 | FFFF | 7FFF | 0008 | 120A | 0002 | 0 | 0 | 4000 | 0 | CD5B | 15" display, RS232 boot allowed, 3.2 MB |

(w1=w2=w3=0001, w12=FF03, w15,16,18,20,21,23 = 0, w25-62 = 0 in all. Note the geometry in all of these is 8 heads x 16 sectors: heads << 8 | sectors = 0x0810.)

## 11. Recommended Dunnock defaults

* Emit a valid EEPROM (checksum per section 0) with: w1-3 = 1, w4 = 0x00E1, w5 = 0x0105 (19") or 0x0101 (15"), w6 = 0x0110, w7/w8/w9/w10/w11 = chosen disk row, w12 = 0xFF03, w13 = `0x120C` (4K CS, 23 bits, 3.7 MB) or `0x1102` (1.1 MB), w14 = 0x0002 (short) / 0x0202 (none), w22 = 0x4000 (360K) / 0x6000 (1.2M), others 0.
* For the 1.1 MB base machine real memory is 1152 KB; for each MEB row add 512 KB; real memory above 1536 KB lives on the MEB.
* A mismatched checksum should (like hardware) make the IOP ROM show an error and fall back to the safe default (smallest memory, both floppies, display probing, Ethernet).
