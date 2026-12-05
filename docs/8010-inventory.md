# Xerox 8010 hardware inventory with Dunnock status

One-stop checklist. **Status**: **emulated** = present and functionally modelled, **partial** = present with known simplifications or only some modes, **missing** = no model (accesses read 0 / are ignored). Citation shorthand as in [8010-hardware.md](8010-hardware.md) section 0 (HWREF = Dandelion Hardware Manual Rev 2.2, printed page numbers; SYSDEFS/BOOTDEFS/SAX = Xerox sources in the Darkstar tree). **[S]** stated, **[I]** inferred, **[O]** observed in a file. "Darkstar" column in brackets when it differs from Dunnock.

Dunnock files: `src/machine/dandelion/{cp,devices,disk,display,ethernet,fdc,iopdev,memory,mod}.rs`, plus `src/cpu/i8085.rs`, `src/media/floppy.rs`, `src/config.rs`.

## 1. Boards, backplane, cabinet
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| Backplane | 6 slots (IOP 1, OPT 2, CP 3, HSIO 4, MCC 5, MSC 6), 2 x 100-pin AMP #530826-3 per card, 11 x 14 in cards | HWREF pp. 95-97 [S], p. 6 [S], PSVC PL4.2 [S] | n/a (no board-level model) |
| Cabinet | 12 x 25 x 28 in wheeled; rocker power switch under front cover; MP + 2 buttons | OSD p. 261; HWREF p. 6 | n/a |
| Power supply | +5/-5.2/+12/-12 V, "Power Normal" signal, power-fail flip-flop (PSVC 6.28), PowerFailed bit in EF | HWREF p. 95; PSVC ch. 6; SYSDEFS | partial: PowerFailed flag (`tod.power_loss`) only |
| Fans / AC distribution / line filter | processor + power-supply fans, 50/60 Hz variants (RX) | PSVC 3.2, 3.5, 3.9 | n/a |

## 2. Central processor (CP board)
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| ALU | 4 x AM2901, 16-bit, 25S10 barrel rotator (rot 0/4/8/12), look-ahead, page-carry | HWREF 2.3; SCH-CP sheets 1-2 | emulated (`crate::cp::Alu`) |
| Control store | 4K x 48 writable, IOP read/write via ports F8-FF, TPC/TC array | HWREF 2.5.6.7 p. 40; OVER 4 | emulated (`cs`, `iop_port_*`) |
| CS parity | parity bit per word, `CSParErr` input, kernel entry | OVER 4; HWREF p. 39; SCH-CP sheet 23 | missing [Darkstar throws; "probably never"] |
| Registers | U (256 words), RH, stackP (14 words), pc16, Link x8, Mint, IB (3-byte) | HWREF 2.3.3-2.3.7 | emulated |
| Tasks 0-7 | Emulator, Display/LSEP/MagTape, Ethernet, Refresh, Disk, IOP, IOP-CS address, Kernel | HWREF 2.5.6.1 p. 35 | emulated |
| Click rounds | standard 5-click round (Ether, Disk, IOP, Ether, Disp/Refresh) | HWREF 2.5.6.2 p. 35-36 | emulated |
| Extended 10-click round | even/odd rounds for Trident (HSIO-LD) | HWREF p. 35-36 | missing |
| Display-bank wait | clicks suspended when a task touches low 64K while display reads it; -47% emulator bandwidth | HWREF 2.5.6.5 p. 39; MEM p. 3 | missing |
| Xbus timing limits | partial-bit validity rules (2.3.8) | HWREF 2.3.8 | missing (naive) |
| Kernel entry | `EnterKernel`, IOPWait, CSParityError | HWREF 2.5.6.6 | partial: IOPWait and ExitKernel; EnterKernel not decoded |
| Error traps | memory error, stack error, IB-empty, CS parity; EKErr priority | HWREF 2.5.5.2 | partial (3 of 4) |
| CPE (extended CP) | 16K control store via single Bank register (`Bank<-`), DES chip AmZ8068 + instructions, parallel port (planned/CPE-FP) | CPE pp. 1-4; PSVC Tags 25, 27 | missing (`Bank<-` is a silent no-op) [Darkstar throws] |
| Burdock | CP debugger run from a second Dandelion over Alto umbilical; overlay programs to the Kernel | CPE p. 4; BOOTDEFS | missing |

## 3. Main memory (MCC + MSC)
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| Word format | 16 data + 6 SEC-DED check bits | MEM p. 3; HWREF p. 48 | partial (data only; check bits as per-word flag) |
| Sizes | 64K, 192K, 256K, 384K, 512K, 640K, 768K words (and XSIS up to 1792K words with MCC-P2); real address max 1,048,576 | HWREF p. 48; PSVC Tables 4-1/4-2 | partial: 128-1792 KW in 128 KW steps (above 1 MW with a 21st RH address bit); 192K/64K not selectable |
| Low 64K display bank | dual-ported: CP + display; uncorrected display reads | MEM pp. 1-3; DISP p. 11-12 | partial (display reads `peek`; no contention) |
| Map | `MapRef`, 22-bit (MCC, 16K-word map) / 24-bit (MCC-X, 64K map) virtual | MEM p. 1, 4; HWREF p. 3 | emulated by microcode (map lives in RAM) |
| MStatus | syndrome bits 0-5, single error 6, double error 7, per-task log 8-15 | MEM p. 4 | partial: double error + task log only |
| MCtl | clear error log (bit 4, Pt0-2), invert check bits A-F, inhibit correction (15) | MEM p. 4 | partial: invert-check-bits diagnostic trick; no correction/inhibit semantics |
| Refresh | 128 cycles / 2 ms (256 recommended), RAS-only, Refresh task or Display task | MEM p. 3 | not needed (no decay) |
| Chips | MK4116-2 16K x 1, or 64K x 1 | DISP p. 12; HWREF p. 48 | n/a |
| Parity/ECC fault injection | diagnostics write inverted check bits | MEM p. 4 | partial (as above) |

## 4. High-speed I/O board (HSIO): clocks, display, Shugart disk
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| 51.04 MHz crystal | cycle 137.14 ns, click 411 ns, round 2.057 us, line 28.8 us | CLK p. 1; DISP p. 8 | emulated (137 ns tick, 28.8 us line) |
| Display controller | DCtl (On, Blank, Picture, Invert, Odd, VSync, CCF'), 16-entry control FIFO, DBorder, 16-word data FIFO, 210-state output machine | DISP pp. 1-12 | emulated (`display.rs`; FIFO and border; no hardware-level FIFO underflow) |
| Display raster | 1024 x 798 active + 32 border lines/bits per side, 897 lines x 1088 bits, 38.7 fps, interlaced | DISP p. 1, 6 | emulated (1088 x 860 buffer) |
| Monitor | 17" P40 white phosphor, Ball Bros or Philips, intensity lever, 12.8 x 10 in | HW88 p. 2-2; DSVC | partial (optional slow-phosphor effect in frontend) |
| Cursor | 16 x 16 microcode window through the control FIFO | DISP p. 5 | emulated (microcode) |
| Shugart controller | KCtl/KOData/KIData/KStatus/KTest/ClrKFlags; serializer, MFM encoder (+precomp), phase decoder, data separator, address-mark detection, CRC | HWREF ch. 5.1; SCH-HSIO sheets 12-27 | partial: word-level model, fake CRC, drive-type probe via KTest |
| Trident controller (HSIO-L/LD) | `KCmd`, `KStrobe`, extended round, 9.6 MHz | HWREF p. 4, 36 | missing |

## 5. Rigid disk drives
| Drive | Geometry/format | Citation | Dunnock |
|---|---|---|---|
| Shugart **SA1004** (10 MB) | 256 cyl x 4 heads, 16 sectors, 8.38 MB, 80 ms, 4.27 MHz; inside cabinet | HWREF p. 4, 72 | emulated (Darkstar image format) |
| Quantum **Q2040** ("42 MB") | 512 cyl x 8 heads, SA1000-compatible | DSK readme 10.0; SAX; HW88 p. 2-1 | emulated |
| Quantum **Q2080** (80 MB) | 1172 cyl x 7 heads; support added Nov 1983 in boot microcode | DSK readme 10.0; SAX | emulated |
| Shugart **SA4008 / "29 MB"** (SA4000 family) | 202 cyl x 8 heads, 28 sectors/track, 23.17 MB formatted, 75 ms, 7.14 MHz, separate console; SA4104 16 heads | HWREF p. 4, 72, 91; DKSVC; HW88 | emulated (`sa4008`): 28 x 320-word sectors, ~SA1000/SA4000 status, sector pulses (KStatus bit 6 and the FindSect wakeup), sync on any address-mark word; the 29 MB Storage Diagnostic's Fault Analysis passes and the VP 2.0 installer partitions it. Word time 2.47 us instead of 2.24 us (see `disk.rs`). SA4104 missing |
| **Trident T-300 / T-80** | up to 4 drives, T-300 237.8 MB, 30 ms, 9.6 MHz | HWREF p. 4 | missing |
| SID portable drives | 10/42 MB removable fixed-disk, 40 lb | HW88 ch. 4 | n/a (same as SA1004/Q2040 images) |
| Disk change / fault handling | spindle and actuator locks, WriteFault, bad-page error maps, "Rigid Disk Recovery Procedure" | PSVC 3.11, 3.14, 6.26; DKSVC | n/a |

## 6. IOP board
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| CPU | Intel 8085A; 6.00 MHz oscillator (3 MHz internal [I]) | HWREF p. 4, 93; SCH-IOP sheets 1, 21 | emulated (`cpu/i8085.rs`: full instruction set incl. undocumented; timing 4 CP cycles/T-state vs 2.43 [I]) [Darkstar: no DAA/TRAP/INTR] |
| PROM | 4 x 2716 2 KB (U129-U132), levels 2.4 / 3.0 / 3.1 (+ 1109 80 MB variant) | PSVC Table 3-1; fw zip | partial: loads the 3.1 set by file name (`load_proms`); other levels need renaming |
| RAM | 16 KB 2114 SRAM at 2000-5FFF | HWREF p. 4; SYSDEFS | emulated |
| Host address PROM | 16 nibbles, 48-bit address + checksum, F93427 | SCH-IOP sheet 14 notes; SYSDEFS `HostAddr` | emulated (`set_host_id`) |
| ID PROM handling | replacing IOP changes host ID; Ethernet host address = processor ID (licensing) | PSVC 3.12; DSK readme 4.1 | emulated |
| i8257 DMA | channels 0 (floppy), 1 (CP), 2 (test), 3 unused; TC stop, extended write, rotating priority | SYSDEFS; SCH-IOP sheet 7 | partial: verify, autoload not modelled [same as Darkstar] |
| Interrupt request register | E9: floppy, keyboard, printer Tx/Rx, misc timer, RS232C, LSEP Rx/Tx | SYSDEFS; SCH-IOP sheet 14 | partial: floppy, keyboard, printer/TTY bits only |
| 8085 interrupt wiring | RST5.5 (CPAttn / MouseHalt / Alto PPI), RST6.5 (RS232C), RST7.5 (FDC) | SCH-IOP sheet 1 | partial: RST7.5 (FDC) and RST5.5 (CPAttn); RST6.5 has no RS232C board to drive it |
| i8253 timer | mode-1 misc timer (counter 1 = bell, others baud/time) | SCH-IOP sheet 21; SYSDEFS | partial: counter 1 only |
| CP-IOP port | CPControl/CPStatus/CPIn/CPOut, DMA mode/in, wakeup modes | SYSDEFS; DSK Notes; HWREF 2.5.6.7 | emulated |
| Control-store access | ports F8-FF | SYSDEFS | emulated |
| DIP switches | switch 2 = floppy present (others undocumented here) | BOOTDEFS; PSVC 6-18/19 | missing (floppy always present) [I] |
| Alto PPI (8255A) | ports 80-83, umbilical for Burdock / Alto interface | HWREF p. 93; SYSDEFS | missing |
| Keyset | port E0 (Alto-style 5-key chord keyset) | SYSDEFS; DSK Notes | missing |

## 7. Floppy
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| Controller | WD FD1797 + external state/status E8 | SCH-IOP sheets 8-12; DSK | emulated: Restore/Seek/Step, Read/Write Sector (single and multiple), Read Address, Read Track, Force Int, Write Track |
| Drive | 8" Shugart dual-sided (SA850-class) or Remex, 77 tracks, 300 rpm | PSVC figs 3-5..3-8; OVER p. 5 | emulated at sector level; index every 250 ms vs 200 ms [I] |
| Formats | SD 128x26, 256x15, 512x8; DD 256x26, 512x15, 1024x8; 1 or 2 sides | OVER p. 5 | emulated via IMD/DMK sector images (500 kbit/s FM/MFM only) |
| Head cleaning | AltBoot 10, MP 76/77, cleaning disk | MPC; HW88 p. 3-4 | partial: AltBoot 10 selectable; the cleaning routine is the PROM's |
| Write protect, disk change, ready, two-sided bits | FDC status + E8 | SCH-IOP sheet 11 | partial |

## 8. Ethernet / options (OPT board)
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| Ethernet controller | 10 Mbit/s; EOData/EIData/EOCtl/EICtl/EStatus/EStrobe; 16-word FIFO; CRC; 9.6 us IPG; 51.2 us defer; loopback; half-duplex buffer | HWREF p. 5; SCH-OPT sheets 1-10; Notes/Ethernet.txt | emulated (`ethernet.rs`; loopback by delay hack; no underrun/collision timing) |
| Transceiver | 50 ohm coax, 2.5 m tap spacing, 500 m segment | ESVC p. 1-5..1-7 | n/a (pcap / NetHub link) |
| LSEP controller | one-word ping-pong video buffer + UART + baud generator, Raven microcode, ports 90-97 | HWREF p. 5; SCH-OPT sheets 11-14; SYSDEFS | partial: PCtl wake chain (`--print-server`), no UART/video shifter |
| RS232C / RS366 | Z80A-SIO/2 + RS366 dialer register at 98-9C, RST6.5 | SCH-OPT sheets 15-17; SYSDEFS; PSVC Tag 3 | partial: Z80-SIO channel A (RS232C) linked to the host by `[serial] rs232`, interrupts on RST6.5 while a link is set; RS366 dialer missing |
| Character printer port | 8251A at 88/89 (Diablo 630 / TTY); Lear Siegler terminal | HWREF p. 4 | emulated: 8251 output goes to `[serial] dce` (default a draft printer feeding the PDF print pipeline) and the headless console |
| Magnetic tape controller | task-1 device, `POData`/`PCtl`; chapter "to be added" | HWREF p. 36, 92 | missing |
| Parallel port | CPE-FP board only | PSVC Tag 27 | missing |

## 9. Maintenance panel, TOD, user input
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| Maintenance panel | 4-digit 7-segment counters, IncMP/ClrMP/BlankMP, 2 push buttons (Boot, AltBoot) | MPANEL; SCH-IOP sheet 20 | emulated (status line) |
| Boot / AltBoot buttons | AltBoot sampled at boot; hold = increments MP each ~0.75 s; codes 0-10 | ALTBOOT; MPC pp. 1-3; BOOT p. 13 | emulated: codes 0-10 selectable |
| TOD clock | 32-bit seconds, read serially (EF bit 6), set via 4 byte clocks, interrupt/sec, power-loss flag, battery/MP supply | MPANEL; SYSDEFS; HWREF p. 4 | emulated |
| Keyboard | Star Level 4 interface, 8048/8039 MCU, serial scancodes, KB tone, diag mode; 3 hardware variants | HWREF p. 4; SYSDEFS; keyboard dir | emulated (one US table) |
| Mouse | mechanical, X/Y counters at ED/EE, 3 switch bits in EF (Star: 2 buttons) | DSVC 3-14..3-17; SYSDEFS | emulated |
| Beeper | KBTone + 8253 ch 1 | SYSDEFS | emulated |

## 10. Variants, upgrade and field-service items
| Item | Details | Citation | Dunnock |
|---|---|---|---|
| 8010 Star workstation | standard configuration | HW88; STAR | emulated |
| 8000-series servers (file/print/mail/comm) | Server Terminal (ASCII, 19200/9600) on the TTY port, WS/Server connector panel, IFS panel | PSVC ch. 7, 6.10; DSVC 3-13 | partial (TTY exposed) |
| XSIS **1108** (Interlisp-D) / **1109** | CPE-FP board (parallel port), MCC-P2 3584 KB, 80 MB disk (Q2080/Trident), different keyboards | PSVC Tags 27-28; fw zip; `1109_*` | partial: Q2080 works, memory to 1792 KW, CPE control-store banks (`system.control_store`); no DES or parallel port |
| Smalltalk-80 on Dandelion | microcode listings | `smalltalk/*.pdf` (scanned) | not applicable (software) |
| CP revisions | Tag 4, Tag 25 (extended virtual memory) | PSVC change tags | partial: 22/24-bit map handled by microcode |
| IOP PROM levels | 2.4 / 3.0 / 3.1 / 1109 80 MB | PSVC Table 3-1; fw zip | partial (3.1 only) |

## 11. MP-code families (all printed by the real IOP and microcode; useful for emulator self-check)
Source MPC (1,400 entries), PSVC ch. 6. 0000-0010 AltBoot selection; 0060-0099 floppy pre-boot tests; 0100-0299 load sequence (100-135 phase 0, 150-185 phase 1, 200-240 rigid phase 2, 249-285 floppy phase 2); 0300-0399 boot diagnostics; 0400-0499 EI utility diagnostics; 0500-0599 IOP operational software; 0600-0699 EI memory diagnostics; 0700-0799 EI disk microcode diagnostics; 0800-0899 PI printer diagnostics; 0900-0999 Pilot/Mesa (CP OS software execution); 1000-1199 / 1300-1499 / 1600-1799 EI disk Mesa for 10 / 42 / 29 MB; 2000-2190 server terminal on-line diagnostics; 3000-3886 floppy on-line; 4200-4203 Ethernet; 4500-4598 RS232C/RS366; 5500-5558 LSEP; 7000-7004 applications; 7500-7503 file check; 8000 running; 9000-9951 Lisp. Dunnock's 8010 front-end shows the code in the status line (`mp_code`). Example: 0323/0007 = RTC test failure (emulation speed).

## 12. Most important gaps in Dunnock (ordered by likely impact)
1. ~~No RST5.5/RST6.5~~ RST5.5 follows CPAttn and RST6.5 the RS232C SIO (Dec 2026). [I]
2. **Trident (80/300 MB) disks** and the **extended 10-click round** (the SA4008 is now emulated, image type byte 4 with 8960 words per track). [I]
3. **CPE / `Bank<-` (16K control store), DES, parallel port** and **memory above 768 KW**: needed for the XSIS 1108/1109 and Cedar-style configurations. [S/I]
4. **Option board**: RS232C/RS366 (Communication server), LSEP (print server hardware beyond the wake chain), Alto PPI/Burdock, mag tape. [S]
5. ~~FDC multi-sector/Read Address/Read Track, AltBoot 7-10~~ done (Dec 2026); Trident hardware itself is still missing. [S]
6. **Timing fidelity**: display-bank Wait (-47% bandwidth), IOP 3 MHz clock (2.43 CP cycles/T-state), 200 ms floppy index, 60 Hz-based TOD. [S/I]
7. **Error reporting**: ECC single-bit/syndrome, CS parity, MStatus S-err/syndrome bits. [S]
8. **Keyboards**: only the US layout; 3 hardware variants documented. [I]
