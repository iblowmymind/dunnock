# Darkstar: what it does not emulate, only partly emulates, or gets wrong

Source reviewed: Darkstar v1.1.9.0 (`D/readme.txt`, `README.md`, `D/Notes/{IOP,Ethernet,8085 code annotation}.txt`, every `.cs` file under `D/` grepped for TODO / not implemented / stub / unsupported / "assume" / "hack" / "inexact", plus `D/IOP/Source/SysDefs.asm,v`, `D/IOP/Source/BootDefs.asm,v`, `D/IOP/Source/AltBoot.asm,v` and `D/CP/Source/SAx000Initial.mc,v`, which are Xerox's own sources shipped in the Darkstar tree). Local copy: `/tmp/claude-0/s/981414436465/scratchpad/darkstar-main/`.

Tags: **[S]** Darkstar states it (readme, Notes or a code comment), **[C]** visible in code only (no comment says so), **[I]** inferred by comparing with the hardware documents. "Dunnock" column compares with `src/machine/dandelion/*.rs` as of branch `feature/ecstatic-lovelace-nmkqi9`: **same** = Dunnock has the same gap, **better** = Dunnock does it, **n/a** = emulator-framework item.
`readme` line numbers are for `D/readme.txt` (`README.md` carries the same text, 1-2 lines later; section numbers are identical).

## 1. Things Darkstar says outright are not emulated

| # | Item | Darkstar citation | Dunnock |
|---|---|---|---|
| 1 | Serial ports (the RS232C port, and with it the RS366 auto-dialer; the Z80-SIO board option) | readme 1.2 "What's Not", lines 27-31: "Serial ports". `Notes/IOP.txt`: "Z80-SIO for RS232C/RS366 (?? not present on PCB...)"; SIO ports 0x98-0x9B and RS366 0x9C are in the notes' port list but no device is registered in `IOP/IOPIOBus.cs` (unhandled reads return 0x00, writes are logged only; lines 70-90). | **better.** With `[serial] rs232` set, the communications option is fitted: a Z80-SIO (Dunnock's 8274 model, register-compatible) at 98-9B, channel A to the host link, interrupt on RST6.5 and E9 bit 2. RS366 (9C) still absent. Without a link the ports read 0 as before. |
| 2 | The LSEP printer interface (option board "OPT" LSEP section, ports 0x90-0x97) | readme 1.2, lines 27-31. `CP/CentralProcessor.cs:1049-1050`: `PCtl<-` "Assume this is for the LSEP controller; docs are thin" and logs "unimplemented" (it only wakes/sleeps the Refresh/LSEP task 3). | **partly better.** `PCtl<-` wakes task 3 and, with `--print-server`, fakes the LSEP wakeup chain with a timer (`cp.rs` `pctl`/`printer_wake`); the LSEP command UART (90/91, status repeated at 92; E9 bits 01 Tx / 02 Rx) now exists with DSR low and nothing answering, as with no engine connected (`DUNNOCK_LSEP_LOG` logs what software sends); still no video shifter and no engine: the Raven engine's command protocol is undocumented in every source found and would have to be read out of the IOP's LSEP code. |

## 2. Known issues Darkstar lists

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 3 | Speed throttling not implemented on Unix | readme 7.0 Known Issues, lines 570-576 | n/a (Dunnock has its own throttle) |
| 4 | SDL forced to software rendering on Unix | readme 7.0, same lines | n/a |
| 5 | RTC power-up diagnostic fails (flashing MP 0323/0007) when the emulation is not running at 100% speed ("Throttling" off or host too slow); Rigid alternate boot avoids it | readme 3.3.3 item 5 (lines 352-360) | **same** [I]: the TOD tick is host-timed in Darkstar (`IOP/TODClock.cs:78`) but scheduler-timed in Dunnock (`Ev::TodTick` 1 s), so Dunnock is deterministic relative to guest time; the guest RTC test still depends on CP speed being right. |
| 6 | New unformatted rigid disk hangs the installer / the diagnostic's Fault Analysis ("Fatal error: Microcode"); you must STOP, `Logon Xerox/wizard` and `Format` | readme 3.3.3 item 2 (lines 289-345) | **better**: new packs are created already formatted, word-for-word as the Storage Diagnostic 8.0 Format command leaves them (`dandelion/format.rs`), so no diagnostics run is needed. The hang itself is real hardware behaviour [I]. |
| 7 | MP 937 hang in ViewPoint boot if TOD invalid / post-Y2K dates | readme 3.3.3 item 4 (lines 346-351) | **same** (`TodMode` options mirror Darkstar's). |

## 3. Hardware Darkstar does not implement (documented by it only indirectly)

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 8 | Trident (80/300 MB) rigid disks. Darkstar's AltBoot enum has `DiagnosticTrident1..3` (`IOP/MiscIO.cs:45-47`) but no Trident controller or drive exists; readme 1.1 lists only "10, 40, or 80mb hard drives (SA1000 interface)". Trident microcode is in the tree (`CP/Source/TridentDLion.mc,v`, `TridentBootDLion.mc,v`, `TridentInitial.mc,v`). | readme 1.1 line 21; `MiscIO.cs:35-48` | **same**: Dunnock offers AltBoot 7-10 (Trident diagnostics, head cleaning) but has no Trident hardware. |
| 9 | SA4000 / "29 MB" rigid disk (Xerox 29MB console). IOP boot source names it (`BootDefs.asm` `BootSA4000`), disk microcode distinguishes SA4000 from SA1000/Quantum (`SAx000Initial.mc,v`, `SA4FindSect`, `SA4000HeadCount`). Not in Darkstar's drive list (SA1004/Q2040/Q2080 only, readme 10.0 lines 606-625). | `D/IO/SA1000.cs`; readme 10.0 | **emulated**: `DriveType::Sa4008` (202 x 8 x 28 x 320 words), SA4000 status line, sector pulses, any-mark sync; diagnostics Fault Analysis passes, VP installer partitions. |
| 10 | Alto Parallel Peripheral Interface ("Alto umbilical", ports 0x80-0x83) and Burdock debugging interface; keyset (port 0xE0 per Notes) | `Notes/IOP.txt` lists `$80-$83 - Alto PPI` and `$E0 - Keyset (read?)`; not registered in `IOPIOBus` | **same.** |
| 11 | Magnetic tape controller (hardware manual section 8.0; CP microcode `magtape.mc,v`, `MoonMagTest.mc,v`) | not mentioned by Darkstar; no code | **same.** |
| 12 | i8253 timer except channel 1 (keyboard tone): "we don't actually emulate the i8253" | `IOP/MiscIO.cs:126-133` (timer mode write ignored) | **same**: `0x8d` tone load only, `0x8f` ignored (`devices.rs misc_write`); timer channels 0/2 (0x8C, 0x8E, baud/time counters, LSEP timer 0x94-0x97) absent. |
| 13 | Printer port (character printer, i8251-like at 0x88/0x89): "Stub implementation ... just enough to get the rigid diagnostic set to pass" | `IOP/Printer.cs:34-36, 76-101`; `MiscIO.cs:283` `/* TODO: disabled until it can be completed */` for the Tx/Rx request bits in 0xE9 | **better**: `Usart` (`iopdev.rs`) is a real-ish i8251 with the 0xE9 bits wired; its output goes to the host link `[serial] dce` (default `printer`: a draft printer whose pages go to the PDF print pipeline) and is echoed on the console in headless runs. |
| 14 | Keyboards other than the standard US layout ("TODO: How to deal with international arrangements?"); the bitsavers dumps show at least three 8039/8048 keyboard types (Type 1 GI, 1108 LP Cherry, Kiku serial Cherry) | `IOP/Keyboard.cs:36-41` | **same**: one fixed `key_code` table (`mod.rs`). |
| 15 | Memory above 768 KW. Darkstar removed a 1 MW option as "never a shipping configuration" (readme change history v1.0.0.1, line 690). Configurable 128..768 KW in 128 KW steps (`Configuration.cs:95-100`). The service manual documents an XSIS 1108 MCC-P2 board giving 3584 KB (see `8010-hardware.md`), i.e. well above 768 KW. | readme 1.1 line 18, 4.1; `Configuration.cs:95-101` | **emulated**: 128..1792 KW; above 1 MW, MAR<- takes a 21st real-address bit from RH (`cp.rs` `rh_mask`). |
| 16 | Extended control store (CP-E, `Bank<-`): readme 1.1 says "Standard ... CP with 4KW of microcode store" | readme 1.1 line 15; `CP/CentralProcessor.cs:360-361` throws `NotImplementedException("Bank<- not implemented.")` | **same gap, softer failure**: `cp.rs:279-281` makes `Bank<-` a silent no-op with the comment "a Daybreak function; a no-op on the 4K-word DLion" (which the CP-E service documents suggest is wrong for CP-E; see `8010-hardware.md`). |
| 17 | `EnterKern` (fY function) | `CentralProcessor.cs:729` throws NotImplementedException | **same** (silently ignored; not decoded in `cp.rs` fY switch). |
| 18 | `POData<-` (output port for the LSEP/parallel option) | `CentralProcessor.cs:1077` throws | **same** (ignored: `cp.rs:479` "POData / invalid"). |
| 19 | `KCmd<-` and `KStrobe` on the disk controller | `IO/ShugartController.cs:197-199` ("KCmd<-... unimplemented"), `:220-222` ("KStrobe unimplemented") | **same** (`cp.rs:478` "KCmd: unused by the SA1000 controller"). These belong to the Trident controller [I]. |
| 20 | Control-store parity errors: "Not implemented, probably will never be" | `CentralProcessor.cs:1439-1440` | **same**: `CSParError` input is hard-wired inactive (`devices.rs` 0xEF `0x08`). |
| 21 | ECC: syndrome not computed ("no plans to emulate faulty memory"); syndrome bits in MStatus not set ("TODO: set syndrome bits") | `Memory/Memory.cs:101-106`, `Memory/MemoryController.cs:139` | **same** (`memory.rs`: only invert-check-bits diagnostic trick; no syndrome, no single-bit correction). |
| 22 | Xbus timing restrictions (Hardware Manual 2.3.8): partial-ALU-bit validity not modelled, so microcode that is wrong on real hardware may work | `CP/CentralProcessor.cs:244-257` | **same** (not modelled). |
| 23 | Error-trap priority ("Smaller values have priority over larger") is a TODO | `CentralProcessor.cs:1444` | Dunnock implements the compare (`cp.rs signal_error`) but only three trap kinds (MemoryError, Stack, IbEmpty) and no parity. |

## 4. IOP (8085) and IOP-side devices

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 24 | 8085 TRAP and INTR not implemented; only RST5.5/6.5/7.5 can be raised | `IOP/i8085.cs:236` ("TRAP and INTR are not implemented"), `:101,125` (other types throw) | **better**: `cpu/i8085.rs` has TRAP, INTR, RIM/SIM, SID/SOD, undocumented opcodes. |
| 25 | DAA throws "not implemented yet" | `IOP/i8085.cs:650` | **better** (`i8085.rs:555`). |
| 26 | Invalid 8085 opcodes throw | `i8085.cs:821` | **better** (undocumented opcodes implemented). |
| 27 | SOD serial output "not used by IOP" | `i8085.cs:1408` | n/a |
| 28 | Only the floppy raises an interrupt (RST7.5). RST5.5 (CPAttn / MouseHalt / Burdock, "Do no other devices actually cause interrupts?" in `Notes/IOP.txt`) and RST6.5 (RS232C) are never raised; everything else is polled through 0xE9 | `MiscIO.cs:269-275`; `FloppyController.cs:1159` is the only `RaiseExternalInterrupt`; `Notes/IOP.txt` "Interrupts" | **better**: RST5.5 follows CPAttn (`dandelion/mod.rs` `step`); RST6.5 and the 0xE9 bit 3 misc request are still never raised. |
| 29 | DMA controller: Verify transfers and Auto-Load not implemented; channels 2 and 3 unused (channel 2 = "Dma Test", port 0xD0 test register just stores the value) | `IOP/DMAController.cs:215, 280`; `Notes/IOP.txt` "DMA:"; `MiscIO.cs:222-229` | **same**: verify (kind 0) is a no-op, autoload bit ignored (`iopdev.rs Dma8257`). |
| 30 | TOD clock "not particularly accurate" (host `Timer`, 1 s); TOD "Set" access mode has no handling ("anything need to be done here?"); unknown clock bit throws | `IOP/TODClock.cs:78`, `:164`, `:224` | **better/different**: scheduler-timed tick; Set mode handled bitwise (`iopdev.rs TodClock`). Power-loss flag handled. |
| 31 | Debugger "extremely crude" | readme 5.0; `Debugger/*` TODOs | n/a |

## 5. Floppy (WD FD1797 + IOP external state register)

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 32 | FDC commands not implemented: Read Sector Multiple, Write Sector Multiple, Read Address, Read Track (handler `default:` throws `NotImplementedException("FDC command ... not implemented")`). Implemented: Restore, Seek, Step[In/Out][Update], Read/Write Sector (single), Force Interrupt, Write Track | `IOP/FloppyController.cs:566-646` | **better**: all of them are implemented (`fdc.rs`). |
| 33 | FDC data is "always ready" (DRQ held high; no DATA LATE/lost-data errors) | `FloppyController.cs:108-112, 142` | **same** [I] (sector-level model). |
| 34 | 1:1 interleave only ("TODO: ... recording the interleave written by Write Track") | `FloppyController.cs:40-41` | same [I]. |
| 35 | Write Track with more than one sector size per track throws; header CRC and sector IDs not verified, only physical vs FDC track counter compared | `FloppyController.cs:1050-1052`, `:878-883` | similar [I]. |
| 36 | Only 500 kbps FM and MFM tracks are compatible with the FDC; any other IMD recording mode sets CRC error | `FloppyController.cs:759-767` | similar [I]. |
| 37 | Force Interrupt only used by FDCTest, "doesn't actually use the interrupt facilities"; FDC-test undocumented INDEX behaviour emulated by a hack | `FloppyController.cs:845-850, 1262-1270, 516` | n/a / same |
| 38 | IMD: cylinder and head maps unsupported (throws); compressed sectors never written back ("TODO: ... Compressed sectors"); only IMD supported at all (no raw/DMK) | `IO/FloppyDisk.cs:307-312, 380-384`; readme 3.3.1 line 228 | **better**: IMD and DMK readers; always writes IMD (`media/floppy.rs`). |
| 39 | WP / single-sided status not updated at disk insertion ("TODO: update WP, SS bits, etc."); index pulses "inaccurate and unused", index interval 250 ms "slowed down" from the real 200 ms (300 rpm) | `IO/FloppyDrive.cs:125, 145-153, 182-183` | same [I] (`INDEX_INTERVAL_NS = 250 ms`, `fdc.rs:10`). |

## 6. Rigid-disk controller (HSIO "Shugart" section)

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 40 | CRC is not calculated: a fixed dummy (header/label/data CRC = 0x2BEEF in the image format, written/verified as a "known value"); microcode cannot read the CRC | readme 10.0 ("currently always a dummy value of 0x2beef"); `IO/ShugartController.cs:520-534` | **same** (`FAKE_CRC = 0x2beef`, `disk.rs:24`). |
| 41 | Boot-microcode write pipeline "Hack": zero is enqueued if the microcode didn't prime the pipeline | `ShugartController.cs:572-582` | [I] same behaviour class. |
| 42 | `ClrKFlags` wake-up handling guessed ("TODO: figure out exactly what this works out to...") | `ShugartController.cs:203-216` | same [I]. |
| 43 | Seek time fixed at about 50 ms ("approximate"); drives of type Invalid assumed SA1004 geometry but always Not Ready | `IO/SA1000.cs:192, 381` | Dunnock `SEEK_NS = 25 ms` (`disk.rs:20`). |
| 44 | Image format is a word-level track dump (one 24-bit word per disk word incl. address-mark/CRC type flags), not sector data, because the controller is microcoded; sector positions are decided by the microcode of the OS | readme 10.0 | **same format** (Dunnock reads/writes Darkstar-compatible packs). |

## 7. Ethernet

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 45 | "The Ethernet hardware is not well documented; no official docs exist" (notes gleaned from source and experimentation) | `Notes/Ethernet.txt` line 1 | Dunnock uses the same behaviour model (`ethernet.rs` header: "Darkstar's loopback diagnostics"). |
| 46 | Open questions in the notes: how loopback works (FIFO not cleared in loopback; LocalLoop feeds transmitter into receiver and stops IPG), "What raises Purge" (EStrobe in c2), how odd-length packets are denoted (earlier schematic has an OddLength bit in EOCtl, later one does not), when CRCs are generated, transmit buffering | `Notes/Ethernet.txt` "Transmission", "Receiving" | same. |
| 47 | Loopback handled by a "hack": the receive is delayed so it never overlaps transmit, avoiding the real hardware's "mysterious state machines" for the shared FIFO | `Ethernet/EthernetController.cs:654-662` | same (`RX_LOOPBACK_NS`, `ethernet.rs:13`). |
| 48 | Underruns not generated: "TODO: does this cause an underrun?" (empty FIFO read), "This should likely cause an underrun and the operation should be aborted" (input FIFO full), EStrobe with no data latched logged as "not actually an underrun case" | `EthernetController.cs:292, 366, 784` | same [I]. |
| 49 | Needs WinPcap/libpcap or a Dodo NetHub; MAC doubles as the licensing Host ID | readme 1.1, 2.0, 4.1-4.2 | n/a (Dunnock has its own net layer). |
| 50 | Fixes in history: receiver "now works reliably" (v1.0.0.1), packets > 56 bytes received incorrectly before v1.1.9.0 | readme 12.0 lines ~655-695 | n/a |

## 8. Display, keyboard, other

| # | Item | Citation | Dunnock |
|---|---|---|---|
| 51 | Border-stipple phase is *measured* per field and corrected by a hard-coded `_borderPhaseAdjust = 2` constant; comment: "guest- and OS-dependent, so it must be measured rather than assumed" (fixed in v1.1.9.0 "fix to display for border pattern lines") | `Display/DisplayController.cs:163-176, 296-312`; readme 12.0 | **same** (`display.rs` copies the same capture logic, `+ 2`). |
| 52 | Only one monitor model (17" large-format display) and no colour/other displays (none exist for the 8010 in the documents) | n/a | same. |
| 53 | Display "slow phosphor" is optional, cosmetic | readme 4.3 | present (`frontend/window.rs`). |
| 54 | Alternate Boot menu omits `HeadCleaning`: the loop is `for (v = None; v < HeadCleaning; v++)` although the enum and `AltBootMode` config accept it | `UI/DWindow.cs:554`; `IOP/MiscIO.cs:35-48`; readme 6.0 AltBootMode list | **better**: Dunnock's menu includes head cleaning. |
| 55 | IOP/CP clock ratio approximate: "This is inexact and that's probably good enough on average." `_cpCyclesPer8085Cycle = 2.43 * 2.0` is truncated to 4 by an `(int)` cast before the multiply | `System.cs:273, 342, 406` | **same value**: `CP_PER_IOP_T = 4` (`mod.rs:30`). The IOP schematic shows a 6.00 MHz oscillator for the 8085 (3 MHz internal, 333 ns T-state = 2.43 CP cycles) - see `8010-hardware.md`. [I] both emulators run the IOP about 1.6-1.7x slower than hardware; check before trusting timing-sensitive IOP delays. |
| 56 | Scheduler time base 137 ns (approximately one CP cycle) | `Scheduler.cs:164` | same (`CP_CYCLE_NS = 137`). |
| 57 | 78 fields/sec = ~100% speed (display field rate) | readme 3.1.2 | Display field rate from the display memo: 38.7 frames/s x 2 fields (see `8010-hardware.md`). |

## 9. Gaps in Darkstar visible only against the Xerox documents (Darkstar does not mention them)

All [I] unless a citation is given; Dunnock has the same gap unless noted. Document keys as in `8010-hardware.md` section 0.

| # | Item | Evidence | Dunnock |
|---|---|---|---|
| 58 | Display-bank interference: a task touching the low 64 KW bank while the display reads it is suspended (Wait); emulator bandwidth falls 47% while the display is on | HWREF 2.5.6.5 p. 39; MEM p. 3; OVER p. 3. No `Wait` in `CP/CentralProcessor.cs`, `Memory/*` | same |
| 59 | Extended 10-click round (Trident / HSIO-LD) | HWREF 2.5.6.2 p. 35-36. `CentralProcessor.cs` has the 5-click table only | same (`cp.rs task_switch`) |
| 60 | `Bank<-` is a real CPE function (single bank register, emulator only, I/O forced to bank 0), not a Daybreak-only one | CPE p. 3-4; microcode sources in the tree (`ExtraBanksKernel.mc`, `MultiBankStartMesa.mc`) | Dunnock treats it as a no-op with a misleading comment (`cp.rs:279`) |
| 61 | Real memory configurations (64, 192, 256, 384, 512, 640, 768 KW; 1792 KW with MCC-P2); Darkstar offers 128-768 KW in 128 KW steps | HWREF p. 48; PSVC Table 4-1/4-2 | same |
| 62 | MStatus single-error bit and syndrome (bits 0-6), MCtl inhibit-correction bit | MEM p. 4; Darkstar sets only double-error bits | same |
| 63 | 60 Hz line-derived TOD seconds; battery-backed clock (disabled on later hardware) | HWREF p. 4; MPANEL | host/scheduler 1 Hz |
| 64 | AltBoot codes 7-9 (Trident) and 10 (head cleaning) exist in the enum but head cleaning is not in the menu and nothing implements the routine | `MiscIO.cs:35-48`, `DWindow.cs:554`; ALTBOOT | **better**: Dunnock offers 7-10 |
| 65 | IOP DIP switch 2 ("floppy present") not modelled | BOOTDEFS `ErrorNoFloppy`; PSVC MP 0064/0083 | same |
| 66 | RST5.5 (CPAttn / MouseHalt) and RST6.5 (RS232C) wiring; interrupt-request bits 0x08 (misc timer) and the LSEP pair | SCH-IOP sheets 1, 14; SYSDEFS | same |
| 67 | Floppy index period (200 ms at 300 rpm) | Darkstar slows it to 250 ms on purpose (`FloppyDrive.cs:182`) | same (250 ms) |
| 68 | Hardware that existed but is in neither emulator: SA4000/SA4008/SA4104 disks, Trident T-80/T-300, magnetic-tape controller, Alto PPI/umbilical, Burdock, DES, CPE-FP parallel port, Z80-SIO RS232C/RS366, character-printer port beyond a stub | HWREF pp. 4-5, 72, 93; PSVC Tags 3, 27, 28; SYSDEFS | same (Dunnock adds LSEP wake chain and a TTY USART) |
| 69 | Darkstar's Ethernet notes say there is no official documentation; HWREF p. 5 describes the controller (20 MHz phase encoder, PLL decoder, 16-word FIFO, 9.6 us / 51.2 us counters, loopback with a 15-word packet) and SCH-OPT sheets 1-10 are the schematics | HWREF p. 5; SCH-OPT TOC | usable for tightening underrun/collision behaviour |

## 10. Summary

Darkstar's own explicit list of non-emulated hardware is just two items: **serial ports** and the **LSEP printer interface** (readme 1.2). Everything else above is discoverable only by reading the code or the Xerox sources: no Trident, no SA4000, no tape, no Alto PPI/keyset/Burdock, no RS366, no extended control store or >768 KW memory, no ECC/parity, partial FDC, partial DMA, stubbed printer port, one RST line.

Dunnock has the same gaps for items 1, 8-23, 28, 29, 32-37, 40, 42, 45-48, 51, 55 and 58-69, and fixes 24-26 (8085 completeness) and 38 (floppy image formats). Dunnock adds a partial LSEP wakeup emulation (`--print-server`, item 2) and a USART at the printer port (item 13). The items that matter most for running real software are collected at the end of [8010-inventory.md](8010-inventory.md).
