# 6085 emulation status (Dunnock)

The [inventory](6085-inventory.md) checked against what `src/machine/daybreak/` implements.
**Done** = modelled at the level the software needs; **partial** = present with known simplifications;
**stub** = registers only; **missing** = not emulated.

## Processors and memory

| Item | Status | Notes |
|---|---|---|
| Mesa processor (MPB): 4×AM2901 CP, MDC/MBC, interrupts, Mesa-bus 8254 timer | done | `cp.rs`; boots ViewPoint 2.0 from rigid disk, the diagnostics, the Medley installer and Tajo 12.3 |
| Control store, IOP-loaded through 8000–DFFF + bank select E000 | done | sized by the configuration: 4K = bank 0, 8K = banks 0–1 (the default; ViewPoint 2.0's MesaDaybreak8K microcode needs it), 16K = all four (6085-II); absent banks alias onto fitted ones, so 8K microcode in a 4K machine fails after MP 0200 |
| 80186 IOP with PCB (timers, DMA ch0, iRMX interrupt controller) | done | `cpu/i80186.rs` |
| 16 KB SRAM, 16 KB EPROM, IOP map registers E010–E01F | done | `memory.rs` |
| System memory: 512 KB display block + 1 MB DCM + MEB rows | done | installed size follows the configuration's memory size (absent MEB rows read FF) |
| Parity / memory status registers ED20–ED25 | done | parity mode per MCC, status register with fault page, PEINT' on master IR0, clear; words written in special (even) mode read back as parity errors on IOP reads (Mesa-side parity traps are not modelled); MCC #3 reads FF without an MEB |
| Arbiter commands (F2/F4/F8), BlockSysMem | stub | accepted and ignored |

## IOP peripherals

| Item | Ports | Status | Notes |
|---|---|---|---|
| 3 × 8259A (master, slave, expansion) | 00/02, 10/12, 60/62 | done | master IR3 edge, IR4/IR5/IR6 level |
| 8254 (RS232 and keyboard baud clocks) | 20–26 | done | |
| 8251A keyboard/mouse UART | 30/32 | done | 9600 bps paced input, mouse reports coalesced |
| Keyboard reset/loopback (reset reg b5/b14), MP LCD on TxD | – | partial | loopback modelled for the ROM self-test; the LCD protocol isn't parsed: after the self-test none of the available software (ViewPoint, Tajo, Medley, the installers) transmits on this line, and MP codes reach the status bar through the LED register |
| 8274 MPSC (RS232C DTE/DCE) | 40–46 | partial | asynchronous register model with interrupts; channel A (port A, DTE) is linked to the host by `[serial] rs232` (`listen:PORT`, `connect:HOST:PORT`, `file:PATH`), paced at one character per millisecond; channel B (DCE) has no host side; synchronous modes are not modelled. `DUNNOCK_RS232_LOG` echoes output |
| 8272A FDC + 9229 separator, 80186 DMA0/timer1 TC | 50–54 | done | 360 KB (9-sector) and 1.2 MB (15-sector) disks; the control register's data-rate bit (b3: 1 = 250 kb/s) must match the media's density, otherwise no address mark is found |
| 8255A debugger port | 70–76 | stub | registers only (writes to port A also feed the Doovke-style debug log) |
| Input port / control register | 80 | done | EEPROM DO, speaker enable, floppy motor/select |
| Host-address PROM / hex LED | 90–9E | done | host ID from the configuration |
| ENet attention / ring-indicator latch | A0 | done / stub | |
| Mesa CS register, Mesa interrupt latch | B0 | done | doorbell both ways |
| Reset-control register | C0 | done | active-low controller resets (the ROM releases each device by setting its bit): keyboard UART, FDC, Mesa, 8274 (b1), RDC (b8) and its DMA FIFO (b9); b0 (82586) stays 0 in normal operation and is not modelled |
| EEPROM + diag LEDs | D0 | done | 93C46 image built from the system configuration (checksum = XNS checksum) |
| Rigid disk controller (8X305 + AM2942 + FIFO) | 200–216 | done | DCB-level model; geometry per pack; ops 0–7; error codes 21/23/31/81; two-sector write FIFO (a disk write's DMA completes when the page fits); a failed label verify still delivers the data (Pilot's boot channel depends on it); the verify compares label words 0–7 and reads the boot-chain link (words 8–9) back, and a multi-sector read follows the chain (stops after an FFFF FFFF end link, jumps at any other non-zero link) — inferred from the boot ROM, which reads boot files in runs with a zero link in the label it expects; DMA status register 0210h reports error (a DMA to nonexistent memory), RunSM/EndOfXfer' while a started DMA is pending, and FIFOFull' (IOP-TR 5.3.3.5) |
| 82586 Ethernet + SEEQ 8002 | A0, C0 | done | NetHub link |
| Speaker (80186 timer 0, control b14) | – | done | tone from timer 0's max counts |
| Expansion channel / option boards (PCO, LPO, SPO) | 100–1FF, XIntrReq0–7 | missing (absent) | no board is fitted: the slot's I/O space reads FF (undriven bus), the expansion 8259 is present, arbiter commands F2/F4/F8 are accepted. The boards themselves can't be built from the available documents: the IOP reference covers only the IOP side of the PCE arbiter, and no register map of the PCO's I/O and display trappers, the LPO or the SPO survives. The configuration fields are passed to software, which then tries to use the board |
| Cartridge tape (floppy drive 1) | – | missing (absent) | a floppy-tape drive on the FDC cable; its command protocol is undocumented. Drives 1–3 answer as empty drives |

## Display (DCM)

| Item | Status | Notes |
|---|---|---|
| Bitmap display, border, cursor and mix function | done | `display.rs` |
| 15-inch / 19-inch monitors | done | the size-sense bit (ECCC bit 0) follows the configuration; the boot ROM then programs 832×633 or 1088×861 |
| Gate-array vs DDC controller (ECCC bit 1) | partial | reports the DDC |
| Colour display | missing | undocumented on the 6085 (the DCM decodes ED80–EDFF as CMPS', probably a colour-map select; nothing else is known) |
| DCM software reset (ED60–ED6F) | done | a read resets the DDC registers (video off, border latch, cursor); the boot ROM uses it before programming the display |
| Vertical retrace interrupt | done | slave IR0 |

## Configuration (EEPROM)

Every field the diagnostics' System Configuration Utility edits is in the `[6085]` section of the configuration file and on the 6085 tab of the Configuration dialog (see [6085-configuration.md](6085-configuration.md)); the hardware follows memory size and monitor size.  Keyboard type, option boards, floppy/tape drive types and RS232C boot are passed to the software only.
