# 6085 rigid disks: supported drives, format layout and the RDC interface

Tags: **[S]** stated in a document, **[O]** observed in the eight real EEPROM images (`6085/firmware/6085_IOP_Firmware.zip`), **[I]** inferred.
Short citations as in [6085-hardware.md](6085-hardware.md): DIAG-HB = Diagnostics Handbook 700P02610 (Mar 1990); SVC = Service Manual 700P05710 (Oct 1988);
PSM/PSS = Product Support Manual/Supplement (Oct 1985); IOP-TR = Dove IOP Board Technical Reference v1.2 (Jul 1987); RD-REV = Dove IOP Rigid Disk review (Jun 1984).

**Important:** none of the bitsavers documents contains a cylinders/heads/sectors table for the drives. What the documents *do* give is (a) the list of supported drives (menu), (b) a
per-model **page-layout table** (DIAG-HB Table 4-1) from which the head count can be derived, and (c) the EEPROM drive-type code/geometry for five types via the real EEPROM dumps.
Everything else (vendor geometry for models the caller does not already have) must come from vendor data sheets.

## 1. The drive menu ("Disk Types Supported", US/RX list)

DIAG-HB 5-59 (fig 5-49; page image checked against the OCR): "WARNING: Different Model (Mod) numbers for the same vendor drives are NOT equivalent, and are formatted for
different capacities. Changing Mod numbers on the same vendor drives WILL REQUIRE REFORMATTING which will cause unrecoverable loss of the entire disk contents!" [S].
First prompt: `1 - Set FUJI Xerox Rigid Disks`, `2 - Set US/RX Rigid Disks`, `3 - Return`; then the list below; 29 = "Enter value for new disk type" (type-in of all parameters), 30 = return.
The user-level "Which rigid disk do you have?" prompt omits entries 4 (20MB Mod 2 TM702) and 9 (20MB Mod 6 D3126) (DIAG-HB 5-59 note) [S].

Heads column = (Table 4-1 "Cylinder 0" page count) / 32 [I] (explained in section 3). Where the geometry is known from the caller or from an EEPROM dump it is shown; "-" = not in any document.

| # | Xerox name | Vendor model | Table 4-1 cyl-0 pages | Scavenger pages | User starts at page | Heads [I] | Known EEPROM geometry (cyl/heads/spt, precomp, reduced-wc, code) |
|---|---|---|---|---|---|---|---|
| 1 | 10MB Mod 1 | Seagate ST212 | 0-127 (128) | 128-2328 | 2329 | 4 | 306/4/16, precomp 0x80, RWC none, code 1 (caller; DIAG-HB fig 5-54 shows `0410`,`0132`,`0080`) |
| 2 | 10MB Mod 2 | Seagate ST213 | 0-63 (64) | 64-2264 | 2265 | 2 | 613 (0x265)/2/16, precomp 0x12C, code 9 (caller) |
| 3 | 20MB Mod 1 | Tandon TM703 | 0-159 (160) | 160-2860 | 2861 | 5 | - |
| 4 | 20MB Mod 2 | Tandon TM702 | 0-127 (128) | 128-2828 | 2829 | 4 | - (Table 4-1 has one "20MB Mod 2" row for both TM702 and ST4026) |
| 5 | 20MB Mod 2 | Seagate ST4026 | 0-127 | 128-2828 | 2829 | 4 | - |
| 6 | 20MB Mod 3 | Quantum Q530 | 0-191 (192) | 192-2892 | 2893 | 6 | - |
| 7 | 20MB Mod 4 | Seagate ST225 | 0-127 | 128-2828 | 2829 | 4 | - |
| 8 | 20MB Mod 5 | "MR322" | not in Tables 4-1/4-3 | - | - | - | - |
| 9 | 20MB Mod 6 | "D3126" | not in tables | - | - | - | - |
| 10 | T20MB Mod A | Tandon TM703 | 0-159 | 160-3160 | 3161 | 5 | - |
| 11 | T20MB Mod B | Tandon TM702 | 0-127 | 128-3128 | 3129 | 4 | - |
| 12 | T20MB Mod B | Seagate ST4026 | 0-127 | 128-3128 | 3129 | 4 | - |
| 13 | T20MB Mod C | Quantum Q530 | 0-191 | 192-3192 | 3193 | 6 | - |
| 14 | T20MB Mod D | Seagate ST225 | 0-127 | 128-3128 | 3129 | 4 | - |
| 15 | 40MB Mod 1 | Quantum Q540 | 0-255 (256) | 256-4056 | 4057 | 8 | **480/8/16, precomp 0x100 (256), RWC none, code 5** [O] (two dumps; boot-diag sample "Last cylinder 479, last head 7, last sector 15" DIAG-HB 5-27) |
| 16 | 40MB Mod 2 | Micropolis 1303 ("M1303") | 0-159 (160) | 160-3960 | 3961 | 5 | - |
| 17 | 40MB Mod 3 | Seagate ST4051 | 0-159 | 160-3960 | 3961 | 5 | - |
| 18 | 40MB Mod 4 | Seagate ST251 | 0-191 (192) | 192-3992 | 3993 | 6 | - |
| 19 | 40MB Mod 5 | "MR535" | not in tables | - | - | - | - |
| 20 | 40MB Mod 6 | "D5146H" | not in tables | - | - | - | - |
| 21 | T40MB Mod C | Seagate ST4051 | 0-159 | 160-4560 | 4561 | 5 | - |
| 22 | T40MB Mod D | Seagate ST251 | 0-191 | 192-4592 | 4593 | 6 | - |
| 23 | 80MB Mod 1 | Micropolis 1325 ("M1325") | 0-255 (256) | 256-6356 | 6357 | 8 | **960/8/16**, precomp none (0x7FFF; one dump 0xFFFF), RWC none, **code 8** [O] (5 dumps; caller) |
| 24 | 80MB Mod 2 | Seagate ST4096 | not in tables | - | - | - | - |
| 25 | 80MB Mod 3 | "M2243AS" (Micropolis 2243AS?) | not in tables | - | - | - | - |
| 26 | 80MB Mod 4 | Toshiba "MK56FB" | not in tables | - | - | - | - |
| 27 | 100MB Mod 1 | "355-100" (printed "94355-100" in Table 4-3; CDC/Imprimis Wren-class) | 0-287 (288) | 288-7388 | 7389 | 9 | - |
| 28 | 190MB Mod 1 | Maxtor XT2190 | printed "0-480" (481) | 481-12781 | 12782 | 15 (=480/32) | - (mentions "Last cylinder"/limits only via SDD/EEPROM) |
| - | (none/unknown) | | | | | | **code 0x0D = 1024 cyl / 8 heads / 16 spt**, precomp none, RWC none [O] (sn_012188): matches an 80MB-class 8-head drive; identity not stated. |

Footnotes:
* Table 4-1 rows (page image DIAG-HB 4-17): 10MB Mod 1; 10MB Mod 2; 20MB Mod 1, 2, 3, 4; T20MB Mod A, B, C, D; 40MB Mod 1; "40MB Mod 2, 3" (one row); 40MB Mod 4; T40MB Mod C, D; 80MB Mod 1; 100MB Mod 1; 190MB Mod 1. Mod 5 and Mod 6 entries, 80MB Mod 2-4 and Fuji drives are absent from every table I could find. [S]
* The older Table 4-3 / PSM (Oct 1985) / SVC lists use the vendor->Xerox cross reference (e.g. "Seagate ST212 = 10Mb Rigid Disk Model 1, Tandon TM703 = 20Mb Model 1, TM702 = 20Mb Model 2, Seagate ST4026 = 20Mb Model 2, Quantum Q530 = 20Mb Model 3, Quantum Q540 = 40Mb Model 1, Micropolis 1303 = 40Mb Model 2, Micropolis 1325 = 80Mb Model 1") (PSM 6-3x, SVC 4-8, 6-31) [S]; the 1985 manuals list only the 1/2/3-style Mods and ST4026/Q530 numbering differs slightly (PSM calls ST4026 Mod 2 and Q530 Mod 3, but one list says Q530 = Mod 2) - the 1988-90 manuals are authoritative.
* Drive unformatted capacities listed in the 1984 design docs: "Seagate ST212 12.8 MB, Quantum 520/540 21/42 MB, Micropolis 1303 35 MB, Atasi 3075 75 MB, Maxtor XT-2085 89 MB" (SYSREQ 6.3.1.4; RD-REV 1.1) - the Dove drive interface = ST506/ST412, 5 Mb/s (200 ns/bit), 3600 rpm, up to 16 heads (4-bit head select; the reduce-write-current line is re-assigned to head-select 3, so drives that need RWC are limited to 8 heads) (IOP-TR 5-7; RD-REV 2.1) [S].
* Capacity from the geometry (512-byte pages): ST212 306x4x16 = 19,584 pages (10.0 MB); ST213 613x2x16 = 19,616; Q540 480x8x16 = 61,440 pages (31.5 MB); M1325 960x8x16 = 122,880 pages (62.9 MB). Hence "20/40/80MB" are marketing sizes. [I]

### Vendor-native geometry (NOT from the documents - my background knowledge, **unverified**; check against a real SDD page)
ST212 306c/4h/17s; ST213 615c/2h/17s; ST225 and ST4026 615c/4h/17s; ST251 820c/6h/17s; ST4051 977c/5h/17s; ST4096 1024c/9h/17s; Quantum Q540 512c/8h/17s; Micropolis 1325 1024c/8h/17s;
Maxtor XT-2190 1224c/15h/17s (MFM). The Xerox values for the first four known types (306/613/480/960) suggest Xerox keeps the full cylinder count for ST212, drops 2 cylinders for ST213 (615->613) and drops 32/64 for Q540/M1325 (512->480, 1024->960) while using **16 sectors/track** of the 17 the MFM drives offer. That fits the 18 sectors?-no: 16 spt x (512+...) bytes = 9,760 bytes/track + gaps = within 10,416 [I].

## 2. What "T20MB" / "T40MB" mean

"**T = Expanded Capacity**" model: "The term T20MB refers only to the Expanded Capacity Rigid Disk Drive, part number 121S02237 (the 20MB Standard Capacity drive is 121S02231). Whenever a 20MB drive is replaced it must be upgraded, if required, to an Expanded Capacity system" (SVC REP 4.10.1, 4-9) [S]. The marking "Model 3 or C*" etc. means "* = Expanded Capacity Model (T20MB or T40MB)" (SVC 6-30). The Expanded Capacity formats are required for ViewPoint 1.1 and later software.
Mechanically it is the *same drive* as the plain Mod with a *different format*: Table 4-1 shows the T rows have the same "Cylinder 0" size but a larger **Scavenger** area: TM703: Scavenger 160-2860 (2700 pages) -> T20MB Mod A 160-3160 (3000 pages); ST4026/ST225 128-2828 -> 128-3128 (2700 -> 3000); Q530 192-2892 -> 192-3192; ST4051 (40MB Mod 3) 160-3960 (3800 pages) -> T40MB Mod C 160-4560 (4400); ST251 192-3992 -> 192-4592. I.e. +300 pages on 20 MB drives and +600 pages on 40 MB drives. [S/I]. Because the Mod/T letter changes the page layout, switching it requires a reformat.

## 3. Pilot physical volume layout (DIAG-HB 4-13..4-17) [S]

* **Cylinder 0 is guaranteed error-free by the vendor.** Page 0 = **Physical Volume root page**; page 1 = **Bad Page Table** (up to **128** bad pages; a bad page on cylinder 0 cannot be entered, the drive must be replaced); pages 2-5 ... (Figure 4-2 shows PV root page, bad-page table, ... , SDD page at 14, up to 15); page **14 = SDD page** ("Self Describing Disk": drive type and parameters; written at format time and by SCU >= 2.0.1; the boot code uses the SDD page if present and valid, otherwise the EEPROM) (DIAG-HB 4-14).
* Logical volumes: the first page of each is the **logical volume root page**, the last page is the **marker page**. Table 4-1 columns give the first page of each area: "Cylinder 0" area (PV root, bad page table, SDD, ...), **Scavenger** volume, **User** volume (everything above). Ranges are Pilot **page numbers** counted in the order cylinder-major, head, sector.
* *Interpretation of the page counts [I]*: for the four drives with known geometry (ST212 4 heads, ST213 2, Q540 8, M1325 8) the "Cylinder 0" page count (128/64/256/256) equals **2 x heads x 16**. The same relation gives heads = 5, 6, 9, 15 for the other rows (TM703/ST4051/M1303 = 5, Q530/ST251 = 6, 100MB = 9, XT2190 = 15; the 190MB row's "000-480" is probably an off-by-one typo for 480 pages). The reserved "cylinder 0" system area therefore appears to span **two cylinders** (cyl 0 and cyl 1) in the logical page numbering.
* Physical volume name is **RD0** ("Creating Pilot volume named RDO to hold Bad Page Table...", DIAG-HB 4-55; FE training "creates physical volume RdO and logs bad pages").
* 6085-2 uses **Pilot 150** = "labelless" operating system: the label check is unused (errors appear as "Data Lost Page"/"Unrecoverable Disk Error"), but the Off-Line Diagnostics still report label errors (DIAG-HB 4-15) [S]. For the 6085 (Pilot 15.x) labels are fully used.
* **"Diagnostic cylinder"** : the diagnostics repeatedly mention "the Diagnostic Cylinder" (Boot-diag D4/DE/E tests "Non-Destructive Test on Cylinder 0 and Diagnostic Cylinder", "Destructive Short Test on Diagnostic Cylinder"; Confidence Test writes 0000/1111/0101/1010 patterns there; test 1B06 "Seek Read Headers on Diagnostic Cylinder"; DIAG-HB 3-8, 4-20/21, 3-17) [S]. **Its location is never stated.** Reasoning: the logical geometry is smaller than the physical one for ST213 (613 of 615 [vendor value from background knowledge]), Q540 (480 of 512) and M1325 (960 of 1024), so the **diagnostic cylinder is most plausibly the first cylinder beyond the logical area** (cylinder = EEPROM cylinder count) and is formatted like any other [I]. The RDC "Current cylinder too big" error 82h applies only to the logical range, so any implementation must let diagnostics seek to cylinder N (EEPROM cylinder count). No document mentions reading "last cylinder" for the SDD.

## 4. Sector / track format (RD-REV 2.2.2, IOP-TR 5-7 fig 5.3)

* Soft-sectored, MFM, 5 Mbit/s = 200 ns/bit, 3600 rpm => nominal **10,416 bytes/track** (min 10,311, -1 %). **16 sectors/track** (EEPROM word 7 low byte = 0x10). Sectors are numbered **0-15**; the boot-diag Trace Table shows reads advancing sector 11 + 2 sectors -> 13, i.e. **no interleave** (consecutive sectors) [S/I]. `FSEC` in the DCB is the "first sector number per track".
* Each sector = **Header block + Gap2 + Label block + Gap3 + Data block** then Gap4; block = Sync + Address-Mark(2: AM byte + block-ID byte) + Data + CRC/ECC + Guard.

| Item | bytes | detail |
|---|---|---|
| Index gap (Gap1) | 50 | zeros (or E5h); format may overrun the index |
| Header block | 24 | sync 14, AM 2, data 4 (cylinder word, head/sector word), CRC 2, guard 2 |
| Gap2 | 6 | |
| Label block | 40 | sync 14, AM 2, **data 20 = 10 words**, CRC 2, guard 2 |
| Gap3 | 6 | |
| Data block | 534 | sync 14, AM 2, **data 512**, **ECC/CRC 4**, guard 2 (figure: "512 / 4 / 2") |
| Gap4 (data -> next header) | 12 | |
| Gap5 (after last sector) | 426 nominal (>= 321 at the slowest speed; must be >= Gap4+10 % of track = 111) | |

  Track total = 50 + 16 x (24+6+40+6+534 = 610) + 15 x 12 + Gap5 = 50 + 9,760 + 180 + 426 = **10,416** (RD-REV p. 3; IOP-TR shows the same arithmetic) [S].
* **Header** data = `cylinder word` + `(head << 8 | sector)` word (the DCB "header image"). **Label** (20 bytes, 10 words, "Label image" in DCB): FID0..FID4 (5 words, Pilot file id), FPLo, FPHi&Flags (file page number + flags), FT (file type), bootCLLo, bootCLHi (boot chain link) (IOP-TR A-3). Data = 256 words.
* Only the **Format** operation writes headers (minimum one track), the RDC has no write-header command; data can be written without rewriting the label and vice-versa, but once a block is written the following blocks of that sector must be written too (RD-REV 2.2.2).
* **Formatter** (DIAG-HB 4-32, 5-32): erases, writes headers, tests each page with `Number of passes` (default 25) x **11 data patterns FFFF, 0000, AAAA, 5555, 6666, 9429, BD68, 4294, D6BD, 2942, 9303**; bad pages are recorded in the Bad Page Table (page 1; "Bad spot falls in an unused gap. Ignore it." for flaws in gaps; "Cylinder 0 problem" if the same page fails twice or more than six bad pages occur in < 401 passes; cylinder-0 bad pages are re-read 200 times to tell soft from hard); then creates PV **RD0**, and writes the EEPROM drive description and the SDD page (page 14). 3-15 minutes per pass depending on size. Manufacturer defect lists can be entered by page number or by "manufacturer's error map" (spot length in bits).

## 5. Rigid disk controller (RDC) architecture (IOP-TR ch. 5, RD-REV)

* **8X305** microcontroller (Signetics, 8-bit, 200 ns/instruction, clocked by the 10 MHz 2x write clock), microcode in 2K x 24 PROM (three PROMs: two instruction, one I/O field; "V1/V2 82S191C" PROM images are in the firmware zip), 256-byte scratchpad (two 256x4 RAMs), WD-style MFM read/write logic (parallel/serial converters, CRC/ECC chip, MFM generator, delay line with 12 ns taps for write precomp, PLL data separator, address-mark detector: AM = missing clock), 8-bit command and status registers to the IOP.
* **FIFO** 512 words x 17 bits (= 2 sectors) between RDC and DMA; bit 17 ("FIFOIn17/Out17") is a status bit carried through the FIFO, used by the 8x305 to detect read/write protocol phase.
* **DMA controller**: AM2942 programmable address/word-count, bus master (via the arbiter), single-bus-cycle transfers of up to **256 words**, 24-bit address, interrupt at end of transfer.
* Interrupts: **RDiskDmaIntr'** (DMA end) and **RDiskCtlrIntr** (8x305 interrupt), both to the slave 8259A (inputs 2 and 3, [I]).
* Reset: reset-control register (C0h) bit 9 resets DMA+FIFO, bit 8 resets the RDC. Arbiter: `F4h` write = AllowRDCmd (flags the arbiter that the RDC wants the bus), `F2h` HoldIOPCmd, `F8h` AllowPCCmd. Ethernet beats the RDC in arbitration.

## 6. Drive interface (backplane J4 signals; `6085/dove/6085_drive_pinout.txt`)

Signals: DrvSel0-3, Step, DirIn, HeadSel0-3 (HS3 doubles as Reduce Write Current), WriteGate, SeekComplete, Track000, WriteFault, Index, Ready, WrData +/-, RdData +/-, Selected, Reduce-write-current (J1/2 pin). Pinout: 34-pin control cable J1 (even pins: 2 RWC, 4 HS2, 6 WG, 8 SeekComp, 10 TK0, 12 WrFault, 14 HS0, 16 spare, 18 HS1, 20 Index, 22 Ready, 24 Step, 26-32 DS0-3, 34 Direction) and 20-pin data cable J2 (1 Selected, 13/14 WrData+/-, 17/18 RdData+/-); the 6085 rear connector also feeds +12 V/+5 V power [S]. Drive status bits seen by the 8x305: lock detected, not-write-fault, not-track-000, not-stored-index, AM-detected, 0, not-seek-complete, not-ready (A.3).

## 7. IOP programming interface

All registers are 80186 I/O ports, **PCS4 = 200h-27Fh** ("A04-A01" selects; A15-A05 ignored apart from PCS4), 0 wait states (IOP-TR Table 5.10; Table 2.3 page image) [S].

| Port | Write | Read |
|---|---|---|
| 200h | AM2942 control register: write **0006h** (CR2-0 = 011, mode 3) | - |
| 202h | - | CR2-0 (bits 3-1) |
| 204h | - | word counter (two's complement, bits 8-1) |
| 206h | - | current address bits 8-1 (bits 8-1 of AD bus) |
| 208h | **load start address bits 23-9** (data bits 15-1 -> A23-A9) and re-initialize the counters (also reloads A8-1 and the word count) | - |
| 20Ah | load start address bits 8-1 (data bits 8-1; "word address, no shift"; A0 always 0) | - |
| 20Ch | load word count: **two's complement of the number of words, in bits 8-1** (256 words = 0000h, 1 word = 01FEh, 2 words = 01FDh... Table 5.11 prints 00h/FFh/FEh for the 8-bit value << 1) | - |
| 20Eh | enable counters (not used) | - |
| 210h | **DMA command**: bit 0 = direction (1 = memory -> disk, 0 = disk -> memory; default after reset 0) | **DMA status** (reset-on-read except bit 0): b0 Error (sticky until DMA reset), b1 RunSM (1 = transfer in progress; 0 after end), b2 EndOfXfer' (0 = done), b3 FIFOOutOfBound' (0 = FIFO found empty on disk->mem read or full on mem->disk write), b4 FIFOEmpty' (0 = empty), b5 FIFOFull' (0 = full), b6 FIFOOut17, b7 FIFODIR (loop-back of direction bit) |
| 212h | preset FIFOIn17 (for diagnostics) | - |
| 214h | **RDC command register** | **RDC status register** |
| 216h | **Start DMA** (data ignored) | - |

(The 1984 review RD-REV said bit 15 of the 208h write became address bit 0; the 1987 manual corrects this: **data bit 15 = address bit 23, data bit 1 = address bit 9**.)

**RDC command register (214h write)** `s d x x x x c c`: `s` = stop at end of the present sector (read/write/verify), `d` = diagnostic function, `cc`: **00 = go idle, 01 = fetch (get) Disk Command Block, 10 = execute DCB, 11 = store (load) DCB**.
**RDC status register (214h read)** `e d s s x x r r`: `e` error, `d` done/operation complete, `ss`: 01 = FIFO error (not empty at start of DCB load), 10/11 unassigned, `rr` = echo of the command bits.
Normal sequence (IOP-TR Table 5.3): cmd 00/stat 00 idle -> IOP writes 01 -> status 01 (accepted) -> 0100 0001 + **interrupt** when DCB fetched -> IOP writes 10 -> 02 -> 42 + interrupt when execution ends -> IOP writes 11 -> 03 -> 43 + interrupt when DCB stored -> IOP writes 00 -> status 00 (no interrupt). Error recovery (Table 5.4): status `110000xx` (error+done) -> IOP writes 00 -> 00 -> then store DCB (03) to read error info -> 43 -> idle.
Typical operation (IOP-TR 5-2..5-5): (1) program DMA for **34 words** memory->FIFO, (2) command 01, (3) wait for ack/interrupt, (4) program DMA for 256-word data page(s) in the right direction, (5) command 10 (the 8x305 performs one sector per DMA page; multi-sector ops need the IOP to re-arm the DMA each page "in the exact page order designated in the DCB"), (6) after completion command 11 to read status/error back (DCB read-back DMA'd FIFO -> memory with direction bit flipped).
Warnings from the manual: the RDC and IOP must agree at all times what is next in the FIFO; a data page mistaken for a DCB can overwrite the disk.

## 8. Disk Command Block (DCB = 34 words) (IOP-TR Appendix A, Table A.1-A.4, page images verified)

Operations (opcode in DCB word "OPER"): **0 Restore/Recalibrate; 1 Format Tracks (header w, label w, data w); 2 Read Data (verify header, verify label, read data); 3 Write Data (v,v,w); 4 Write Label and Data (v,w,w); 5 Read Label (v,r, data ignored); 6 Read Label and Data (v,r,r); 7 Verify Data (v,v,v); 10 Read Diagnostic (r,r,r - "not yet implemented")** (w = write, v = verify, r = read, n = ignore).
The 8x305 does an *implied seek* to the DCB's cylinder; it keeps "current cylinder" (FFFF = unknown) and compares header cylinder/head/sector.

Scratchpad layout BC-FF (byte offsets in RDC scratchpad; each pair is one FIFO word; the label image bytes are offset by one: EA unused, FF unused) [S]:

| FIFO word | SP bytes | Name | Contents |
|---|---|---|---|
| 0 | BC,BD | DTACRC | CRC/ECC syndrome, word 1 (0000) |
| 1 | BE,BF | - | reserved, always 0 |
| 2 | C0,C1 | SECNT | **-(number of sectors to transfer)** two's complement |
| 3 | C2,C3 | SECPT | (max sector number)+1 per track (= 16) |
| 4 | C4,C5 | MCVRL / HDSPC | microcode revision level (hi) ; (number of heads)+1 per cylinder (lo) |
| 5 | C6,C7 | CTLPDH / CYLPDL | (number of cylinders)+1 per drive |
| 6 | C8,C9 | flag / FSEC | Inv/Non-inv flag (0 = non-inverting hardware; FF = early pre-prototype IOP that inverted data) ; first sector number per track |
| 7 | CA,CB | WICY | **reduce-write-current cylinder** (FFFF = none) |
| 8 | CC,CD | PCCY | **precomp cylinder** |
| 9 | CE,CF | WENDC | sector length for diagnostics: normal = -1 (FF), long diagnostic = -2 |
| 10 | D0,D1 | HDRERT | header error type (0000) |
| 11 | D2,D3 | LBERT | label error type |
| 12 | D4,D5 | DTAERT | data error type |
| 13 | D6,D7 | LSTERT | last error type |
| 14 | D8,D9 | FCURC | current cylinder (FFFF = undefined during a seek) |
| 15 | DA,DB | - | always 1 |
| 16 | DC,DD | CYL | **header image: cylinder** |
| 17 | DE,DF | HD/SEC | header image: head and sector |
| 18 | E0,E1 | RES1 | reserved 1 (0) |
| 19 | E2,E3 | RES2 | reserved 2 (0) |
| 20 | E4,E5 | DvSt/CntSt | drive status / controller status (bit lists below) |
| 21 | E6,E7 | OPER | operation to do (opcode) |
| 22 | E8,E9 | TKF | **-(number of tracks to format)** |
| 23-32 | EB..FE | FID0..FID4, FPLow, FPHi&Flags, FT, bootCL Lo, bootCL Hi | **label image** (10 words) |
| 33 | FF | - | not used |

**Errors** (low byte of header/label/data error type words): high nibble 1 = header, 2 = label, 3 = data error; low nibble 1 = address mark not found, 2 = wrong ID byte, 3 = verify (compare) error, 4 = CRC/ECC error, 5 = both verify and CRC. FIFO protocol errors (high nibble 0): 01 FIFO empty at GetCommandBlock; 03 FIFO not empty at start of read; 04 FIFO full for four revolutions during a read; 05 FIFO empty for N revolutions during a write; 07 FIFO not empty at LoadCommandBlock. Others: **81 sector not found; 82 cylinder number too big during implied seek; 84 current cylinder unknown; 85 write fault; 8A illegal operation; 8B illegal diagnostic operation; 8C protocol sequence error (Execute not preceded by Get); 8D not-ready/seek-complete at start of transfer**.
**Drive status** bits (set = condition false for "Not"): 0 lock detected, 1 not write fault, 2 not track 000, 3 not stored index mark, 4 address mark out (AM detected), 5 always 0, 6 not seek complete, 7 not ready. **Controller status** bits: 0 FIFO full (sync), 1 FIFO empty (sync), 2 FIFO A/B1 same, 3 not SP MA max count, 4 not SP MA bit 3, 5 FIFO empty at read, 6 not BDONE, 7 read data found.
The Off-Line Diagnostics' own status words (DIAG-HB 5-24): op complete, op in progress, drive ready, error detected, disk DMA timeout, illegal operation, write fault, DOB error, protocol violation, FIFO error, illegal cylinder, track 00; sector not found, header CRC error, label AM error, label ID error, label verify error, label CRC error, data AM error, data ID error, data verify error, data CRC error [S].

## 9. Emulation guidance (derived)

1. Model the geometry from EEPROM words 7-11 (heads<<8|spt, cylinders, RWC cyl, precomp cyl) and accept any (cyl, heads, spt) with spt = 16; implement the 28 menu types only as EEPROM presets - the RDC itself is geometry-agnostic (it works from the DCB).
2. Physical size per sector = 16 header+label bytes? no: **header 4 bytes of payload, label 20 bytes, data 512 bytes** per sector; track length 10,416 byte-times. Spin at 3600 rpm (16.67 ms/rev, 1.04 ms/sector) if timing matters; seek and RDY behaviour only needed for the head-retraction and diagnostics tests.
3. Allow cylinder `ncyl` (one past the last logical cylinder) as the "diagnostic cylinder" unless a real SDD page shows otherwise [I].
4. The Pilot-level structures on a formatted disk: PV root page = page 0, bad page table = page 1 (128 entries), SDD page = page 14, volume name "RD0"; Table 4-1 page numbers define the logical-volume split; in 6085-2 (Pilot 150) labels are not checked.
5. For the Fuji Xerox list: **no information** in any document available (only the menu item "Set FUJI Xerox Rigid Disks" appears, DIAG-HB 4-70, 5-58).

## 10. Addendum: Fuji Xerox list search (second pass)
A full-text search of all converted documents (6085, globalView, viewpoint) for the Fuji names (FX 26MB MR533, FX 51MB MR535, FX 26MB M2225D, FX 51MB M2227D, FX 86MB M2243T, FX 54MB MK134FA, FX 54MB MR335, FX 86MB MR548) and for "FX 26/51/54/86" finds **no match**. The Fuji list, and geometry for US/RX Mods 5-6 and 80MB Mods 2-4, is not in bitsavers `6085/`, `globalView/` or `viewpoint/`; it must come from the diagnostics software itself or vendor data sheets. Note that the US/RX menu already contains MR322/MR535/M2243AS/MK56FB (vendor names Rodime-Miniscribe-style "MR" series, Micropolis, Toshiba), so the Fuji list probably reuses some of the same mechanisms [I].

## 11. Complete drive table (from the System Configuration Utility itself)

Read back from Offline Diagnostics 2.0.2's EEPROM hex display after selecting each type (Dunnock session, Dec 2026) [O]. All types use 16 sectors/track and no reduced-write-current cylinder (word 9 = FFFF). This supersedes the inferred head counts above.

| Key | Utility label | Cylinders | Heads | Precomp | Code | Formatted MB |
|---|---|---|---|---|---|---|
| st212 | 10MB Mod 1 - ST212 | 306 | 4 | 0x0080 | 0x0001 | 10.0 |
| st213 | 10MB Mod 2 - ST213 | 613 | 2 | 0x012c | 0x0009 | 10.0 |
| tm703 | 20MB Mod 1 - TM703 | 384 | 5 | 0x0154 | 0x0002 | 15.7 |
| tm702 | 20MB Mod 2 - TM702 | 480 | 4 | 0x012c | 0x0003 | 15.7 |
| st4026 | 20MB Mod 2 - ST4026 | 480 | 4 | 0x012c | 0x0004 | 15.7 |
| q530 | 20MB Mod 3 - Q530 | 320 | 6 | 0x0100 | 0x0006 | 15.7 |
| st225 | 20MB Mod 4 - ST225 | 480 | 4 | 0x012c | 0x000a | 15.7 |
| mr322 | 20MB Mod 5 - MR322 | 615 | 4 | 0x7fff | 0x001c | 20.2 |
| d3126 | 20MB Mod 6 - D3126 | 615 | 4 | 0x0100 | 0x001d | 20.2 |
| t20-tm703 | T20MB Mod A - TM703 | 492 | 5 | 0x0154 | 0x000f | 20.2 |
| t20-tm702 | T20MB Mod B - TM702 | 615 | 4 | 0x012c | 0x0010 | 20.2 |
| t20-st4026 | T20MB Mod B - ST4026 | 615 | 4 | 0x012c | 0x0011 | 20.2 |
| t20-q530 | T20MB Mod C - Q530 | 410 | 6 | 0x0100 | 0x0012 | 20.2 |
| t20-st225 | T20MB Mod D - ST225 | 615 | 4 | 0x012c | 0x0013 | 20.2 |
| q540 | 40MB Mod 1 - Q540 | 480 | 8 | 0x0100 | 0x0005 | 31.5 |
| m1303 | 40MB Mod 2 - M1303 | 768 | 5 | 0x0190 | 0x0007 | 31.5 |
| st4051 | 40MB Mod 3 - ST4051 | 768 | 5 | 0x7fff | 0x000b | 31.5 |
| st251 | 40MB Mod 4 - ST251 | 640 | 6 | 0x7fff | 0x000c | 31.5 |
| mr535 | 40MB Mod 5 - MR535 | 971 | 5 | 0x0000 | 0x001e | 39.8 |
| d5146h | 40MB Mod 6 - D5146H | 615 | 8 | 0x0000 | 0x001f | 40.3 |
| t40-st4051 | T40MB Mod C - ST4051 | 977 | 5 | 0x7fff | 0x0014 | 40.0 |
| t40-st251 | T40MB Mod D - ST251 | 815 | 6 | 0x7fff | 0x0015 | 40.1 |
| m1325 | 80MB Mod 1 - M1325 | 960 | 8 | 0x7fff | 0x0008 | 62.9 |
| st4096 | 80MB Mod 2 - ST4096 | 853 | 9 | 0x7fff | 0x000e | 62.9 |
| m2243as | 80MB Mod 3 - M2243AS | 698 | 11 | 0x7fff | 0x0020 | 62.9 |
| mk56fb | 80MB Mod 4 - MK56FB | 768 | 10 | 0x7fff | 0x0021 | 62.9 |
| 355-100 | 100MB Mod 1 - 355-100 | 1072 | 9 | 0x7fff | 0x0025 | 79.0 |
| xt2190 | 190MB Mod 1 - XT2190 | 1224 | 15 | 0x7fff | 0x0026 | 150.4 |
| fx-mr533 | FX 26MB - MR533 | 820 | 3 | 0x0000 | 0x0016 | 20.2 |
| fx-mr535 | FX 51MB - MR535 | 971 | 5 | 0x0000 | 0x0017 | 39.8 |
| fx-m2225d | FX 26MB - M2225D | 615 | 4 | 0x7fff | 0x0018 | 20.2 |
| fx-m2227d | FX 51MB - M2227D | 615 | 8 | 0x7fff | 0x0019 | 40.3 |
| fx-m2243t | FX 86MB - M2243T | 1185 | 7 | 0x0240 | 0x001a | 68.0 |
| fx-mk134fa | FX 54MB - MK134FA | 733 | 7 | 0x0200 | 0x0022 | 42.0 |
| fx-mr335 | FX 54MB - MR335 | 743 | 7 | 0x7fff | 0x0023 | 42.6 |
| fx-mr548 | FX 86MB - MR548 | 1185 | 7 | 0x7fff | 0x0024 | 68.0 |


## 12. Self-describing disk page as written by the formatter (measured)

Offline Diagnostics 2.0.2, Format Rigid Disk, one pass, page 14 (zero label):

| Type | w0 seal | w1 | w2 | w3 sectors | w4 heads | w5 cylinders | w6 RWC | w7 precomp | w8 | w9 | w10 | w254/w255 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ST212 | 6596 | 0001 | 0108 | 0010 | 0004 | 0132 | FFFF | 0080 | 0000 | 0E10 | 8000 | 2F83 / D07C |
| TM703 | 6596 | 0001 | 010B | 0010 | 0005 | 0180 | FFFF | 0154 | 0000 | 0E10 | 8000 | 6984 / 967B |
| ST213 | 6596 | 0001 | 0134 | 0010 | 0002 | 0265 | FFFF | 012C | 0283 | 0E10 | 8000 | 4449 / BBB6 |

w254 is the XNS checksum of words 0-253 and w255 its complement.  w2 and w8
don't follow from the drive parameters; 0283 also appears as buffer residue
in the 8010 formatter's root page, so w8 is probably residue.  Dunnock writes
the measured values for these three types and the ST212's w2/w8 for the
others; the boot ROM accepts the page (no MP 0211).
