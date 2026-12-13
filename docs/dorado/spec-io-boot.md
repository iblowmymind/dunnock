# Dorado (D1) emulator spec: I/O devices, baseboard and boot path

Research-only spec, compiled from original Xerox PARC documents and microcode sources.
All numbers are **octal** unless written with a `d` suffix or a decimal unit (µs, ms, Mbit/s).
Bits are numbered in Xerox style: bit 0 = MSB, bit 15 = LSB of a 16-bit word.

## 0. Source key (citations used below)

All paths are under `/tmp/claude-0/s/972004144638/scratchpad/`. The microcode sources were converted from CR to LF line endings into `norm/`. Line numbers refer to those LF copies.

| Tag | File |
|---|---|
| HM | `txt/Dorado_Hardware_Manual_Sep1981.txt` (OCR. "10" often means "IO". A trailing 8 is an octal subscript, so "148" = 14 octal.) |
| BOOT80 | `txt/Dorado_Booting_Operation_and_Mechanisms_Apr80.txt` (Taft, Apr 1980) |
| BOOTIMPL | `pdf/_cd8___doradodocs__DoradoBootingImpl.press!1.txt` (Feb 1983) |
| OPER79 | `txt/How_to_Operate_Dorados_Sep79.txt` |
| BOOTDOR | `pdf/_cd8___doradodocs__bootDorado.press!1.txt` |
| FLASH | `pdf/_cd8___doradosource__doradoBaseboardFlashes.press!1.txt` |
| DBG | `pdf/_cd8___doradodocs__DoradoDebugging.press!2.txt` (Dorado Debugging Interface) |
| MIDAS | `pdf/_cd8___doradodocs__DoradoMidas.press!15.txt` (Fiala, 24 Jun 1983) |
| A/ | `norm/AemuSources.dm!82_/` (Alto emulator, "AEmu") |
| M/ | `norm/DMesaSources.dm!85_/` (Dorado Mesa / Pilot / Cedar microcode) |
| B/ | `norm/BootstrapSources.dm!11_/` (Bootstrap + Initial microcode) |
| T/ | `norm/TriDiskSources.dm!8_/` (Alto Trident emulation) |
| R/ | `norm/doradobaserom.dm!11_/` (6502 baseboard ROM code) |
| L | `norm/D1Lang.mc` (microassembler definitions) |
| CHM | `chm/indigo/dorado/` (binary .mb/.eb images, command files) |

---

## 1. Slow I/O (the IOB bus)

### 1.1 Bus and addressing
- IOB is a 16-bit bidirectional bus. It addresses up to 256d device registers (HM 4533-4545).
- **TIOA** is an 8-bit per-task I/O address register (HM 4575-4593).
  - `TIOA_B` (FF = 152 in the 256-FF space) loads TIOA from B[0:7] at t2 (L 735).
  - `TIOA[dev]` loads TIOA[5:7] from FF[5:7]. The high 5 bits must already be correct (L 774; HM 4581-4593).
  - Because each task has its own TIOA, an emulator must keep 16 TIOA copies indexed by the current task.
- Reading and writing (L 663-668; HM 4581-4593):
  - `Pd_Input` (FF64 = 32): reads IOB[TIOA] into Pd/T/RM and checks IOB parity.
  - `Pd_InputNoPE` (FF64 = 33): the same read without the parity check. Reading a nonexistent register gives bad parity, so polling code uses this form.
  - `Output_B` (FF64 = 36): writes B to device TIOA.
  - Input or Output may be issued in the instruction immediately after the one that loads TIOA.
- Table 21, register address assignments (HM 4547-4572):

  | Device | Addresses |
  |---|---|
  | Disk controller | 10-14 |
  | Ethernet EData / EControl | 15 / 16 |
  | Display (DispY + DispM) | 360-377 |

  Other entries in that table are illegible or reserved (OPEN: full Table 21 text is OCR-garbled).
- Mesa `INPUT` / `OUTPUT` opcodes let software issue Input/Output to any TIOA (HM 4616-4634).

### 1.2 Task numbers (Table 22, HM 4597-4612; cross-check A/ADefs.mc 54-63)

| Task | HM name | ADefs.mc name | Device |
|---|---|---|---|
| 0 | EMU | EMU | emulator |
| 1 | CON (console?) | AUT (asynchronous utility task) | OPEN |
| 2 | JNK | JNK | junk / event counter task |
| 3 | DHT | DHT | display horizontal task (DispY) |
| 4 | AHT | AHT | DispM (terminal) horizontal task |
| 6 | EOT | EOT | Ethernet output |
| 7 | EIT | EIT | Ethernet input |
| 11 | AWT | AWT | DispM word task |
| 12 | SIM | TSKSIM=12 | simulated-wakeup / test task |
| 13 | DWT | DWT | display word task (DispY, fast I/O) |
| 14 | DSK | DSK | disk |
| 17 | FLT | FLT | memory fault task (highest priority) |

- Higher task numbers have higher priority (HM chapter on tasking).
- **OPEN:** the Junk section (HM 6935) calls the junk wakeup "task 1", but ADefs.mc and Junk.mc use JNK = 2. Implement it as configurable, default 2, because the microcode is authoritative for what actually runs.
- `Wakeup[n]` = FF256[360+n] and `Notify[n]` likewise. Microcode uses them to force a wakeup of task n (L 852-853).

### 1.3 Dropping a wakeup: three strategies (HM 4641-4698)
1. **Next==task.** The device drops the request when it sees its task number on the Next bus.
   - This has the "Next lies" problem: Next may name the task in a cycle where it does not actually run (for example a held cycle), so the device has to tolerate that.
   - Used by the Ethernet.
2. **TIOA match.** The wakeup is dropped when the task's TIOA addresses the device during an I/O operation. Used by the disk.
3. **Output or Input to a specific register resets the wakeup.**
   - Disk: the request is lowered at t4 of the I/O instruction, so the task may Block in the 3rd instruction after the I/O.
   - DHT: the request is lowered at t5, so the task may Block in the 4th instruction after the NLCB output.
- **Emulator rule.** Model each device's wakeup line as a level. Lower it at the stated delay after the qualifying event, and sample it at the task-switch point. If the delays are wrong, a task will wake up twice.

### 1.4 Subtasks (HM 4706-4736)
- A device may supply a 2-bit Subtask with its wakeup.
- SubTask[0:1] is ORed into RBase[2:3] (selecting RM banks) and into MemBase[2:3].
- The display DWT uses subtask 0 for channel A and subtask 2 for channel B.

### 1.5 Restrictions on I/O tasks (HM 4739-4757)
I/O tasks must not do certain things, for example IFU jumps and some stack operations. Emulators normally need not trap these. OPEN: detail; the text is partly garbled.

---

## 2. Fast I/O (HM 4761-4842)
- Transfers are one **munch**: 16d words, 16-word aligned, moved between storage and the device at one word per cycle.
- Started by `IOFetch_` (storage → device, on the Fout bus) or `IOStore_` (device → storage, on the Fin bus), using the task's MemBase.
- Fin and Fout are 18 bits wide (16 data + 2 byte parity) and carry Task, Subtask and Next lines. Fout has an extra **Fault** line.
- A device expects one wakeup per munch.
- Latency: the worst case is about 49.5 cycles for a fetch and about 40 cycles for a store.
- Only the display (DWT) uses fast I/O in the standard configuration (DisplayMain.mc 90-123).
- **Emulator simplification.** Deliver all 16 words to the device FIFO after a fixed latency, for example 8-40 cycles, then stream them out at pixel rate. Exact cycle accuracy is OPEN.

---

## 3. Disk controller (Trident) — task 14

Sources: HM 4850-5701; A/DiskDefs.mc 1-161; A/DiskSubrs.mc; M/PilotDisk.mc; M/PilotDiskDefs.mc; A/AltoDiabloDisk.mc; T/TriDisk.mc.

### 3.1 Drives (HM 4855-4903, Table 23 HM 5004-5034)
- Up to 4 Trident drives on a daisy chain plus radial cables:
  - **T-80**: 5 heads, 815d cylinders (80 MB).
  - **T-300**: 19d heads, 815d cylinders. The AMS-315 is a T-300-class drive.
- Rotation is 3600 rpm, so 16.66 ms per revolution.
- Data rate is 9.67 Mbit/s, so one 16-bit word every 1.65 µs.
- A track holds 10,080d words.
- 117d subsector pulses per revolution, about 86.15d words per subsector.
- Overhead: 38d words are lost for the first block of a sector and 14d for each later block (HM 4954-5001).
- Typical sector layouts (HM 4954-5001):
  - 29 sectors of 256d words (4 subsectors each). Standard Alto/Pilot.
  - 16 sectors of 512d words (7 subsectors).
  - 9 sectors of 1024d words (13 subsectors).
- Seek time is 3-55 ms. NotReady is raised during the seek (HM 5266-5351).
- Status lines from the drive: HM 4886-4903.

### 3.2 Device registers (A/DiskDefs.mc 44-50)

| Addr | Name | Out | In |
|---|---|---|---|
| 10 | DiskControl | control word | (OPEN) |
| 11 | DiskMuff | muffler address and status clears | muffler bit in IOB[15] |
| 12 | DiskData | FIFO write | FIFO read |
| 13 | DiskRam | format RAM write | — |
| 14 | DiskTag | tag bus | — |

### 3.3 DiskControl output (HM 5115-5151; A/DiskDefs.mc 118-125)
- B5 (2000): clear EnableRun.
- B6 (1000): DebugMode.
- B7 (400): BlockTilIndex. Wait for index before starting.
- B8:9, B10:11, B12:13, B14:15: the operation for blocks 1-4 (header, label, data, ...):
  - 0 = Done
  - 1 = Write
  - 2 = Read & Check (compare with FIFO data)
  - 3 = Read
- Writing DiskControl zeroes the format-RAM address register.
- The transfer starts at the next sector pulse.
- Writing DiskControl a second time aborts the transfer in progress.

### 3.4 Format RAM (DiskRam, HM 5155-5196)
- 16d words × 12 bits.
- Each word count entry holds (desired count − 1).
- Writing the last word sets EnableRun.
- The manual gives a sample table for the Diablo format (HM 5162-5180).
- Pilot sets the RAM as follows (M/PilotDisk.mc 589-612):

  | Word | Value |
  |---|---|
  | 0 | 1 |
  | 1 | 11 (label 10 words − 1) |
  | 2 | 377 |
  | 3 | 0 |
  | 4 | 104 |
  | 5 | 204 |
  | 6 | 4 |
  | 7 | 0 |
  | 10 | 33 |
  | 11 | 6 |
  | 12 | 11 |
  | 13 | 2 |
  | 14 | 1 |
  | 15 | 0 |

  The entries are word counts, head-select delays, ECC and sync-related values in the order shown in HM 5155-5196. **OPEN:** an exact field-by-field mapping. The manual figure is partly garbled. Read it from HM 5155-5196 when implementing.
- Pilot constants: MaxSectors = 36 (30d); drive 0 subsector count = 3; KSelect[4] = 1 (M/PilotDisk.mc 589-612).

### 3.5 Sequence PROMs (HM 5211-5261)
- The write and read PROMs sequence each block as: preamble, sync word, data, ECC (2 words), postamble.
- Sync word written: 201 for standard format, 001 for Alto-Trident format (HM 5089-5094).
- On a read the FIFO delivers: the data words, then 2 garbage words, then 2 ECC words (A/DiskSubrs.mc 238-287).
- ECC is a Fire code, P(X) = X^32 + X^23 + X^21 + X^11 + X^2 + 1. The correction algorithm is at HM 5513-5701.
- **Emulator:** the ECC words can read back as 0 (no error) as long as the microcode only tests for zero (A/DiskSubrs.mc 238-287).

### 3.6 Tag register (DiskTag 14, HM 5266-5351; A/DiskDefs.mc 131-160)
- Bit 0 (100000) **Drive tag**:
  - 4:9 subsector count. Only 4 bits are implemented.
  - 10 (40) load subsector count.
  - 11 (20) select drive.
  - 12:15 drive number.
  - **OPEN:** the manual describes bits 11:15 as a 5-bit drive field, but DiskDefs.mc 140-141 uses bit 11 as a select flag plus a 4-bit drive number.
- Bit 1 (40000) **Cylinder tag**: bits 4:15 = cylinder.
- Bit 2 (20000) **Head tag**: 8 offset, 9 offset direction, 10:15 head.
- Bit 3 (10000) **Control tag**:
  - 4 (4000) AltoLeader
  - 6 StrobeLate
  - 7 StrobeEarly
  - 8 (200) Write
  - 9 (100) Read
  - 11 ResetHeadAddressRegister
  - 12 (10) DeviceCheckReset
  - 13 (4) HeadSelect
  - 14 (2) ReZero
  - 15 HeadAdvance
- Tag timing: data set up 200 ns, tag pulse 1.2 µs, then the **TagTW** wakeup about 1.6 µs later. A drive tag does *not* start the tag timer.
- The drive-select register loads on the 1→0 transition of the DriveTag bit (A/DiskSubrs.mc 186-211).

### 3.7 FIFO (HM 5354-5362)
- 16d words deep.
- RdFifoTW is asserted when 3 or more words are available (1 or more in check mode).
- WrFifoTW is asserted when 4 or more slots are free.

### 3.8 DiskMuff output (HM 5366-5383; A/DiskDefs.mc 103-112)
- B0: simulate read data.
- B1: simulate read clock.
- B2 (20000): clear CompareErr.
- B3 (10000): set ReadDataErr.
- B4 (4000): clear IndexTW.
- B5 (2000): clear SectorTW.
- B6 (1000): clear TagTW.
- B7 (400): clear errors.
- B8:15: muffler address (0-177).
- An Input from DiskMuff returns the selected muffler bit in IOB[15], one cycle after the Output.
- The DMux system address of a muffler is the controller address + 2000 (DMux block 2000-2117).

### 3.9 Muffler table (HM 5391-5510)

| Muffler | Group | Contents |
|---|---|---|
| 000-017 | KSTATE | TempSense, IndexTW, SectorTW, TagTW, RdFifoTW, WrFifoTW, ..., Active, Select (OPEN: full order, see HM 5391-5420) |
| 020-037 | KSTAT (errors) | SeekInc, HeadOvfl, DevCheck, NotSelected, NotOnLine, NotReady, SectorOvfl, FifoUnderflow, FifoOverflow, ReadDataErr, ReadOnly, CylOffset, IOBParityErr, FifoParityErr, WriteErr, ReadErr |
| 040-057 | KRAM | format RAM contents |
| 060-077 | KTAG | tag register |
| 100-117 | KFIFO | FIFO |

### 3.10 Wakeups
The disk task wakes up when any of these is true:
- IndexTW
- SectorTW
- TagTW
- RdFifoTW (during a read)
- WrFifoTW (during a write)

Timing of the drop:
- RdFifoTW and WrFifoTW drop in time for a Block in the **5th** cycle after the Input/Output (the 3rd cycle for read-check) (HM 5391-5510).
- IndexTW, SectorTW and TagTW are cleared explicitly through DiskMuff bits B4-B6.

### 3.11 Microcode-visible quirks (A/DiskSubrs.mc 186-211, 290-322)
- IndexTW does not occur while the drive is deselected.
- Index does not cause a SectorTW when the subsector count does not divide the revolution evenly.
- IOReset does not reset the control or tag registers.

### 3.12 Pilot (Mesa/Cedar) disk usage (M/PilotDiskDefs.mc 9-141; M/PilotDisk.mc 6-17, 408-468)
- CSB (control/status block) at virtual 177520-177523.
- IOCB seal is 125377.
- Sector = header (2 words) + label (12 words) + data (400 words = 256d).
- Drive 0 (a T-80) is 815d cyl × 5 heads × 28d sectors (of 29 possible), emulated to Pilot as 4075d cylinders × 1 head.
- Other drives use conventional addressing, jumpered for 29⅓ sectors.
- Read and write loops: M/PilotDisk.mc 408-468.

### 3.13 Alto Diablo emulation (AEmu) (A/AltoDiabloDisk.mc 1-72, 200-231)
- Emulates Diablo 31/44 disks inside Trident drive 0 at 29 sectors/track.
- Mapping (nSectorsDiablo = 16 = 14d):
  - Dorado cylinder = 406 × drive + cylinder + 3
  - Dorado head = partition − 1
  - Dorado sector = 14d × head + sector
- **OPEN:** the header comment says partition + 1 but the code subtracts 1.
- Sectors are staggered on odd cylinders.
- The microcode probes head 5. A HeadOvfl error means a T-80, so MaxPartition = 5. Otherwise it is a T-300/AMS-315 and MaxPartition = 23 (19d).
- OPER79 93-138: Lisp and Smalltalk use separate Trident regions; simulated disks are double model-44 or double model-31.

### 3.14 Alto Trident (TFS) emulation (T/TriDisk.mc 1-86, 593-660)
- 9-sector format: subsector count 14 (12d), drive jumpered for 117.
- 16-sector format: drive jumpered 16.
- Uses the control-tag AltoLeader bit (4000) and sync word 001.
- Files: TriEmu.mb and TriMesa.mb (CHM).

### 3.15 Emulator recommendations for the disk
- Store each drive as a raw image of cylinders × heads × sectors. Each sector holds header, label and data words, with the block sizes taken from the format RAM.
- Simulate:
  - A sector-pulse timer: 117d subsector pulses per 16.66 ms. The sector pulse occurs every N subsectors, N = subsector count.
  - An index pulse.
  - FIFO wakeups at 1.65 µs per word.
- Existing Alto/Pilot images (e.g. `*.sa4000` in the scratchpad) are a different drive class and need a mapping layer. **OPEN:** what real Dorado image dumps look like. None were found; there are T-80/T-300 geometries only.

---

## 4. Display: DispY (color/B&W display controller) and DispM (terminal)

Sources: HM 5705-6481; A/DisplayDefs.mc; A/DisplayMain.mc; A/DisplayAux.mc.

### 4.1 Structure (HM 5705-5800)
- **DispY** board: DWT (task 13; subtask 0 = channel A, subtask 2 = channel B) and DHT (task 3).
- **DispM** board (terminal): AHT (task 4) and AWT (task 11).
- Pixel FIFO: 256d × 32 bits, which is 128d doublewords per channel.
- Item sizes 1, 2, 4 or 8 bits. Resolution codes: 0 = quarter, 2 = half, 3 = full.
- Lookup memories:
  - Mixer 1024d × 24
  - BMap / CMap 256d × 8
  - MiniMixer 256d × 4
  - HRam 1024d × 3, clocked at pixel clock / 2
- **NLCB** (next line control block): 16d × 12 bits. It is copied to the CLCB (current line control block) during HWindow, the first 32d pixel clocks of HBlank.

### 4.2 Device registers (A/DisplayDefs.mc 135-156)

DispY:

| Addr | Name |
|---|---|
| 377 | Statics |
| 376 | NLCB |
| 375 | HRam |
| 374 | DHTFlag |
| 373 | DWTFlag |
| 372 | MiniMixer |
| 370 | DDCStatus (input) |

DispM:

| Addr | Name |
|---|---|
| 367 | TStatics |
| 366 | TNLCB |
| 365 | BMap |
| 364 | AHTFlag |
| 363 | AWTFlag |
| 362 | CMap |
| 361 | Mixer |
| 360 | TStatus (in) / VCOClock (out) |

### 4.3 Register formats (A/DisplayDefs.mc 171-247; HM 6245-6356)
- **Statics**:
  - DHTShutUp = 1, DWTShutUp = 2.
  - IOReset sets both ShutUp bits (HM 6388-6405).
  - Other Statics bits (VSync = 2, VBlank = 4, OddField) are the vertical-control word. **OPEN:** whether VSync/VBlank live in Statics or in NLCB word 0 (VCW). DisplayDefs puts them on the VCW = NLCB address 0.
- **NLCB output**: address in bits 0:3 (data << 12), data in bits 4:15.

  | NLCB addr | Name |
  |---|---|
  | 0 | VCW |
  | 1 | ALMarg |
  | 2 | AWidth |
  | 3 | APointer |
  | 4 | AScan |
  | 5 | Modes |
  | 11 | BLMarg |
  | 12 | BWidth |
  | 13 | BPointer |
  | 14 | BScan |
  | 15 | CursorX |
  | 16 | CursorLo |
  | 17 | CursorHi |

  - VCW bits: VSync = 2, VBlank = 4, OddField = 1 (the code toggles that bit).
  - AScan/BScan item size: Size1 = 1, Size2 = 2, Size4 = 4, Size8 = 10. Resolution is shifted left 4. AltoPolarity = 4 << 4.
  - Modes: A8B2 = 1, BBypass = 2, ABypass = 4, 24Bit = 12.
- **Margins and widths** (HM 6000-6060). B is the blank width and L the left margin in pixels.
  - LeftMargin = −(B + L − 63d), or −(B + L − 68d) on the 7-wire interface.
  - Width = −(W + 255d).
  - CursorX = −(B + X + 226d), or −(B + X + 221d).
  - DispM: LeftMargin = −(B + L − 130d), CursorX = −(B + X + 190d).
- **RAM-load control** for HRam, MiniMixer, Mixer, BMap and CMap (bits << 12): DontKeep = 10, DontWrite = 4, LoadAddress = 2.
- **HRam data**: HalfLine = 1, HBlank = 2, HSync = 4. One entry per 2 pixel clocks defines the horizontal waveform.
- **DHTFlag**: BNextWCB = 4, ANextWCB = 2.
- **DWTFlag**: "1 = set CurWCB, 0 = clear" (A/DisplayMain.mc 90-123).
- **MiniMixer**: the microcode loads an identity map (A/DisplayAux.mc / A/DisplayMain.mc 592-629).
- **DDCStatus** muffler table 25 (HM 6316-6336). MonitorType is muffler 106.

### 4.4 Pixel clock (HM 6053)
- Pixel clock = 312.5 kHz × (241d − M) / (16d − D), where M and D are fields written to VCOClock (360).
- **OPEN:** the exact bit positions of M and D. The figure is garbled.

### 4.5 Timing for the standard monitors (A/DisplayDefs.mc 262-318)

| | Alto-format monitor | "LF" (large format) |
|---|---|---|
| Lines per frame | 875d (fields of 437 + 438) | 897d (448 + 449) |
| Visible lines | 404d per field | (OPEN) |
| VSync | 18d lines | |
| Horizontal total, pixels | 760d | 1440d |
| Visible pixels | 656d | 1072d |
| HSync parameter | 14d | 10d |
| HBlank parameter | 70d | 336d |
| Max width, words | 38d | 64d |

- **Boot-button timing parameters**: MinimumPush = 200d lines (8 ms); MinimumWait = 180d fields.

### 4.6 Wakeups (HM 6148-6242)
- **DHT** wakes up once per scan line.
  - It is dismissed by any NLCB output.
  - It must not block sooner than the 4th instruction after that output (the request drops at t5).
- **DWT** wakes up when a channel FIFO has room for a munch, and is paced by a spacing counter N set by a SIP.
  - The "aWantsDWT" condition is given in the manual.
  - **OPEN:** the exact N value.
  - The DWT loop does `Output_20` together with `IOFetch_` of the next munch (A/DisplayMain.mc 90-123).

### 4.7 7-wire terminal interface and back channel (HM 6066-6144)
- The terminal (DispM / Alto-like terminal) returns **1 bit per scan line** to the Dorado. It is read in the Status register: bit 0 = keyboard data, bit 15 = muffler (A/DisplayAux.mc 8-40).
- Message format: start bit 1, 3 unused bits, 4-bit type, 16-bit body, trailer 200.
- Message types (Table 24, HM 6098-6144) and how AEmu decodes them (A/DisplayAux.mc 147-288):

  | Type | Meaning / destination |
  |---|---|
  | 1 | keyboard word → 177034 |
  | 2 | → 177035 |
  | 3 | → 177036 |
  | 4 | → 177037 |
  | 5 | mouse buttons / keyset → 177033 and 177030 |
  | 6 | mouse deltas (excess-128) added to locations 424 / 425 |
  | 10 | → 177040 |
  | 11 | → 177041 |
  | 17 | boot button |

- **OPEN:** the polarity of the "Terminal Data'" signal. Treat it as active-low on the wire and active-high in the decoded message.

### 4.8 Alto display emulation in AEmu (A/DisplayMain.mc 404-468)
- DCB chain from location 420.
- Cursor at 426/427. Mouse at 424/425. Display interrupt word at 421. Location 431 is the disk command block in the boot path.
- The long-DCB seal is 177423.
- The boot-button state machine (push counting from the terminal) is at A/DisplayMain.mc 288-337.

### 4.9 Speed limits (HM 6408-6481)
These limit bandwidth for some mode combinations. Software rarely depends on them.

---

## 5. Ethernet (3 Mbit/s experimental Ethernet) — tasks EOT 6, EIT 7

Sources: HM 6485-6919; A/EtherDefs.mc 172-229; A/AltoEther.mc.

### 5.1 Basics
- 2.94 Mbit/s, phase-encoded. Cell time 340 ns.
- Clock 23.53 MHz (8× the bit rate). The "Pendulum" period is 16 µs.
- EIT has higher priority than EOT.
- The wakeup is removed when Next = the task (HM 6686-6735).
- FIFOs: 16 × 20 bits each (16 data, parity, control). There are 17 words of buffering. Average service must be within 5.44 µs per word.
- Packet: start bit, then word 0 = dest (8 bits),,source (8 bits), data words, then CRC.
- The receiver delivers the CRC word to the FIFO and then a **status word**, flagged by IOAtten.

### 5.2 Registers
**EData (15)**: output writes the transmit FIFO; input reads the receive FIFO. Receive status word bits:

| Bit | Value | Meaning |
|---|---|---|
| — | 200 | RxCollision |
| — | 40 | RxDataLate |
| — | 10 | RxCRCError |
| — | 1 | RxIncTrans |
| — | 4, 2 | software-only, for Alto emulation |

**EControl (16)** output:

| Bit | Value | Name |
|---|---|---|
| 0 | 100000 | TxCmdEnbl' (0 enables the TX command bits) |
| 1 | 40000 | STxOn |
| 2 | 20000 | STxEOP |
| 3 | 10000 | STxCntDown |
| 4 | 4000 | RxCmdEnbl' |
| 5 | 2000 | SRxOn |
| 6 | 1000 | SRxBOP' |
| 8 | 200 | TestCmdEnbl' |
| 9 | 100 | SLoopBack |
| 10 | 40 | SSingleStep |
| 11 | 20 | SNoWakeups |
| 12 | 10 | SEtherClk |
| 13 | 4 | SCollision' |
| 14 | 2 | SPDInput |
| 15 | 1 | SReportCollisions |

**EControl (16)** input:
- Left byte: the host address (from jumpers).
- Right byte: RxOn 200, TxOn 100, LoopBack 40, TxCollision 20, NoWakeups 10, TxDataLate 4, SingleStep 2, TxFifoPE 1.

### 5.3 Wakeup rules (HM 6686-6735)
- **EIT** wakes up when the receive FIFO is non-empty (with enough words) or at end of packet / status.
- **EOT** wakes up when the transmit FIFO has room, and when the countdown (backoff) timer expires (STxCntDown).
- Both wakeups are removed by Next = task.
- Mufflers 120-177 (system DMux 2120-2177) are listed at HM 6787-6842.

### 5.4 Microcode (A/AltoEther.mc)
- Alto-emulated Ethernet control block at 600 (EPLoc .. EHLoc).
- Backoff uses CountDown.
- Enforces a minimum packet spacing.
- Microcode random-number generator.
- Pilot Ethernet: M/PilotEther.mc.

### 5.5 Emulator note
Map transmitted packets onto a host transport, for example 3 Mbit-over-UDP as used by ContrAlto/IFS emulators. Receive status needs only CRC-OK. Pup boot (section 9.6) depends on this.

---

## 6. Junk task, event counters, GenIn/GenOut (HM 6923-7029; A/Junk.mc)
- The junk wakeup fires every 32 µs. The task number is OPEN: 1 per HM, 2 per microcode; use 2.
- `AckJunkTW_B` (FF256 = 104): writing B[15] = 1 acknowledges and re-enables the wakeup.
- The Alto real-time clock is generated by a DDA in Junk.mc 37-95:
  - 38.095 µs ticks, delta 0.84.
  - Constants 65 and 141217.
  - VM 430 holds the high word (the Alto RTC at 430).
- Event counters:
  - `InsSetOrEvent_` = FF256[130]
  - `EventCntB_` = FF256[131]
  - `B_EventCntA'` / `B_EventCntB'` read them (L 714-760).
  - Event selection: HM 6971-6990.
- GenIn / GenOut is a general-purpose 16-bit I/O port on the processor (HM 6923-7029). OPEN: register details; it is not used by the standard emulators.
- **OPEN:** how PrincOps (Mesa/Cedar) keeps its real-time clock. It is probably also Junk-driven (M/ sources not fully traced).

---

## 7. Errors and halts (HM 7033-7116, Table 27)
Error sources:
- RAMPE (RM/STK parity)
- MdPE (memory data)
- IMrhPE / IMlhPE (control store right / left half)
- IOBPE (IOB parity on Pd_Input)
- MemoryPE

Each error source has an enable bit, set by the "0077" manifold command in Initial (section 9.4). An enabled error halts the processor. The baseboard and Midas see the halt. Emulator: on an enabled parity error, stop and report. A software emulator can normally never produce one, except IOBPE from `Pd_Input` on a nonexistent device. That case should probably raise the error when enabled (HM 4581-4593).

---

## 8. Baseboard microcomputer

### 8.1 Hardware (R/doradoio.mdefs 1-143; MIDAS 2296-2360; DBG)
- A 6502 with 6532 RIOT chips.
- Memory:
  - RAM 0-777 (0-1FF hex).
  - ROM: 4 × 2716 EPROMs at F000 / F800 / C000 / C800 (BOOT80; Rev A/B EPROM positions in BOOTIMPL).
  - MIDAS says ROM occupies 140000-177777 octal (C000-FFFF).
  - Internal registers occupy roughly the first 200 bytes of RAM.
- **MiscByte** output: LampOff = 80 hex (the green light), Boot' = 40, MCManifold = low nibble.
- **CPReg** (CPRegH/CPRegL): a 16-bit register between the baseboard (or the Alto) and the Dorado processor. The processor reads it as `CPReg` and uses it to stream boot microcode.
- **MCPBus**: the muffler/manifold bus. The baseboard drives manifolds and reads mufflers when the Dorado is not running.
- Uptime counter: 6 bytes in 102.4 ms ticks. TGLITCH records the last power glitch. MSTAT holds voltages, currents and temperatures for 12 boards (MIDAS 2330-2360).

### 8.2 Manifold (DMux control) addresses (R/doradomufman.masm; DBG Table 2)

| Address | Function |
|---|---|
| 0 | parity-error enables |
| 100 | IM control |
| 200-777 | IM test |
| 2200 / 2220 | ClkRate (two halves). ClkRate = 2000 / T. The standard clock setting is StdClockSet = 63 (R/doradoboot.masm). |
| 2240 | RunEnable: EclUp = 10, RunRfsh = 1 |
| 2250-2253 | AEmu uses 2251 / 2253 for TasksOff / IOReset' (A/AEm0.mc). Bits: EclUp, EnableRfPd', IOReset', RunRfsh. |
| 2260 | MicroCom (processor ↔ baseboard message nibble, section 8.4). 2260 clears DM. |
| 2261 | "boot OK" (set by Initial) |
| 2264 | software-boot request |
| 2300 | PowerOn: +10 = +8 V / −5 / 12 V, +4 = disk, +2 = load heads, +1 = −2 V |

DMux block assignments (DBG):

| Block | Device |
|---|---|
| 2000-2117 | Disk |
| 2120-2177 | Ethernet |
| 2200-2377 | Baseboard |
| 2400-2777 | IFU / Junk |
| 3000-3177 | Display |

### 8.3 Boot-button handling by the baseboard (R/doradocontinuous.masm 174-352, Sep 1982)
- The baseboard counts pushes. It waits 1.5 s after the last release.
- Push timing: each push 0.25-2.5 s, pushes at most 1.5 s apart, boot starts 1.5 s after release (BOOT80).
- Actions by push count:

  | Pushes | Action |
  |---|---|
  | 1 | Handled by the Dorado itself (the running microcode sees the button). The software boot. |
  | 2 | StartDoradoAtInitMap: restart the current microcode at IM 1076 (the "InitMap" entry). |
  | 3-6 | CoolBoot: LoadDoradoCode, a full reload of Bootstrap and Initial. |
  | ≥ 7 | Shutdown. |

- Older meanings (OPER79; BOOTDOR, 1979): 3 pushes reloads the Alto-only emulator from the baseboard; 4 pushes powers down.
- BOOT80 meanings: 1 = microcode software boot; 2 = restart the current microcode (zeroes memory, default partition); 3 = full microcode boot; 4 = shutdown.
- **Emulator:** implement the Sep 1982 ROM behaviour, with the push count as a UI action.

### 8.4 Dorado → baseboard messages (R/doradocontinuous.masm)
The processor writes the manifold nibble at 226x (MiscByte MCManifold):

| Code | Message |
|---|---|
| 1 | ACK (boot succeeded) |
| 2 | shutdown if not in debug |
| 3 | alarm shutdown (delay in 25.6 s units, from BMux) |
| 4 | CoolBoot request |

### 8.5 Green-light flash codes (FLASH)

| Flashes | Meaning |
|---|---|
| 1 | normal wait |
| 2 | can't boot |
| 3 | transient power problem |
| 4 | current power problem |
| 5 | power down |
| 6 | over temperature |
| 7 | can't get control from Midas |

### 8.6 LoadDoradoCode, the full boot (R/doradoboot.masm; R/doradobasecodeversion.masm 16-17)
1. Set the standard clock (StdClockSet = 63) and initialize the manifolds.
2. PrepareProcessor:
   - assert IOReset
   - execute 40 no-ops through MIR
   - MCR = 103
   - TaskingOff
   - ALUFM[0] = 25 (the "B" function)
   - IFUReset
3. **Boot0.** A short loader is jammed into IM by the baseboard through MIR at Boot0GoLoc = **7740**. Link = 7740 and CPReg[0] = 1 are set.
4. **Boot1** (the Bootstrap/Initial microcode) is then streamed through CPReg as 17d-byte hunks (section 9.2).
5. Start the processor. Wait about 250 ms for an ACK (manifold message 1). On failure, flash 2.
- InitMap = 1076 is the restart location for 2 pushes.

---

## 9. Boot path (processor side)

### 9.1 Overview (BOOT80; BOOTIMPL)
1. Power-on runs a full boot, about 1 minute including power sequencing.
2. Baseboard → **Bootstrap**:
   - About 50 instructions at IM **7740**, page 77 (B/BootDefs.mc; B/BootstrapMain.mc).
   - Receives **Initial** over CPReg.
3. **Initial**:
   - About 700 instructions (1980) or about 800 (1983).
   - IM 7500, pages 61-75. ReadBB routine at 7700. LoadRam page 76 (B/BootDefs.mc).
   - Initializes the machine, then loads the real microcode (an .eb file) from disk or Ethernet with its internal LoadRam.
4. The emulator microcode starts at its start address (1070 / 1076) and boots the software (Mesa/Pilot boot file, Alto boot sector, ...).

### 9.2 CPReg streaming protocol (B/BootstrapMain.mc; B/BootDefs.mc)
- Each CPReg word carries a tag bit 0 that toggles on every new byte, and the data byte in bits 8:15.
- Dispatch bits 5:7 say where the byte goes:
  - x00 = left half (LH) of an IM word
  - ... = right half / 17th bit
  - 1xx = bad parity
  - OPEN: the full code table is in BootstrapMain.mc. An emulator that hands Initial straight to IM can skip this.
- A hunk = first address + hunk count + bytes + checksum.
- **Emulator shortcut:** load Initial.mb (bootstrap.dm!19_/Initial.mb) or Initial*.eb straight into IM and start at its start address. Emulating the 6502 is not required for booting. OPEN: whether the MB-format Initial.mb or an .eb file is the better source (section 10).

### 9.3 Initial (B/InitialMain.mc, 1982)
In order:
1. Verify the checksum.
2. Load ALUFM.
3. Initialize RM / STK / IFUM parity.
4. Initialize the memory system (map, cache).
5. Notify all tasks.
6. Manifold 2261 = boot OK. 2253 = IOReset off. 0077 = enable errors.
7. Zero 64K words of memory.
8. Start DHT / AHT (a minimal display, B/InitialDisplay.mc: 24 VSync lines per 265 lines), the disk task and the junk task (B/InitialJunk.mc: RTC++).
9. Wait about 100 ms for terminal keyboard messages.
10. Check the **boot parameter**. A software boot leaves STK[1..3] = file number, seal 56623 and checksum (BOOTIMPL).
11. Otherwise read held keys:
    - M = Mesa, S = Smalltalk, L = Lisp, C = Cedar, T = Test.
    - Alternates: RETURN / right-SHIFT / [ / = / T (BOOT80: alternates "[", RETURN, SHIFT).
    - File number = T + 110, i.e. microcode boot numbers 110-114.
12. With no key: **DiskHardMicrocodeBoot** from the Initial region of the disk. If that fails: Ether boot of number 110 (Mesa).

### 9.4 Boot selection: files and numbers
- BOOTIMPL:
  - Boot files 3110-3114 are Mesa, Smalltalk, Lisp, Cedar and Test.
  - Microcode file numbers are 110-114.
  - Default partition 5, or a digit key.
- BOOT80: boot file numbers 3100-3103 (the 1980 numbering).
- **Software boot**: the running microcode writes manifold 2264, then halts. The baseboard restarts Initial, which uses the boot parameter left in STK.

### 9.5 Disk microcode boot (B/InitialDisk.mc; B/InitialSelectMain.mc)
- The Initial-region file is at cylinder 0, head 0, sector 4 (page 4).
- Its label serial number is 064732.
- Its contents are in **.eb format** (section 10.2).
- **InitialSelect** (B/InitialSelectMain.mc) is an Initial variant with entry points 400-406:

  | Entry | Function |
  |---|---|
  | 400-404 | Ether boot of Mesa / Smalltalk / Lisp / Cedar / Test |
  | 405 | Disk soft-microcode boot from the Pilot volume root page |
  | 406 | Overlay |

  - The "P" key forces a disk boot.
  - It loads at 1400.
- Initial .eb variants are built by B/InitialEBMake.cm. In CHM: InitialDiskDorado.eb, InitialAltoMesaDorado.eb, etc.

### 9.6 Ether microcode boot (B/InitialEther.mc)
- Sends a Pup **MicrocodeBootRequest** (Pup type 264) to socket 4. The Pup ID = (1, boot file number).
- The server replies with Pup type 265 packets. Sequence: ID.low starts at 0 and increments per packet. Each packet holds part of the .eb file.
- An empty reply ends the transfer.
- 12 retries, about 4-5 s apart.
- Ethernet header: word 0 = dest,,src; word 1 = 1000 (Pup ethertype).
- **Emulator:** implement a fake boot server that answers type 264 with the chosen .eb file. Or skip this step by loading the .eb directly.

### 9.7 LoadRam (A/LoadRam.mc; BOOT80; BOOTIMPL)
- The emulator microcode and Initial both contain a LoadRam routine.
- It is reached through Alto opcode 61036 (AEmu) or Mesa MISC 3. Software can therefore load new microcode at run time.
- Item types {IM, IFUM, End, RM} (section 10.2).
- IM 7600-7677 is ignored (that is LoadRam itself).
- RM 32-36 must not be loaded.
- At the end it jumps to the start address: 1070 = restart, 1076 = full boot (InitMap).

### 9.8 Emulator start locations (A/ADefs.mc 92-100)

| Name | Address |
|---|---|
| InitMapLoc | 1076 (full boot; same as the baseboard "InitMap") |
| RestartEmulator | 1070 (PrincOps BootOrStartLoc) |
| MBEmulator | 1072 |
| LoadRamPage | 76 |

### 9.9 AEmu boot (A/AEm0.mc)
1. Initialize tasks in a fixed order (InitTasks).
2. ABoot waits about 117 ms for the terminal.
3. The BS key → Ether boot (Alto EtherBoot).
4. Digit keys:
   - 1-5 → Alto partitions 1-5.
   - 6-9 → partitions 16-19 (octal 20-23, i.e. 16d-19d).
5. Disk boot:
   - Puts a command block at 431.
   - Reads Alto sector 0 to memory location 1.
   - Retries, and falls back to Ether boot on failure.
- TasksOff uses manifold 2251 / 2253.

---

## 10. Microcode files and formats

### 10.1 Images present (CHM)
- AEmu.mb, Mesa.mb, Cedar.mb, TriEmu.mb, TriMesa.mb, DSEmu.mb
- AltoMesaDorado.eb, CedarDorado.eb, Initial*Dorado.eb
- doradobaserom.mb
- bootstrap.dm!19_/{Bootstrap.mb, Initial.mb}
- Midas programs (midas.programs!9): DEBUG, CONTROL1, KERNEL, MEMA, MESA, PILOT, CEDAR, LISP, SMALLTALK, ...
- `*.midas` command files run: Reset, Do-it, SetClk 32, then Ld <name>.
- UpdateEmulators.cm fetches Mesa.mb, Cedar.mb and DSEmu.dm.

### 10.2 .eb format (verified with a Python parse of the CHM files)
- **Overhead page**: 256d words. Word 0 = 1; word 3 = probably a date (OPEN); then the name text. OPEN: full semantics.
- Then **4-word big-endian items**. The item type is in the low 3 bits of word 0. Types are IM, IFUM, End, RM (BOOTIMPL). OPEN: the exact type code numbers and IM word packing. Read them from A/LoadRam.mc.
- The **End** item carries the checksum and the start address.
- The sum of all item words is 0 (mod 2^16).

| File | IM items | IFUM | RM | Start | Notes |
|---|---|---|---|---|---|
| InitialDiskDorado.eb!2 | 578 | | | 405 | |
| CedarDorado.eb!6 | 3664 | 256 | 1 | 1070 | |
| AltoMesaDorado.eb!2 | 3768 | 512 | | 1076 | |
| InitialAltoMesaDorado.eb!3 | | | | 406 | followed by 17124 overlay words |

### 10.3 .mb format
- The `file` command misidentifies .mb files as "TTComp archive".
- Mesa.mb starts with blocks beginning 4, n, .... It is the Xerox MicroD "MB" format (memory-tagged data blocks plus symbols, as read by Midas "Ld" / "LdData", MIDAS 1459-1516).
- **OPEN:** not decoded here. See the Dorado Microassembler doc `pdf/_cd8___doradodocs__DoradoMicroAssembler.Press!8.txt` and `scratchpad/mbdump.py` (an existing tool, not reviewed).

### 10.4 Which emulators run on the Dorado
- **AEmu**: the Alto emulator, BCPL/Alto OS. Diablo disks emulated on Trident (A/).
- **TriEmu**: AEmu plus Alto TFS Trident (T/).
- **Mesa / AltoMesa**: Alto-world Mesa (M/AltoMesa*.cm).
- **Pilot Mesa** (M/PilotMode.mc, PilotDisk.mc).
- **Cedar** (M/CedarMesa*.cm, CedarOps.mc).
- **DSEmu**: OPEN, probably the Dorado Smalltalk emulator.
- **Lisp** (Interlisp-D) and **Smalltalk-80** microcode: referenced (file numbers 111/112, Midas LISP / SMALLTALK programs) but their **sources are not present**. OPEN.

---

## 11. Midas / debug interface (DBG 1-620; MIDAS)
- An Alto drives the Dorado through its Diablo printer interface:
  - **DoradoOut** at 177016.
  - **DoradoIn** at 177030.
- Selectable registers:
  - MIR0-3
  - CPReg
  - **Clock**: DAddrBit, ShiftDAddr, ClrReady, GetTLINK, UseCPReg, UseDMD, BaseBAtten
  - **Control**: SetRun, SetSS, ClrStop, StopAtT1, ClrCT, Jam, Freeze, ClrMIR
- DMux: a 12-bit address shifted in serially; 1 bit is read back.
- Alto ↔ baseboard CPReg command protocol: DBG 183-266. DoradoIn decode: DBG Table 1.
- What Midas can do (MIDAS 2296-2360):
  - Select a Dorado.
  - Take or give the muffler/manifold system.
  - Interrupt the baseboard.
  - Pass CPREG and read 8 bits back.
  - Read and write all memories: IMX, IFUM, RM, STK, VM, cache, map, ...
  - Load .mb files (Ld / LdSyms / LdData), single-step, set breakpoints (bad parity in IM), run tests.
- While SetRun is true, the Dorado controls the manifold system and neither Midas nor the baseboard can access it (MIDAS 2348-2360).
- **Emulator:** a "Midas-lite" debugger (load .mb, examine and deposit, step) is the natural equivalent. Emulating the Alto ↔ printer-port protocol is not needed.

---

## 12. OPEN items (consolidated)
1. Junk task number: 1 (HM 6935) or 2 (ADefs.mc, Junk.mc).
2. Task 1 identity: CON (HM) or AUT (ADefs.mc).
3. Disk drive-tag field: a 5-bit drive number (HM) or select bit 11 + 4-bit drive (DiskDefs.mc).
4. Disk format-RAM field-by-field mapping. The HM figure is garbled; Pilot values are known.
5. Full KSTATE muffler order and DiskControl input semantics.
6. Diablo head mapping: the comment says +1, the code says −1 (AltoDiabloDisk.mc).
7. Display: bit positions of M/D in VCOClock, of the DispM Mixer / PixelClk / MapIn fields, and DWT spacing N. VSync/VBlank location (Statics or VCW).
8. Polarity of "Terminal Data'".
9. 7-wire terminal microcomputer timing details.
10. Exact fast-I/O latency per cycle.
11. GenIn/GenOut register details. Real-time clock under PrincOps.
12. 1983 DoradoBooting.press section 1 is missing (empty extraction).
13. .mb format not decoded. .eb overhead-page semantics and item type codes are only partly known.
14. CPReg dispatch code table (only needed for a 6502-accurate boot).
15. Lisp and Smalltalk microcode sources are absent. DSEmu identity.
16. Real Dorado disk image dumps: none located.
