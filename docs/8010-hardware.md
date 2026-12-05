# Xerox 8010 "Dandelion" hardware notes for emulation

Compiled from the bitsavers `pdf/xerox/8010_dandelion/` and `pdf/xerox/star/` trees, plus the Xerox IOP/CP sources that ship inside the Darkstar repository, and checked against Dunnock's `src/machine/dandelion/`. Companion files: [8010-inventory.md](8010-inventory.md) (item-by-item table with Dunnock status), [8010-darkstar-gaps.md](8010-darkstar-gaps.md) (what Darkstar leaves out), [sources.md](sources.md) (document list).

Every fact carries a tag: **[S]** stated in a document (citation given), **[I]** inferred by me (reasoning given), **[O]** observed in a file I decoded or listed. "Dunnock:" notes say how the emulator in this repository compares.

## 0. Citation key

Base URL for bitsavers files: `https://www.mirrorservice.org/sites/www.bitsavers.org/pdf/xerox/`. Page numbers are the *printed* page labels of the document unless "pdf p." is given. Most of the Dandelion memos are image-only scans (no text layer, `tesseract` not installed); I read them by rendering the pages and viewing them, or with an offline OCR pass (RapidOCR) whose output I cross-checked by eye. Documents I could only list are marked in `sources.md`.

| Short | Document | Path under `8010_dandelion/` (or `star/`) |
|---|---|---|
| **HWREF** | Dandelion Hardware Manual (Rev 2.2, 100 pdf pages; printed page = pdf page - 3) | `DandelionHardwareRefRev2.2.pdf` |
| **OVER** | "Dandelion - Function and Performance", B. Belleville, 10 Aug 1979 | `DandelionOverviewAug79.pdf` |
| **MEM** | "Dandelion Memory System", R. Crane, 8 Oct 1979 | `Dandelion_MemSys_Oct79.pdf` |
| **DISP** | "Dandelion Display", R. Crane, 13 Feb 1980 | `Dandelion_Display_Feb80.pdf` |
| **CLK** | "Dandelion Clocks", R. Crane, 12 Feb 1980 | `Dandelion_Clocks_Feb80.pdf` |
| **CPE** | "Extended Dandelion CP - Description", A. West, CSL Notebook 3 Feb 1983 | `Dandelion_CP-E_Feb83.pdf` |
| **BOOT** | "Dandelion Booting" slides, 24-25 Apr 1983 | `Dandelion_Booting_Apr83.pdf` |
| **MPC** | Dandelion MP Codes database, 26 Mar 1985 (216 pp, text layer) | `Dandelion_MPCodes_Mar85.pdf` |
| **HW88** | Xerox 8010 Information System Hardware Reference 610E12460, Jun 1988 (VP 2.0) | `610E12460_Xerox_8010_Information_System_Hardware_Reference_Jun88.pdf` |
| **PSVC** | 8000 Processor Service Manual 600P84227 Rev A, Nov 1984 (to p. 6-73) | `service/600P84227_...pdf` |
| **DSVC** | 8000 Series Display/Keyboard Service Manual 600P84229 Rev B, Dec 1984 | `service/600P84229_...pdf` |
| **DKSVC** | 29MB Disk Console Service Manual 600P84228, Nov 1984 | `service/600P84228_...pdf` |
| **ESVC** | Ethernet Service Manual 600P84230, Nov 1984 | `service/600P84230_...pdf` |
| **MPANEL** | Maintenance Panel schematic (5 pp) | `schematic/Maintenance_Panel.pdf` |
| **SCH-IOP / CP / HSIO / OPT / MCC / MSC** | Xerox schematics 156P11446B (IOP), 156P11442B and 156P11673A (CP), 156P11448B (HSIO), 156P12028A (OPT), 156P11217B (MCC), 156P11186B (MSC), plus -X variants 156P11940A (MCC-X), 156P12068A (MSC-X) | `schematic/*.pdf` (sheet numbers cited) |
| **SYSDEFS / BOOTDEFS / ALTBOOT / SAX / DDLION** | Xerox source in the Darkstar tree: `D/IOP/Source/SysDefs.asm,v`, `BootDefs.asm,v`, `AltBoot.asm,v`, `D/CP/Source/SAx000Initial.mc,v`, `DiskDlionA.mc,v` | `darkstar-main/` |
| **DSK** | Darkstar v1.1.9.0 `D/readme.txt`, `D/Notes/{IOP,Ethernet}.txt` and source | `darkstar-main/` |
| **OSD** | Xerox Office Systems Technology, Jan 1984 (OSD-R8203A, 286 pp) | `OSD-R8203A_...pdf` |
| **STAR** | Star-1 Functional Specification rev 5.3 | `star/STAR_Release_1_Product_Software_Functional_Specification_Ver_5.3_198115.pdf` |

---

## 1. System architecture

### 1.1 The machine in one paragraph
An 8010 is two processors sharing one backplane: the **CP** (central processor: AM2901 bit-slice, 16-bit, 4K x 48-bit writable control store, round-robin "task" scheduling that runs device microcode in pre-allocated 3-cycle "clicks") and the **IOP** (Intel 8085A with 8 KB PROM + 16 KB RAM) which runs the slow devices, boots the CP and reads/writes its control store. Only the CP can touch main memory; the IOP sees the CP as another I/O device on an 8-bit port. [S] HWREF 1.0 pp. 1-4, OVER 5.

### 1.2 Boards and backplane (6 slots)
[S] HWREF pp. 95-97 (pdf 98-100); PSVC PL4.2 (Table 4-1/4-2, "Slot No." column); SCH-* title blocks.

| Slot | Board | Part nos (service) | What it holds |
|---|---|---|---|
| 1 | **IOP** | 140526500 (various: 140524742/-43/-45/-46/-47 by tag level) | 8085A, PROMs, RAM, FDC, DMA, keyboard/mouse/TOD/MP interface, printer UART, CP-IOP port, host-address PROM, Alto PPI. Front connectors: floppy, keyboard, character printer, Alto umbilical, maintenance panel. |
| 2 | **OPT** (Options) | 140524701 / 140525181 / 140527740 (Tag 26, LSEP changes) | Ethernet controller (+ transceiver connector), LSEP printer controller, RS232C/RS366 communications (Z80A-SIO/2 + 8085 interface), spares. |
| 3 | **CP** | 140524713 (Tag 4), 140526730 (Tag 25, extended virtual memory), 140506291 CPE-FP (XSIS) | 4 x AM2901, 4K x 48 control store, tasking PROMs, IB, stack, kernel. |
| 4 | **HSIO** (High Speed I/O) | 140524757 (Tag 21); HSIO-L for Trident | 51.04 MHz clocks, display controller, Shugart (SA1000/SA4000) disk controller. The large-disk variant (HSIO-L / HSIO-LD) drives Trident disks. |
| 5 | **MCC** (Memory Control Card) | 140524731 (MCC), 140525750 (MCC-X), 140526310/311 (MCC-X51/X52), 140501070 (MCC-P2, XSIS) | Memory control, ECC, map, **low 64 KW bank (shared with display)**. |
| 6 | **MSC** (Memory Storage Card) | 140524721 (MSC), MSC-X51..54 (140527190-193) | 8 banks of RAM (128 KW with 16K chips, 512 KW with 64K chips). |

Other facts: cards measure 11 x 14 in. [S] HWREF p. 6. Two 100-pin AMP #530826-3 connectors per card (rear pins 1-100 / 101-200), 166/140/141/155/66 signal lines for IOP/Options/CP/HSIO/MCC (170 max per card). Power on the backplane: +5 V (pins 50,51,150,151), +12 V, -5 V, -12 V, GND at 10,20,30,... [S] HWREF pp. 95-97. Clocks (ppCLK, RAS, CAS, LRAS, LCAS) are terminated on the IOP and Storage cards. [S] HWREF p. 95.
Each processor cabinet: 12 x 25 x 28 in wheeled cabinet; floppy drive, 10 MB rigid disk inside (SA1004) or a separate "29MB disk console" (SA4008) or 42 MB (Q2040) inside. [S] OSD p. 261, PSVC ch. 3, HW88 p. 2-1. Maintenance panel (4-digit 7-segment, two buttons) sits under the front cover next to the rocker power switch. [S] HWREF p. 6, OVER 1.

The backplane signal list (HWREF pp. 96-97 "Dandelion Backplane Signals", 8010_BackplaneSignals.pdf) gives the CP bus names Dunnock's `cp.rs` uses: `DevCtl<-`, `DevOData<-`, `<-DevStatus`, `<-DevIData`, `ClrDevReq`, `DevStrobe`, `IODisp`, `Wait`, and per-device pairs: `IOPOData+/IOPCtl+`, `KOData+/KCtl+`, `EOData+/EICtl+`, `DCtlFifo+/DCtl+`, `DBorder+`, `EWrite'/EOCtl+`, `KCmd+`, `IOOutSp4+`, `POData+/PCtl+`, `EIData/EStatus`, `+KIData/+KStatus`, `KWrite'/+KTest`, `+IOPIData/+IOPStatus`, `+IOInSp2/PrReq'`, `CSParErr`, `EndLine'`, `YIODisp.0/.1`. [S] HWREF p. 99 (pdf). `PCtl`/`POData`/`PrReq` are the Option-card (LSEP/MagTape) port, `KCmd` the Trident command port. [I]

### 1.3 Clock tree
One 51.04 MHz crystal on the HSIO board; everything is derived synchronously. [S] CLK p. 1, DISP p. 8.

| Quantity | Value | Source |
|---|---|---|
| Bit (video) clock | 51.04 MHz = 19.59 ns | DISP p. 8; HWREF 1.0 |
| CP **cycle** | 137.14 ns (= 7 bit times) | CLK 1; DISP 8 |
| **Click** = 3 cycles | 411.4 ns | CLK 1; HWREF p. 1 |
| **Round** = 5 clicks (standard) | 2.057 us | DISP 8 |
| Horizontal line = 14 rounds = 70 clicks = 210 cycles = 1470 bit times | 28.8 us | CLK 1; DISP 8 |
| Frame | 897 lines, 448.5 lines/field, 38.7 frames/s (77.4 fields/s) | DISP p. 1, 4 |
| Ethernet bit clock | 20 MHz crystal on the OPT board | HWREF p. 5 |
| IOP clock | "Motorola Clock 6.00 MHz" (8085A: 3 MHz internal) | SCH-IOP sheet 21 (clock generator) [I for the /2] |
| IOP baud-rate oscillator | 1.8432 MHz | SCH-IOP sheet 22 (printer interface) |
| Floppy data separator | 16 MHz clock ("Motorola Clock 16.000 MHz"), divided to 8 and 2 MHz | SCH-IOP sheets 8, 10-12 |
| SA1000 data clock | 4.27 MHz (234 ns/bit = 51 MHz / 12); SA4000 7.14 MHz; Trident 9.6 MHz | HWREF p. 4 |

Dunnock: `CP_CYCLE_NS = 137`, display line 28.8 us, frame-sync loss 52.91 ms (one frame). The IOP is stepped at 4 CP cycles per 8085 T-state (548 ns), which is the same truncation Darkstar uses (`2.43 * 2.0` cast to int); a 3 MHz 8085 would be 2.43 CP cycles per T-state. [I] see 8010-darkstar-gaps item 55.

---

## 2. Central processor (CP)

[S] HWREF ch. 2 (pdf pp. 6-47), SCH-CP block diagram sheets 0.4/0.5, OVER 4.

* **Datapath**: four AM2901s (16 bit) + 25S10 barrel rotator (rotate 0/4/8/12 on the Y bus), 256-word U register file ("auxiliary register file of 256 words"), 16 RH (high byte, 4-bit) registers, 3-byte Mesa instruction buffer (IB), 16 (14 usable) word stack in U via `stackP`, `pc16`, `Mint` flop, 8 Link registers, TPC/TC RAMs (8 x 12-bit + condition bits). [S] HWREF 2.3.1-2.3.6, OVER 4 ("stack is limited to a maximum of 14 words").
* **Control store**: 4K x 48, readable/writable from the IOP; parity checked on each read (sets a trap register; Kernel task runs on CSParityError). [S] OVER 4, HWREF 2.5.6.6 p. 39. Microinstruction fields: rA,rB / aS,aF,aD / ep,Cin,EnableSU,mem,fS / fY,INIA[0:3] / fX,INIA[4:7] / fZ,INIA[8:11]; the 12-bit next-instruction address is in every word. [S] HWREF pp. 40 (CS byte table), SYSDEFS (CSa..CSf).
* **Timing limits** (HWREF 2.3.8) on X-bus operations over partial ALU bits - not emulated by either Darkstar or Dunnock (naive full-width result). [S] DSK `CentralProcessor.cs:244-257`.
* **Memory protocol**: `MAR<-`/`MapRef` in cycle 1, `MDR<-` cycle 2, `<-MD` cycle 3; 411 ns access (39 Mbit/s). [S] HWREF p. 1, MEM p. 4.
* **Page-cross**, `IBDisp`, `MESA_INT`, error traps (`Memory`, `StackPointer`, `CSParity`, IB-refill traps) per HWREF 2.5.5. Dunnock implements MemoryError/Stack/IbEmpty (`cp.rs ErrTrap`); no CSParity. [I]

### 2.1 Tasks and click allocation  [S] HWREF 2.5.6.1-2.5.6.3, pp. 35-37

| Task | Use |
|---|---|
| 0 | Emulator (Mesa/Interlisp/Smalltalk). No fixed click. |
| 1 | Display **or** LSEP **or** MagTape (only one of the three at a time; pin-OR'ed wakeups) |
| 2 | Ethernet |
| 3 | Refresh (auxiliary): used when the display is off or by LSEP/MagTape option boards |
| 4 | Rigid disk (SA4000/SA1000 **or** Trident, never both) |
| 5 | IOP |
| 6 | IOP control-store read/write address register (no device; IOP uses it as an address register through the TPC array) |
| 7 | Kernel (breakpoints, CP-IOP communication while booting, refresh while writing control store) |

Standard round (HSIO with Shugart disk): clicks 0..4 = Ethernet, SAx000 disk, IOP, Ethernet, Display-LSEP-MagTape **or** Refresh. Extended 10-click round (HSIO-LD for Trident): 0-0 Ether, 0-1 Trident, 0-2 IOP, 0-3 Ether, 0-4 Disp/Refresh, 1-0 Ether, 1-1 Trident, 1-2 IOP, 1-3 Trident, 1-4 Disp/Refresh. Click 4 is special because display memory references there can never abort. Bandwidth table (HWREF p. 36): Ethernet 10 Mbit/s used of 15.6 allocated (11.7 with Trident), SA4000 7.14 of 7.8, SA1000 4.27, Trident 9.6 of 11.7, Display microcode 1.1, IOP 2.0, LSEP 3.7 + refresh 1.1; emulator keeps 60% with Ethernet+SA1000+IOP active.
Dunnock: standard round only (`task_switch`, `cp.rs:578`); no extended round, so Trident could not be added without a second round pattern. [I]

### 2.2 Display-bank interference ("Wait")  [S] HWREF 2.5.6.5 p. 39, MEM p. 3
When any task references the low 64 KW bank while the display is reading it, the click is suspended (Wait). Emulator maximum bandwidth falls 47% (38.9 to 18.3 Mbit/s) while the display is on. Not modelled by Darkstar or Dunnock [I: verified by grep for lockout/Disp-Proc] - affects timing only, but real microcode (MP 0323 RTC test) is timing-calibrated.

### 2.3 Kernel task and CP-IOP interface  [S] HWREF 2.5.6.6-2.5.6.7 pp. 39-40
Kernel (task 7) runs if there is a CSParityError, `IOPWait` is true, or `EnterKernel` (fY) executes in c1; stays until `ExitKernel`. IOP signals: `SwTAddr` (Nt, NIAX := IOPTPCHigh/IOPData), `IOPWait`, `WrTPCHigh`, `WrTPCLow`, `CSWE[n]'` (write control-store byte), `ReadCSEn'`, `ReadCS[n]`. Control-store byte index (read/write): a: rA,rB; b: aS,aF,aD; c: ep,Cin,EnableSU,mem,fS; d: fY,INIA[0:3]; e: fX,INIA[4:7]; f: fZ,INIA[8:11]; 6: TC,TPC[0:3]; 7: TPC[4:11]; data are written inverted. IOP ports `$F8-$FF` ([S] SYSDEFS; DSK Notes/IOP.txt). To write TPC[n] the IOP sets Nt=6/7, which makes the Switch PROM hold a continuous task switch; the Kernel then refreshes memory.
Dunnock: all of this exists (`IopChannel`, `iop_port_write` 0xF8-0xFF). `EnterKernel` is not decoded (Darkstar throws). [I]

### 2.4 IOP port registers  [S] SYSDEFS; DSK Notes/IOP.txt (from IOP schematic pp. 15-17)
CPControl (IOP write 0xEC): bit7 IOPWait', bit6 SwTAddr', bit5 IOPAttn, bit4 CPDmaMode, bit3 CPDmaIn (inverted logic as in SYSDEFS: CPWait=0x40, CPEnable=0xC0). CPStatus (IOP read 0xEC): 0x01 CPDmaComplete', 0x02 CPOutIntReq', 0x04 CPInIntReq', 0x08/0x10/0x20 echo CPDmaIn/DmaMode/IOPAttn, 0x40 EmuWake, 0x80 CPAttn'. 0xEB = CP data in/out; 0xEE write clears CP DMA complete. CP side: `IOPCtl<-` = WakeMode.1/.0, CPAttn, EmuWake; `<-IOPStatus` = IOPReq, WakeMode', CPAttn', EmuWake', IOPAttn; wake modes 00 off, 01 input, 10 output, 11 always. All implemented in Dunnock (`cp.rs` 666-834).

### 2.5 Extended CP ("CPE", 16K control store)  [S] CPE pp. 1-4
A drop-in replacement CP board by A. West / B. Garner (CSL, Cedar project): 16K words of control store (4K-bank granularity, Inmos IMS1420 4K x 4 RAMs), optional **DES** hardware (AmZ8068) with extra microinstructions, and a planned parallel port. Selected by one **Bank register** loaded by a microinstruction (`Bank<-`); only the emulator uses it - all I/O microcode must be in bank 0 (the hardware forces bank 0 when an I/O task is scheduled); trap/fault handlers must be replicated in each bank. The IOP cannot load the bank register: the Kernel (bank 0) loads it, then the IOP writes control store through task 6's TPC. It runs all standard microcode unchanged. PSVC Tag 25 (CP PWA 140526730) is "required to support Extended Virtual Memory"; Tag 27 gives XSIS a "CPE-FP" board with a **parallel port** (2 x 37-pin connectors, harness W20, `156P12560_1109_CPE-FP.pdf`). Darkstar tree has `ExtraBanksKernel.mc`, `MultiBankStartMesa.mc`, `MoonCSBankTest.mc`, `LoadExtraBanks.asm`, `MoonBankConf.asm`. [S]
Dunnock: `system.control_store = 4|8|12|16` fits 1-4 banks. `Bank_` is **fY-Norm 0D** (the standard CP's ClrIOPRq), not fZ 04 as the hardware manual says (CSL `BankSwitching.doc`, HGM 19-Feb-84, mesa-archive `AMesa/14.0/DLionMicrocodeTools`). It loads a **4-bit** bank register from Ybus with one extra pipeline stage (a `Bank_` in c1 leaves c2 and c3 in the old bank; the doc's idiom is `Bank_ n` in c1 and `GOTOABS[LandingSpot]` in c3). In Dunnock only the emulator and the Kernel load it (the I/O tasks' ClrIOPRqs must not) [I]; the emulator (task 0) and task 6 (the IOP's control-store port, F8-FD) use it, the I/O tasks and the Kernel run from bank 0; reset clears it; traps don't (`cp.rs` `cs_addr`, tests `bank_register_selects_the_emulators_control_store`, `standard_cp_ignores_bank`). Missing: DES, parallel port; no multi-bank microcode was available to run end to end. [I]

---

## 3. Main memory

[S] MEM, HWREF ch. 3 (pp. 48-57), SCH-MCC/MSC, PSVC Tables 4-1/4-2.

* 16-bit words + 6 check bits = 22-bit words (SEC-DED); MK4116-2 (16K x 1) or 64K x 1 chips; cycle 411 ns for the CP port, 293 ns (full) / 215 ns (page mode) for the display port. [S] MEM pp. 1-3, DISP p. 12.
* **MCC** (control card): holds the **low 64K-word bank** (88 chips = 4 banks x 22) plus ECC, map logic, refresh counter (7 bit); 256K with 64K chips = **MCC-X**. **MSC**: 8 banks of 22 RAMs: 128K words (16K chips) or 512K words (64K chips, "MSC-X"). [S] MEM p. 2; SCH-MSC sheets 4-11; HWREF p. 48.
* Standard sizes (words): MCC 64K only = 64K; MCC 64K + MSC 128K = 192K; MCC-X 256K = 256K; MCC-X + MSC 128K = 384K; MCC-X + MSC-X 512K = 768K. Real address 20 bits (max 1,048,576 words). [S] HWREF p. 48. PSVC Tables 4-1/4-2 list shipping part sets: T84 (384 KB bytes = 192 KW) MCC+MSC; T85 512 KB (256 KW); G55-G58 = 768 KB / 1024 KB / 1280 KB / 1536 KB (= 384 / 512 / 640 / 768 KW) with MCC-X51..X52 + MSC-X51..X54; XSIS "1108" with MCC-P2 (Tag 28) reaches **3584 KB (= 1792 KW)**. HW88 p. 2-2: "minimum of 512 kilobytes ... additional increments of 256 kilobytes".
* Virtual memory: the **Map** (a linear array in real memory, "65K-80K" in the original 18-bit design) is indexed with `MapRef` (YH,,Y shifted so the high 14 bits of the virtual page number index the map); 22-bit virtual (MCC, map 16K words) or 24-bit virtual (MCC-X, 64K words). [S] MEM p. 1, HWREF p. 3.
* **Registers** [S] MEM p. 4: `MAR<-` (18-bit physical in memo; 20 bits later), `MDR<-` (cycle 2), `<-MD` (cycle 3), `MapRef`, `Refresh` (RAS-only cycle; not during cycle 2/3 or when the display uses the low bank), `MCtl<-` (bit 4 EnClr error log + Pt0-2 task, bits 8-13 A-F invert check bits, bit 15 inhibit correction), `<-MStatus` (bits 0-5 syndrome A-F, 6 single error, 7 double error, 8-15 per-task double-error log T0-T7). Dunnock models bits 7 and 8-15 and the invert-check-bit test hack; it never reports single errors or syndrome. [I]
* Single-bit errors are corrected silently; double-bit errors in the emulator trap, in I/O tasks they are only logged. The display reads uncorrected data. [S] MEM p. 3, HWREF p. 48.
* IOP and DMA can't use the display bank while the display is running. [S] OVER 3.

Dunnock: `memory.rs` `Memory` 128..1792 KW in 128 KW steps (words as u16 plus a per-word "perturbation" for ECC tests); above 1 MW, `MAR<-` takes a 21st real-address bit from RH (MCC-P2). Real MCC/MSC combos 64 KW and 192 KW are not selectable. [I]

---

## 4. Display

[S] DISP (all), HWREF ch. 4, OVER 3, STAR p. 7-8, HW88 p. 2-2.

* 17" raster monitor, P40 white phosphor (long persistence, as in Altos), landscape; screen 10 x 12.8 in (HW88: 80 dpi; STAR/OSD: 72 dpi). Monitors by Ball Brothers or Philips ("Large Format Display", later "Non-Glare LFD"). [S] OVER 3, DSVC 3-4 ff. (monitor ID Ball Bros/Philips; adjustment pots), HW88 2-2.
* Active image 1024 x 798 per the display memo (DISP p. 1, "using 51,072 words"), 808/809 lines quoted by OVER/STAR/OSD (the extra lines are cursor/border lines [I]); border 32 lines top and bottom (16 per field) and 32 bits on each side; total 897 lines x 1088 bits; 38.7 frames/s; interlaced (even/odd field, 448.5 lines per field). Per line: 32 border + 1024 picture + 32 border + 382 blanking bit-times = 1470; hsync 8 bits after blanking start, 8 bits before it ends. Per field: 16 top border + 399 picture + 16 bottom border + 17-18 blanking lines. [S] DISP pp. 1, 4, 6.
* Bitmap lives in the **low 64 KW bank**, 64 words per scan line (line number is the high 10 address bits). Three CP registers: **DCtl** (7 bits: On, Blank, Picture, Invert, Odd, Vertical sync, ClearCtlFifo'), **DCtlFifo** (16-entry FIFO of {last word[6], line number[10]} line segments - allows scrolling/cursor windows), **DBorder** (two 8-bit pattern bytes: low byte on lines 4n and 4n+1, high on 4n+2, 4n+3). Display microcode wakes once per horizontal line (28.8 us) when On=1. Cursor is a 16 x 16 window composed by microcode. [S] DISP pp. 2-5.
* Hardware: output machine = PROM state machine of 210 states; 16-word data FIFO (4 x 74S225); read machine; 14 rounds/line; display accesses = 64 per line (24 full + 40 page mode). [S] DISP pp. 6-12.
* Display on/off: when off, the low bank has full speed; screen can be all white/black/border. [S] OVER 4.

Dunnock: `display.rs` - DCtl/DCtlFifo/DBorder, 68 words/line (64 + 2 border words each side), 1088 x 860 framebuffer, odd/even field phase measurement (copied from Darkstar), lost-sync blanking. Cursor and scrolling work through the FIFO. Missing: display-bank Wait (section 2.2), real monitor timing/phosphor beyond the frontend's optional slow phosphor. Note the framebuffer height 860 vs 862 visible lines [I].

---

## 5. IOP (Intel 8085A subsystem)

[S] HWREF p. 4 + IOP block diagrams p. 93-94; SCH-IOP sheets 0.4-32; SYSDEFS; DSK Notes/IOP.txt.

### 5.1 Memory map  [S] SYSDEFS (`EndOfProm8K`=1FFF, `StartOfRAM`=2000, `EndOfRAM16K`=5FFF), DSK Notes
`0000-1FFF` PROM (4 x 2716, U129-U132, 2 KB each); `2000-5FFF` RAM (16 KB, 2114 SRAM; banks "4K RAM memory banks 0-15" on schematic sheets 3, 4, 23, 24); `8000-80FF` memory-mapped I/O = the same 256 I/O ports at 8000+port [S: DSK `IOPMemoryBus.cs`; SYSDEFS]; `80B0-80BF` host-address PROM (16 nibbles: 48-bit Ethernet address + checksum, F93427 PROM; the 48-bit address is also the processor ID used for licensing); everything else unmapped. Reset vector `0000: JP 1803` in the 3.0/3.1 sets (`JP 0600` in 2.4) [O: disassembly in the zip and the Dunnock ROM files]; the RST links live at `1800` (PreBoot link, RST0-7, TRAP, RST5.5/6.5/7.5, in 3-byte `JP` slots) and the interrupt handlers are reached through RAM vectors `GoToBurdockCPIntr 2003H` (RST5.5), `GoToRS232CIntr 2006H` (RST6.5), `GoToFloppyIntr 2009H` (RST7.5), `GoToIOPBreakTrap 200CH` (RST2). [S] BOOTDEFS.
PROM sets (part numbers for U129/U130/U131/U132): level 2.4 = 537P02563/02564/02565/02278; level 3.0 = 537P03029/03030/03031/03032; level **3.1** = 537P03029/03030/**03700**/03032 [S] PSVC Table 3-1 and `8010_Domino_IOProms.zip/firmware.txt`. The zip also holds `1109_80mb_129..132.bin` (identical to 3.1 for U129/U132, 4 bytes different in U130 and 5 in U131 [O: `cmp`]) and two 8 KB images `85331.8090.bin`, `85581.8090.bin` with disassemblies (`25xx.dsm.txt` = 2.4, `30xx.dsm.txt` = 3.0/3.1, `85331.dsm.txt`) [O]. The PROM contains PreBoot diagnostics, IOP boot code, the "Phase 0" CP boot file, interrupt links, and a version/ID byte at `003F` (`EPromVersionLoc`; the 3.1 images carry 0x10 there [O]). [S] BOOT p. 4; BOOTDEFS.

### 5.2 I/O ports  [S] SYSDEFS unless marked
| Port | R/W | Function |
|---|---|---|
| 80-83 | RW | AltoPPI (8255A) A,B,C,control - Alto umbilical; Domino mode bytes `0BCH` (A mode 1 in, B mode 1 out), `099H` (mode 0) |
| 84 | W/R | FDC command / status (WD1797) |
| 85, 86, 87 | RW | FDC track, sector, data |
| 88 | RW | Printer (8251A) data |
| 89 | W/R | Printer command / status (reads 88/89 repeat at 8A/8B) |
| 8C-8E | RW | i8253 counters 0-2 (misc timer: counter 1 = keyboard bell frequency, others baud/time) |
| 8F | W | i8253 mode |
| 90 | RW | LSEP UART data |
| 91 | RW | LSEP UART command/status |
| 94 | RW | LSEP timer counter 0 (baud-rate generator); 95 = SIO baud counter, 96 = time counter, 97 = LSEP timer mode / baud generator control (DSK) |
| 98-9B | RW | Z80A-SIO: RxData (ch A data), TxData (ch B data), RxCont (A control), TxCont (B control) |
| 9C | RW | RS366 register (command bits: SIOLpEn 80, LocalTim 40, CallReq 20, DigPr 10; status: TimeUp 80, DSRdy 40, Ring 20, DLO 10, PND 8, COS 4, ACR 2, PWI 1) |
| A0-A7 | W | i8257 DMA channels 0-3 address/count (ch0 floppy, ch1 CP port, ch2 DMA test, ch3 unused) |
| A8 | W/R | DMA mode (TC-stop 40H, extended write 20H) / status |
| B0-BF | R | Host address PROM (also at 80B0) |
| D0 | RW | DMA test register |
| E0 | R? | Keyset |
| E8 | W/R | FDC external state / status (`DisableFDC = 80H` written at start of every program) |
| E9 | W | MiscClocks1: ClrMPanel 40, IncMPanel 20, TODRead 10, TODSetA 08 / B 04 / C 02 / D 01 (all clock-by-falling-edge) |
| E9 | R | Interrupt request (active low): 80 Floppy, 40 Keyboard, 20 Printer Tx, 10 Printer Rx, 08 misc timer (`MiscTimerReqMask`; schematic: "Miscellaneous Interrupt", CPAttn from timer), 04 RS232C, 02 LSEP UART **Rx**, 01 LSEP UART **Tx** per SYSDEFS masks (`LSEPRxReqMask 2`, `LSEPTxReqMask 1`); Darkstar's Notes/IOP.txt lists the two LSEP bits the other way round - unresolved, harmless until the LSEP UART exists. [S] SYSDEFS, SCH-IOP sheet 14 |
| EA | R / W | Keyboard data latch (inverted; bit 7 = key down) / clear TOD interrupt |
| EB | RW | CP data in/out |
| EC | W/R | CP control / CP status |
| ED | R / W | Mouse X counter / clear mouse X,Y |
| EE | R / W | Mouse Y counter / clear CP DMA complete |
| EF | R | MiscInput1: 80 AltBoot, 40 TOD data bit, 20 PowerFailed, 10 TOD interrupt, 08 CS parity error (active low), 04/02/01 mouse switches 1-3 |
| EF | W | MiscControl1: 40 read KB data, 20 KB tone on, 10 KB diag mode, 08 blank MP, 04 TOD read mode, 02 TOD clear mode, 01 TOD set mode |
| F8-FD | RW | control store bytes a-f (written inverted) |
| FE-FF | W / R | TPC high / TPC low (inverted); read side CS6/CS7 |

Dunnock registers: 84-87, E8 (FDC), 88-89 (as USART), A0-A8 (DMA), 8D, 8F, D0, E9, EA, ED, EE (via CP), EF, EB/EC/F8-FF. Missing: 80-83, 8C/8E, 90-97, 98-9C, B0-BF direct port, E0. [I]

### 5.3 Interrupts and DMA  [S] SCH-IOP sheet 1 notes; SYSDEFS; BOOTDEFS
8085 inputs: **RST5.5** = MouseHalt OR CPAttn (and Alto PPI interrupt A: SCH-IOP sheets 1, 14, 21); **RST6.5** = RS232C; **RST7.5** = floppy (FDC INTRQ). TRAP and INTR are not used by any schematic note I found [I]. `RSTMask`/`SetIntrMask`: SIM bit values in SYSDEFS. BootIntrState `1FH` disables all; `EnableRST55 = 1DH`. i8257 DMA: channel 0 floppy, channel 1 CP port (DMA mode bits CPDmaMode/CPDmaIn), 2 test, 3 unused; DMA steals 4 clocks per byte; CP-IOP DMA rate about one byte per 4 us. [S] HWREF p. 4 (OVER says 2 us).

### 5.4 Maintenance panel, TOD clock, keyboard, mouse, beeper
* **Maintenance panel** (MPANEL, SCH-IOP sheet 20 "Time-of-day / maintenance panel interface"): 4 digits of 7-segment LSI counters ("MC" chips); signals IncMPanel', ClrMPanel', BlankMPanel, PowerFailed', SetTime', EnMPSignals', 1Hz clock 1HzClk', AltBoot', BootReset', MPVcc. Two push buttons (Boot = 8085 RESET; AltBoot). 14-pin cable. [S]
* **Time-of-day clock**: 32-bit seconds counter, per-byte set/increment, powered from the maintenance-panel supply "so it is up even when the Dandelion is powered down"; counts seconds from the 60 Hz line (HWREF p. 4 adds: "this feature is disabled on current hardware"); PSVC Tag 2 "disables the reset function of the time-of-day clock". Clock read serially one bit per TODRead clock through `EF` bit 6; interrupt each second through `EF` bit 4 / `E9` bit 3. [S] MPANEL, HWREF p. 4, SCH-IOP sheets 20, 25, 26 (TOD clock 1-2), SYSDEFS.
* **Keyboard**: "Star Level 4 keyboard interface"; keyboard contains its own MCU (8048/8039; ROM images for the Type-1/LP Cherry and Kiku serial keyboards are in `keyboard/`), serial scan codes to the IOP; mouse interface; a tone generator (bell) driven by 8253 counter 1 gated by KBTone. Keyboard "diag mode" returns held keys then D2, D1. [S] HWREF p. 4, SYSDEFS, DSK `Keyboard.cs`. Three keyboard hardware variants exist (Star, 1108 General-Instruments style, LP/Kiku Cherry). [O: file list]
* **Mouse**: mechanical (ball + rollers with five brushes on commutators), X/Y quadrature counters read at ED/EE, three switch bits in EF; Star mouse has two buttons. [S] DSVC 3-14..3-17, HW88 2-3, SYSDEFS.

---

## 6. Rigid disk controllers

### 6.1 Shugart controller (HSIO)  [S] HWREF ch. 5.1 pp. 72-91, SAX, DDLION
* One HSIO board controls either an SA1000-family drive or an SA4000-family drive (not both; one wire in the cable distinguishes), 2-32 heads. SA1000 needs phase-encoded data; SA4000 does not. The SA1004 sits inside the cabinet; the SA4000 needs its own console (the "29MB Disk Console", DKSVC). [S] HWREF pp. 4, 6.
* Geometry/capacity [S] HWREF p. 4, 72, 91: **SA1004** 4 heads, 256 cylinders, 16 sectors/track, 8.38 MB formatted, 80 ms avg access, 4.27 MHz; **SA4008** 8 heads, 202 cylinders, 28 sectors/track, 23.17 MB (HW88: "29-megabyte"), 75 ms, 7.14 MHz; SA4104 16 heads. Recalibrate: step 20 in, then 222 (SA4000/4100) or 276 (SA1000) out until Track00. Quantum **Q2040** (8 heads, 512 cyl) and **Q2080** (7 heads, 1172 cyl) are SA1000-compatible; SAx000Initial detects drive type by reading `KTest` bit 9 after writing `KCtl` bit H16. [S/O] SAX, DSK readme 10.0. HW88 sells 10, 29 and 42 MB disks (mapping to SA1004, SA4008 and Q2040 respectively is [I]; BOOT p. 13 names "Shugart 1004, SA4008, Quantum, or Trident 0") plus portable "SID" drives of 10/42 MB; service manual mentions an "80/300 MB" (Trident) option and 1109 "80mb". [S]
* Sector format: header (2 words), label (10-12 words), data (256 words), each with a sync pattern (7 words) + address mark + CRC; SA1000 has no sector marks (index + address marks `A141` header, `A143` label/data); SA4000 has sector marks. [S] HWREF pp. 72, 87, 90. Darkstar images fix 16 sectors/track = 5325 words; SA4000's 28 sectors do not fit that image format. [I]
* Controller registers (X bus): `KCtl<-`, `<-KStatus` (inverted), `KOData<-`, `<-KIData`, `ClrKFlags`, `KTest`, `KStrobe` (Trident), `KCmd<-` (Trident). Command words e.g. `0426x + 800x*head` (find sector), `0430x` (read), `0420x` (disable); control bits stepBit 80, inBit 40, firmwareEnable 20, driveSelect, faultClear; status bits track00, seekComplete, DriveNotReady, WriteFault, Overrun, CRCError, VerifyError, HeaderTag. [S] HWREF pp. 87-91, SAX.
* 8010 disk format byte used to identify boot devices: `CPDevices` byte in CP memory 0: SA4000=1, SA1000=2, Ethernet=4, Trident=8 (mask bits), `BootDevice` values SA4000 1, SA1000 2, Ethernet 3, Floppy 4, AltEthernet 5, Trident0..3 6..9. [S] BOOTDEFS.
* Dunnock: SA1004/Q2040/Q2080 only (`disk.rs`), Darkstar image format, fake CRC, seek 25 ms.

### 6.2 Trident controller (HSIO-L)  [S] HWREF p. 4, p. 36
Up to four Trident T-300 (237.8 MB, 30 ms, 9.6 MHz) or T-80 drives behind the "HSIO-L / HSIO-LD / LargeDiskController" board; uses the extended 10-click round, `KCmd<-`/`KStrobe`. The hardware manual's Trident chapter 5.2 is "(To be added)". Microcode in the Darkstar tree: `TridentDLion.mc`, `TridentBootDLion.mc`, `TridentInitial.mc`. AltBoot 7/8/9 = diagnostic Trident 1/2/3; `1109_80mb_disk_jumper.JPG` shows the jumper setting of an 1109 80 MB disk. [S/O] Not emulated by Darkstar or Dunnock.

What the Xerox sources settle (mesa-archive `DLionMicrocodeTools/CPMI.mesa`, Darkstar's `TridentDLion.mc`/`TridentInitial.mc`): KCmd is fY IOOut 0D and KStrobe fZ In 4 (both no-ops in Dunnock), 30 sectors a track (`vSecsPerTrack`, and Pilot's `FormatPilotDiskImpl` "changed to 30 sectors"), 19 heads (T-300) or 5 (T-80) found by probing head 5, a 2-word header, 10-word label and 256-word data field per sector, the disk task is still task 4, IOP BootDevice 6-9 = Trident 0-3, Pilot device types t300/t80 = PilotDisk+130/+131. What they do not give, and why Dunnock still has no Trident: the KCmd/KCtl/KStatus bit assignments (`Dandelion.df`/`Trident.df` are in neither tree and HWREF 5.2 was never written; the type probe's "KStatus bits 9 and 10" contradicts XwdDisp's bits 5-6), the sync/address-mark format, the cylinder counts, the 10-click round's layout (no source encodes it), and any Trident disk image or formatter to test against. An implementation would be guesswork that nothing could check. [S/I]

---

## 7. Floppy disk

[S] SCH-IOP sheets 8-12; OVER 5; HWREF p. 4; PSVC fig. 3-5..3-8; MPC 60-92.

* IOP-controlled **WD FD1797** (SCH calls WD1797, "FDC data separator" sheet 12) with DMA channel 0 and an external state/status register at E8: write (state, from BootDefs via Darkstar): 80 DisableFDC, 20 Side, 08 Density (DDEN: 0 = double, 1 = single), 04 EnableFDC, 01 DriveSelect; read (status): 80 FDC interrupt request, 40 end count (DMA TC), 20 two-sided, 10 "SA800 / no floppy" bit [I: meaning of the last is Darkstar's guess]. 8-inch IBM-compatible drives: Shugart dual-sided (MLC 10/11/12/14/15 interface PWAs) or Remex (jumper figures in PSVC). Floppy interface cable J14 on the IOP. [S]
* Recorded formats (77 tracks): single density 1 or 2 sides: 128 B x 26 (IBM 3740), 256 x 15, 512 x 8; double density 256 x 26 (IBM System/34), 512 x 15, 1024 x 8. [S] OVER p. 5. HW88 p. 2-2: "double-sided, double-density". Star floppies hold 77 x 2 x 26 sectors etc. [I]
* IOP boot-floppy handling: BOOTDEFS error codes 20-29 (track range, restore/seek/read failures, no DMA end count); MP 60-92 are floppy pre-boot-diagnostic faults (FDC reset failed 60, seek test failed 61, still busy 62, disk change stuck 65, DMA end count 66, two-sided 67, ready 68, write protect 69...); MP 76/77 head-cleaning (AltBoot 10); MP 81/82/83 = disk not inserted / no disk / harness or IOP switch 2. [S] MPC pp. 1-3, PSVC 6-18, 6-19.
* IOP DIP switch 2 = "floppy present" (BOOTDEFS `ErrorNoFloppy`: "no floppy in system (switch setting)"; PSVC MP 0064/0083). [S/I]

---

## 8. Ethernet, LSEP, serial and other options

### 8.1 Ethernet  [S] HWREF p. 5; SCH-OPT sheets 0.4, 1-10; ESVC; DSK Notes/Ethernet.txt; CP source `EtherInitial.mc` etc.
10 Mbit/s CSMA/CD controller on the Options card: phase encoder (20 MHz crystal), phase-lock-loop decoder, SIPO/PISO, 16-word FIFO (single FIFO and CRC generator/checker shared by input and output - incoming packets have priority), 9.6 us inter-packet-gap counter, 51.2 us interval counter (defer/retransmit wakeups), half-duplex buffer, CRC (32 bit). Microcode registers `EOData`, `EIData`, `EOCtl`, `EICtl`, `EStatus`, `EStrobe`; two clicks per round; 1.6 us per word. Special loopback mode (15-word packet, either through the transceiver or only through the encoder/decoder, CRC checked with a microcode-supplied checksum). Wakeup logic and laws of the hardware are in `EtherInitial.mc` comments reproduced in DSK Notes/Ethernet.txt. Transceiver: 50 ohm coax, taps 2.5 m apart, segments up to 500 m, 15/30/60/164 ft transceiver cables. [S] ESVC p. 1-5..1-7. Dunnock: emulated (`ethernet.rs`), links to pcap/NetHub.

### 8.2 LSEP (low-speed electronic printer: laser ROS or thermal)  [S] HWREF p. 5; SCH-OPT sheets 0.5, 11-14; SYSDEFS
Two parts on the Options card: a one-word "video" buffer (two-word ping-pong, shift register loaded while the other supplies data; printer supplies the video clock) that is a CP I/O device on task 1, and a UART (8251A-class [I]) with a timer-based baud-rate generator for commands/status (IOP ports 90-97, interrupt bits 01/02 of E9). The "Raven" microcode (`Raven.mc`, `Lsep56.mc`) reads words from the display bank and zeroes them in one click; LSEP shares click 4 with Display/Refresh. `PCtl<-` bit 0 enables the LSEP/Refresh wakeup. MP 5500-5558 are LSEP on-line diagnostics, "LSEP Test 8-12", "LSEP Video Data Test 25-28". [S] MPC; PSVC 6-54. Dunnock: wake chain only with `--print-server`.

### 8.3 RS232C / RS366 communications option  [S] SCH-OPT sheets 0.6, 15-17; SYSDEFS; PSVC Tag 3
Z80A-SIO/2 with an 8085-bus converter, RS232C and RS366 (dialer) drivers/receivers, baud-rate oscillator 1.8432 MHz; handles async, byte-sync and bit-sync protocols. PSVC Tag 3: OPT PWA 140524701 + RS-232-C COMM harness kit 73S80414. MP 4500-4598 (RS232/366 diagnostics), 6-12 RS-366 port fault isolation, 6-14 RS-232-C. Interrupt RST6.5 / E9 bit 2. [S] HWREF p. 4, PSVC.

### 8.4 TTY / printer port (IOP side)
HWREF p. 4: "TTY port interface (RS232C DCE) to connect a Lear Siegler terminal or Diablo 630 character printer" (an 8251A at ports 88/89 per the HWREF IOP block diagram p. 93, 1.8432 MHz baud clock on SCH-IOP sheet 22). The same port connects the **Server Terminal** (an ASCII terminal; 19200/9600 baud switches) on 8000-series *servers* (no Star display). Dunnock uses it as the maintenance TTY (`Usart`). [S] DSVC fig. 3-8, PSVC 6.10/6.13.

### 8.5 Mag tape, Alto umbilical, Burdock, parallel port
* Magnetic-tape controller: option-card task 1 device with `POData`/`PCtl`; hardware manual chapter 8.0 is "(to be added)"; CP microcode `magtape.mc`, `MoonMagTest.mc`; IOP `MoonEIMagIndex.asm`. [S/O]
* **Alto umbilical** (8255 PPI, ports 80-83, RST5.5) and **Burdock** (debugger run on a second machine; `BURDOCK` PROM links at 2003H; `Burdock_Users_Guide_Feb81.pdf`, scanned). [S] HWREF p. 4, BOOTDEFS.
* **Parallel port**: only on XSIS CPE-FP boards (Tag 27). [S] PSVC.

---

## 9. Boot sequence and AltBoot

[S] BOOT pp. 1-13; BOOTDEFS; ALTBOOT; HWREF p. 6.

* **Hardware boot**: Boot button (or power-up) resets the 8085 and puts the CP in Wait; IOP starts at 0000. **PreBoot**: IOP self-test (8085SelfTest), AltBoot read, floppy/CP tests (MP codes 0..99).
* **ReadAltBoot** (ALTBOOT): clear MP; loop {delay ~0.5 s + ~0.25 s; read MiscInput1 AltBoot bit; if clear exit; else BootType++ and IncMP; wrap after `MaxBootType`+1 = 11}. No AltBoot => BootType 0 (diagnostic rigid, default). `DiagBootTable`: 0 diag rigid, 1 rigid, 2 floppy, 3 ethernet, 4 diag ethernet, 5 diag floppy, 6 alternate ethernet, 7/8/9 diagnostic Trident 1/2/3 (all diag=1), 10 floppy head clean. [S] ALTBOOT, BOOTDEFS, MPC pp. 1-2, BOOT p. 13, PSVC 6-17.
* **Phases** (BOOT p. 8-11): Phase 0 - run PreBoot, determine boot device, process `Phase0.db` from PROM (CP kernel, CS/TPC images); Phase 1 - start Phase0 microcode, load `Initial.db` from the boot device (rigid: fixed location cylinder 0, head 1, sector 0, consecutive sectors; floppy/Ether similarly), process; Phase 2 - start Initial microcode, load `Mesa.db` (Mesa/IO microcode + Domino IOP code), load the Germ into main memory, initialize VM map and Mesa emulator, process; transfer to software boot (Germ then Pilot/Othello). Physical Volume Root Page at cyl 0, head 0, sector 0 holds pointers to Mesa microcode, Germ, diagnostic and software boot files. Boot files are series of blocks (control store / TPC / U register / IOP memory / ignore / start IOP address / last block, with checksum). Protected control-store area: low 128 words (vital IOP task code, refresh, trap catcher, loop) plus 32-word Kernel never overlaid. [S]
* **MP progress codes** (BOOTDEFS): Phase 0 interpretation 100-135, Phase not-0 end offset 40, Phase 2 Rigid starts at 200 (error span to 240), Phase 2 Floppy 249-285, Germ/Othello read 260; error offsets add to the phase base (11 no disk found, 12 multiple disks, 13 unimplemented boot device, 14 invalid BootType, 15 unimplemented boot source, 16 no floppy, 17-19 boot-file errors, 20-29 floppy errors); RST traps 500+9 = 509. MPC groups: 0-10 boot selection, 60-99 pre-boot floppy, 100-299 load sequence, 300-399 boot diagnostics (301 keyboard, 302-312 IOP/CP/memory/HSIO), 400-499 EI utility diagnostics, 500-599 IOP operational software execution, 600-699 EI memory, 700-799 EI disk microcode, 800-899 PI printer diagnostics, 900-999 Pilot/Mesa (CP operating-system software execution), 1000-1799 EI disk Mesa (10/42/29 MB), 2000-5558 on-line diagnostics (floppy 3000-3886, Ethernet 4200-4203, RS232 4500-4598, LSEP 5500-5558), 7000-7503 application/file check, 8000 normal run, 9000-9951 Lisp (Interlisp-D) codes. About 1,400 codes; hardware subsystem counts: rigid disk 519, floppy 316, terminal 137, IOP 91, CP 80, memory 51, MP 48, char. printer 18, RS232/366 17, Ethernet 9, LSEP 9, keyboard 5, control store 5. [O/S] MPC (counts from the text dump), PSVC 6-16..6-56.
* The default boot (power-up, B Reset) is diagnostic rigid boot; diagnostics can be skipped by "Rigid" (AltBoot 1). Each AltBoot code also appears in Darkstar's menu. [S] DSK readme 3.1.3, 3.3.2.

Dunnock: AltBoot counter model identical to Darkstar's (`alt_boot_counter` decremented per EF read) - works with the real PROM. Boot codes 7-10 are not in `BootDevice`.

---

## 10. Configurations, options and variants

* **Standard 8010**: processor, floppy, 10 MB (SA1004) disk, display, keyboard, mouse; options: Ethernet transceiver/controller, draft/character printer (P-32 CQI local draft printer, HW88 p. 2-4), comm port. [S] HW88 ch. 2, STAR pp. 7-10. STAR-1 disk sizes quoted: 8.3 MB small, 23 MB medium (outboard housing). [S]
* **Disk upgrade paths**: 10 to 42 MB and 29 to 42 MB kits; 10 MB does not support ViewPoint 2.0. [S] HW88 p. 2-1.
* **Servers** ("8000 Network Systems": file/print/mail/communication servers, "IFS" connector panel): 8000 processors with the Server Terminal on the TTY port, WS/Server connector panel. [S] PSVC ch. 7; DSVC PL4.3.
* **XSIS 1108 / 1109**: Interlisp-D and Smalltalk machines built from the same boards ("XSIS" = Xerox Special Information Systems): CPE-FP processor board with parallel port (Tag 27), MCC-P2 giving 3584 KB (Tag 28), 80 MB disks (Q2080 or Trident), keyboards of the 1108 type; fault isolation chart 6.31 "XSIS 1108" is past the end of the supplied manual (PSVC stops at 6-73). `schematic/140S05950_1108_MCCPschem.pdf` and `156P12560_1109_CPE-FP.pdf` are image-only; `pictures/1109_IOP_80mb.jpg` and `1108_80mb_disk_jumper.JPG` show the 1109 IOP and jumper. [S/O] Smalltalk-80 microcode listings: `smalltalk/Dlion_Smalltalk_MC.pdf` (scanned, 92 pp, not read).
* **Markets** (PSVC change tags): USO/XC (60 Hz, US/Canada) vs RX (Rank Xerox, 50 Hz; server-terminal switch S4-2 = 50 Hz); multinational shielding tags 15-17. [S]
* **Boot EPROM level** must be >= 3.1 for 80/300 MB (Trident) systems (Tag 22/224). [S] PSVC.
* Jumpers/switches known: IOP switch 2 (floppy), floppy drive interface jumpers (MLC 10-15 PWAs, Remex), 10 MB control-PWA jumpers, 29/42 MB control/VFO/actuator PWA jumpers, HSIO cable select SA1000/SA4000, server-terminal switch bank (baud 19200/9600, 50/60 Hz, 11/14 line), 42 MB spindle/actuator locks. No document in the set lists the IOP DIP switch functions beyond switch 2. [S/I]

---

## 11. Implementation notes for Dunnock (derived, not stated by the documents)

1. **Interrupts**: only RST7.5 (floppy) is raised. Hardware also drives RST5.5 (CPAttn or mouse halt) and RST6.5 (RS232C). Domino uses RST5.5 for Burdock; the standard PROM tolerates polling. Adding RST5.5 from `CPAttn` would be a faithful improvement. [I]
2. **0xE9 bit 3** (IOPIntReq3, "Misc interrupt = CPAttn from timer / mouse halt") is never asserted. [I]
3. **TOD**: real clock counts the 60 Hz line; both emulators tick at 1 Hz with an interrupt each second. Fine for the OS.
4. **Floppy `INDEX_INTERVAL_NS`** is 250 ms; a 300 rpm drive gives 200 ms. [I] (Darkstar comment says deliberately slowed.)
5. **IOP speed**: 548 ns/T-state assumed vs 333 ns (6 MHz /2) from the schematic. Delay loops in PreBoot (AltBoot delays are counted loops of 0xFFFF/0x8000 iterations) therefore run ~1.6x too long in simulated time. [I]
6. **Display bank Wait** reduces emulator speed by up to 47% while the display is on - the reason real 8010 microcode timings (e.g. RTC test, MP 0323) look 'slow'. [I]
7. **Memory sizes**: real systems also existed at 192 KW and 64 KW (MCC+MSC with 16K chips); 640 KW, 768 KW with MCC-X51-X52/MSC-X5x; 1792 KW only with MCC-P2 (XSIS). [S/I]
8. **Missing options ranked by value for running software**: (1) CPE `Bank<-` + 16K control store (needed if any Cedar/extended-emulator microcode is loaded; Darkstar's shipped images do not need it) (2) SA4000 (29 MB console) and Trident disks for archival images (3) RS232C/RS366 and LSEP for Communication and Print servers (4) magnetic tape (5) Alto PPI / Burdock (debug). [I]

## 12. Not read / not usable

Image-only PDFs not converted to text for lack of OCR (listed in sources.md): Burdock Users Guide (14 pp), Dandelion Microcode Reference (Dec 1980, 51 pp; Feb 1980, 45 pp), uCoding class (26+26 pp), Block Diagram Jun 1980 (8), the five original schematic sets `dlion*`/`8010_*schem` (several hundred pages), 140S* schematics, 156P12560 CPE-FP, Smalltalk listings (92 + 731 + 665 pp). HWREF chapters 2 (CP details), 3.4, 4.7-4.8 and 5.1.3-5.1.5 pages were only skimmed (the rest of ch. 5 and 9-10 were read). The `star/` functional specification and OSD collection were grepped for hardware statements only.
