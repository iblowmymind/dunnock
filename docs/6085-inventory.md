# 6085 PCS hardware inventory (original 6085, not 6085-2)

One-stop checklist. **[S]** stated, **[O]** observed in EEPROM dumps, **[I]** inferred. Short citations as in [6085-hardware.md](6085-hardware.md); extra: **BOM** = Dove IOP Technical Ref Feb 1985 parts list (etch 2) `6085/dove/Dove_IOP_Technical_Ref_Feb85.pdf` (end of document); **SLOTS** = `6085/daisy/Daisy_Daybreak_Slots_May84.pdf`.
Details live in the other three docs; this file only lists items. Not covered (no document): 6085-2 IOP-2/DCM-2/MPB-2/PCX, colour display, Fuji Xerox drives.

## 1. Boards (Daybreak backplane: 5 slots, 165-pin + 96-pin connectors, 16 x 10.9 in boards)
| Board | Slot | Contents | Cite |
|---|---|---|---|
| Backplane | - | 80186 bus ("A"), Mesa bus ("B"), memory address/control, clocks; B1 and B2 revisions | SVC 6-49; DBK-TR 1; PSS (B1 backplane) |
| MEB (Memory Expansion Board, optional) | C2 | 5 banks x 512 KB (5 x 256 KW) of 256K DRAM, own MCC memory-controller gate array | DBK-TR 4-1, 4-5; SVC 6-53 |
| DCM (Display Control & Memory) | C1 [I] | display controller (3 bipolar gate arrays or later CMOS DDC), 512 KB display block (128 KB used), 1 MB system RAM, MCC controller(s), H/V control-store PROMs, cursor RAM | DBK-TR 3, 4; SVC 6-52 |
| MPB (Mesa Processor Board) | C3 | 4 x AM2901C, MDC microinstruction decoder, MBC bus controller, 4K x 48 control store (24 x 4Kx4), process-timeout/interval timers; ~160 chips | DBK-TR 2; SVC 6-52 |
| IOP | C4 | see section 2 | IOP-TR 1 |
| Option slot | C5 | PCO (PC option, 2nd 80186) or LPO or SPO; one general option slot only on Daybreak | IOP-TR 1-3; SVC 4-41, 6-53 |
| Power supply | plugs into backplane | +5 V (15.6 A), -5.2 V, +12 V, -12 V; Power-Normal signal (50-250 ms after rails > 94 %); 115/230 VAC | IOP-TR 1-8; SVC 6-49 |
| Rigid drive | under power supply | 5.25" ST506 drive, via backplane J4 cables | SVC 6-53 |
| Floppy drive (+ optional cartridge tape) | external module on top | SA450-style 5.25" | IOP-TR 7-2 |
| Keyboard (with mouse controller), optical mouse, 15"/19" B&W display, 3 fans, 3" speaker in display pedestal | - | | SVC 6-54; IOP-TR Addendum |

## 2. IOP board chips (BOM; IOP-TR)
Intel C80186 8 MHz CPU; 3 x Intel 8259A PIC (master, slave, expansion); Intel 8254 PIT; Intel 8251A UART (keyboard/mouse/MP); Intel 8272A FDC (uPD765A alt) + SMC FDC9229BT data separator; Intel 8274 MPSC (2 x RS232C); Intel 8288 bus controller; Intel 82586 Ethernet LAN controller + Seeq 8023 (8002) serial interface + (Intel 82501 per SYSREQ); Intel 8255A-5 PIO (debugger port); Signetics N8X305 RDC microcontroller; WD1100V-01/03/05/06/07/09/12 disk chip set (S/P conv, AM detector, P/S conv, ECC/CRC, host interface, data-separator support, MFM generator); National DP8460 PLL; AMD Am2942 DMA address generator; 2 x Intel 2764 EPROM (16 KB total); 2 x Hitachi 6264 SRAM (16 KB); 2 x Mostek MK4501 FIFO 512x9 (512 x 17 bits with parity bit); 3 x 82S191 2Kx8 PROM (RDC microcode I/O decode / state machines), 1 x 82S181 1Kx8, 93422 256x4 RAM x2 (RDC scratchpad), Harris 7603 32x8 PROM (Ethernet host ID; 82S123 in later boards), EEPROM U128 (NMC9346 -> 93C46, 64x16); 8x305 PROMs 2Kx24. Production firmware sets: V0/V1 22-Jul-85, V2 07-Feb-88 (zip). [S]

## 3. Complete IOP I/O port list (80186 I/O space) [S] IOP-TR 2-14/2-15
00,02 master 8259A; 10,12 slave 8259A; 20,22,24,26 8254 counters 0-2 + mode; 30 8251A data; 32 8251A status/cmd; 40,42,44,46 8274 (A data, B data, A cmd/status, B cmd/status); 50 8272A status; 52 8272A data; 54 FDC DMA data; 60,62 expansion 8259A; 70,72,74,76 8255A (A,B,C,control); 80 input port (R) / control reg (W); 90 host-address PROM bytes at 90..9E (R) / hex LED (W); A0 clear ring latch (R) / ENet channel attention (W); B0 clear Mesa interrupt latch (R) / Mesa processor-control store reg (W); C0 clear ENet interrupt latch (R) / reset-control reg (W); D0 clear vertical-retrace latch (R) / EEPROM+diag-LED reg (W); F0 arbiter commands (F2 HoldIOP, F4 AllowRDC, F8 AllowPC); 200-216 rigid disk DMA/RDC (200 CR, 202, 204, 206, 208, 20A, 20C, 20E, 210 DMA cmd/status, 212 preset FIFOin17, 214 RDC cmd/status, 216 start DMA); 80186 internal peripheral block at FF00-FFFF (DMA FFC0-FFCA, timers FF50-FF5E: timer0 FF50.., timer1 FF58-FF5E [floppy TC], timer2 FF60..).
Upper I/O pages (decoded by Mesa/DCM side, IOP-visible): E018-E01F IOP map registers 8-F; ED20-ED26 memory status/parity (MCC#1-3; DCM decode: ED00-ED1F cursor, ED20-ED2F MEMS'); 8000-DFFF writable control store windows (3 x 8 KB); E000-E7FF Mesa processor registers; E800-EFFF mono display (EC80 DDC ctl/status, EC81/82 border, EC83 cursor word, EC84-86 cursor chip, EC88-8A display memory chip); ECCC? display-size/controller type bit 1; F000-F7FF colour display (reserved/unused on 6085); F800-FFFF 80186 reserved. DBK-TR Fig 2.9, 3.21-3.26, 4.5, App A [S].
Chip selects: PCS0 0-7F, PCS1 80-FF, PCS2 100-17F and PCS3 180-1FF (PCE), PCS4 200-27F, PCS5/6 280-37F unused (IOP-TR 2-14).

## 4. Interrupts
80186 INT0 <- master 8259A. Master IR: 0 parity check (system memory), 1 debugger in, 2 debugger out, 3 keyboard UART rx, 4 8274 RS232, 5 slave 8259A cascade [I], 6 80186 internal timers/DMA (iRMX slave), 7 unused. Slave IR0-7 (inferred order from IOP-TR Table 3.2 + Feb85 figure): 0 vertical retrace, 1 Ethernet, 2 rigid-disk DMA, 3 rigid-disk controller, 4 floppy, 5 Mesa processor, 6 expansion (cascade from expansion PIC), 7 MEB / Daybreak memory-expansion interrupt (A/MEBIntr'). Expansion PIC IR0-7 = XIntrReq0-7 from option boards. 80186 internal interrupt sources: timer 0/1/2, DMA 0/1. NMI: debugger NMI via 8255 port C. [S/I] IOP-TR 3-3, Feb85 fig 2.2.

## 5. DMA and bus masters
80186 internal DMA ch0 = floppy (8272A DRQ/DACK, TC from timer 1 counting DMA cycles); ch1 unused/reserved [I]. External bus masters: rigid-disk AM2942 DMA, 82586 Ethernet, PCE 80186; arbiter priority Ethernet > rigid disk; mode control switches the bus between IOP and PCE. Mesa processor accesses memory through its own port and cannot DMA. Display controller fetches via port C. [S] IOP-TR ch. 4, 5, 7; DBK-TR 4.

## 6. Timers
8254 @4 MHz: counter0 -> RS232 DTE clock, counter1 -> DCE clock, counter2 -> keyboard UART/MP clock (all x16 baud); 80186 timer0 -> speaker (2 MHz), timer1 -> floppy TC, timer2 [unused/real-time? I]. Mesa-side: process-timeout timer + interval timer in the MBC (DBK-TR 2.5.1.4). [S]

## 7. Memory
Local: 16 KB SRAM @0, 16 KB EPROM @FC000; DRAM: 1152 KB base (display block 128 KB + 1 MB on DCM) + 5 x 512 KB MEB rows -> 3712 KB max; 1.1/1.6/2.1/2.6/3.2/3.7 MB; control store 4K (std) / 8K (upgrade kit 750, needs new MPB/chips per bulletin 700P90764); parity per byte; memory-lock bit (control reg b15). [S] SVC 6-31, 6-52; PSM Table 6-1/6-3.

## 8. Peripherals and configurable options
Keyboards US (650), Japanese (940), European (930) (+ "Lear-Siegler", "No keyboard" menu entries); mouse (2 buttons; 3-button AI mouse on 1186); display 15"/19" B&W (630/640 US, 910/920 RX); floppy 360 KB (780) or 1.2 MB (TBD in 1985, in 1988 offered), cartridge tape (B2 hardware + VP 2.0); Ethernet (620) with transceiver cable; RS232C DTE+DCE; rigid disks 10/20/40/80 MB (processor codes 530B-E), later 100/190 MB (6085-2); PC Option (770); LPO, SPO; Centronics-style printer port on LPO; 4045 Laser CP; P12/P32 CQI via DCE port + print buffer; 7650 Pro Imager on SPO; removable rigid drive (Widebody). EEPROM options: see [6085-configuration.md](6085-configuration.md). [S] PSM 6-7, SVC 6-34.

## 9. Maintenance/indicator hardware
3 red pre-boot LEDs (D0 b10-b8), 4-digit hex LED on the IOP (90h), Maintenance Panel LCD on 8251 TxD or on-screen cursor code, boot/reset button, power-normal LED, speaker beep on preboot failure, debugger 8255 port with reset/NMI to a debuggee. [S] IOP-TR 9, 10; DIAG-HB 1-5, 2-1.

## 10. Gaps worth knowing
Interrupt vector bases (ICW2 values) are software-set by the IOP OS (Opie) and not documented; 80186 PCB relocation register (reset value 20FFh) is set by firmware; the host-ID PROM contents/format beyond "8 bytes at 90-9E" is not specified; B1 vs B2 hardware differences are known only as "different DCM chip isolation chart and backplane/IOP layout" (PSS 2-3, 4-9).
