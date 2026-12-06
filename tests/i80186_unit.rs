//! Unit tests for 80186-specific behaviour and the integrated peripherals.

mod common;

use common::FlatBus;
use dunnock::cpu::i80186::*;
use dunnock::cpu::Bus186;

const CODE: u32 = 0x10000; // CS = 1000h

/// CPU at 1000:0000 with SS:SP = 2000:0100, DS = ES = 3000, and every IVT
/// vector n pointing at 0000:(0x800 + n*4) where a HLT sits.
fn setup(code: &[u8]) -> (I80186, FlatBus) {
    let mut bus = FlatBus::new();
    for n in 0..256u32 {
        let h = 0x800 + n * 4;
        bus.mem[(n * 4) as usize] = h as u8;
        bus.mem[(n * 4 + 1) as usize] = (h >> 8) as u8;
        bus.mem[h as usize] = 0xF4;
    }
    bus.load(CODE, code);
    let mut cpu = I80186::new();
    cpu.sregs[CS] = 0x1000;
    cpu.ip = 0;
    cpu.sregs[SS] = 0x2000;
    cpu.regs[SP] = 0x0100;
    cpu.sregs[DS] = 0x3000;
    cpu.sregs[ES] = 0x3000;
    (cpu, bus)
}

/// Vector whose HLT handler the CPU is sitting in, if any.
fn in_handler(cpu: &I80186) -> Option<u32> {
    let pc = cpu.pc();
    if cpu.sregs[CS] == 0 && (0x801..0xC01).contains(&pc) && (pc - 0x801).is_multiple_of(4) {
        Some((pc - 0x801) / 4)
    } else {
        None
    }
}

fn run<B: Bus186>(cpu: &mut I80186, bus: &mut B, max: usize) -> u64 {
    let mut clocks = 0u64;
    for _ in 0..max {
        if cpu.halted() {
            break;
        }
        clocks += cpu.step(bus) as u64;
    }
    clocks
}

fn stack_word(cpu: &I80186, bus: &FlatBus, i: u16) -> u16 {
    bus.w16(lin(cpu.sregs[SS], cpu.regs[SP].wrapping_add(i * 2)))
}

#[test]
fn reset_state() {
    let mut cpu = I80186::new();
    cpu.regs[AX] = 5;
    cpu.reset();
    assert_eq!(cpu.sregs[CS], 0xFFFF);
    assert_eq!(cpu.ip, 0);
    assert_eq!(cpu.pc(), 0xFFFF0);
    assert_eq!(cpu.flags(), 0xF002);
    assert_eq!(cpu.pcb.relocation(), 0x20FF);
    assert_eq!(cpu.pcb.peek16(OFF_UMCS), 0xFFFB);
    assert_eq!(cpu.pcb.peek16(OFF_MASK), 0x00FD);
    assert_eq!(cpu.pcb.peek16(OFF_PRI_MASK), 7);
    assert!(!cpu.pcb.is_memory_mapped());
    let mut bus = FlatBus::new();
    bus.load(0xFFFF0, &[0xB8, 0x34, 0x12, 0xF4]); // MOV AX,1234h; HLT
    run(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[AX], 0x1234);
}

#[test]
fn pcb_io_window_intercepted_and_relocatable() {
    let code = [
        // MOV DX,FF20h; MOV AX,1234h; OUT DX,AX; XOR AX,AX; IN AX,DX; MOV BX,AX
        0xBA, 0x20, 0xFF, 0xB8, 0x34, 0x12, 0xEF, 0x31, 0xC0, 0xED, 0x89, 0xC3,
        // MOV DX,FFFEh; MOV AX,1200h; OUT DX,AX: M/IO set, base 200h -> memory 20000h
        0xBA, 0xFE, 0xFF, 0xB8, 0x00, 0x12, 0xEF,
        // MOV DX,FF20h; IN AX,DX; MOV CX,AX: now an external port
        0xBA, 0x20, 0xFF, 0xED, 0x89, 0xC1,
        // MOV AX,2000h; MOV DS,AX; MOV AX,[20h]: the PCB vector register
        0xB8, 0x00, 0x20, 0x8E, 0xD8, 0xA1, 0x20, 0x00, 0xF4,
    ];
    let (mut cpu, mut bus) = setup(&code);
    bus.io_in = 0xABCD;
    bus.mem[0x20020] = 0x55;
    run(&mut cpu, &mut bus, 50);
    assert_eq!(cpu.regs[BX], 0x0030, "vector register keeps bits 7..3");
    assert!(
        bus.io_writes.is_empty(),
        "PCB writes must not reach the bus: {:?}",
        bus.io_writes
    );
    assert!(cpu.pcb.is_memory_mapped());
    assert_eq!(cpu.regs[CX], 0xABCD);
    assert_eq!(cpu.regs[AX], 0x0030);
}

#[test]
fn push_sp_pushes_decremented_value() {
    let (mut cpu, mut bus) = setup(&[0x54, 0xF4]);
    run(&mut cpu, &mut bus, 5);
    assert_eq!(cpu.regs[SP], 0x00FE);
    assert_eq!(stack_word(&cpu, &bus, 0), 0x00FE);
}

#[test]
fn divide_error_pushes_faulting_instruction() {
    // NOP; ES: DIV byte [BX]  with [BX]=0
    let (mut cpu, mut bus) = setup(&[0x90, 0x26, 0xF6, 0x37]);
    cpu.regs[BX] = 0x10;
    run(&mut cpu, &mut bus, 5);
    assert_eq!(in_handler(&cpu), Some(0));
    assert_eq!(stack_word(&cpu, &bus, 0), 0x0001, "IP of the ES: prefix");
    assert_eq!(stack_word(&cpu, &bus, 1), 0x1000);
}

#[test]
fn undefined_opcodes_trap_to_int6() {
    for code in [
        &[0x0F, 0x00][..],
        &[0x63],
        &[0x66],
        &[0xF1],
        &[0xFE, 0xD0],
        &[0xFF, 0xF8],
        &[0x8D, 0xC0],
        &[0xC4, 0xC0],
    ] {
        let mut c = vec![0x90];
        c.extend_from_slice(code);
        let (mut cpu, mut bus) = setup(&c);
        run(&mut cpu, &mut bus, 5);
        assert_eq!(in_handler(&cpu), Some(6), "{code:02X?}");
        assert_eq!(
            stack_word(&cpu, &bus, 0),
            1,
            "{code:02X?}: return to the opcode"
        );
    }
}

#[test]
fn esc_traps_only_with_et_bit() {
    let (mut cpu, mut bus) = setup(&[0xD8, 0x07, 0xF4]);
    run(&mut cpu, &mut bus, 5);
    assert_eq!(in_handler(&cpu), None);
    assert_eq!(cpu.ip, 3);
    let (mut cpu, mut bus) = setup(&[0xD8, 0x07, 0xF4]);
    cpu.pcb.set_relocation(0x80FF);
    run(&mut cpu, &mut bus, 5);
    assert_eq!(in_handler(&cpu), Some(7));
    assert_eq!(stack_word(&cpu, &bus, 0), 0);
}

#[test]
fn shift_count_masked_to_five_bits() {
    // MOV AX,1; MOV CL,33; SHL AX,CL; MOV BX,1; SHL BX,33 (C1 /4 ib)
    let (mut cpu, mut bus) = setup(&[
        0xB8, 1, 0, 0xB1, 33, 0xD3, 0xE0, 0xBB, 1, 0, 0xC1, 0xE3, 33, 0xF4,
    ]);
    run(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[AX], 2);
    assert_eq!(cpu.regs[BX], 2);
}

#[test]
fn pusha_popa_bound_imul_enter_leave() {
    let code = [
        0xB8, 0x11, 0x11, 0xBB, 0x22, 0x22, // AX, BX
        0x60, // PUSHA
        0x31, 0xC0, 0x31, 0xDB, // clear
        0x61, // POPA
        0x6B, 0xCB, 0xFD, // IMUL CX,BX,-3
        0xC8, 0x08, 0x00, 0x03, // ENTER 8,3
        0x89, 0xE6, // MOV SI,SP
        0xC9, // LEAVE
        0xF4,
    ];
    let (mut cpu, mut bus) = setup(&code);
    cpu.regs[BP] = 0x0200;
    run(&mut cpu, &mut bus, 20);
    assert_eq!(cpu.regs[AX], 0x1111);
    assert_eq!(cpu.regs[BX], 0x2222);
    assert_eq!(cpu.regs[CX], (0x2222i32 * -3) as u16);
    assert!(cpu.flags() & FLAG_CF == 0);
    // ENTER 8,3: push BP(=200h), 2 copied frame pointers, push frame, sub 8.
    assert_eq!(cpu.regs[SI], 0x0100 - 2 - 4 - 2 - 8);
    assert_eq!(cpu.regs[SP], 0x0100);
    assert_eq!(cpu.regs[BP], 0x0200);

    // BOUND out of range -> int 5 with the BOUND's address.
    let (mut cpu, mut bus) = setup(&[0x90, 0x62, 0x07, 0xF4]); // BOUND AX,[BX]
    bus.load(0x30000, &[0x00, 0x00, 0x10, 0x00]); // 0..16
    cpu.regs[AX] = 17;
    run(&mut cpu, &mut bus, 5);
    assert_eq!(in_handler(&cpu), Some(5));
    assert_eq!(stack_word(&cpu, &bus, 0), 1);
}

#[test]
fn rep_movs_is_restartable_and_interruptible() {
    // REP MOVSB with CX=1000: copies 30000:0 -> 30000:2000h; then HLT.
    let (mut cpu, mut bus) = setup(&[0xF3, 0xA4, 0xF4]);
    for i in 0..1000 {
        bus.mem[0x30000 + i] = (i * 7) as u8;
    }
    cpu.regs[CX] = 1000;
    cpu.regs[DI] = 0x2000;
    cpu.set_flags(FLAG_IF);
    cpu.step(&mut bus);
    assert!(cpu.rep_pending());
    assert_eq!(cpu.ip, 0);
    assert!(cpu.regs[CX] < 1000 && cpu.regs[CX] > 0);
    // Interrupt mid-string through INT0 (master mode, unmask INT0).
    cpu.pcb.write16(0x38, 0x0000); // INT0 control: unmasked, priority 0, edge
    cpu.set_int_pin(0, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc(), 0x800 + 12 * 4, "INT0 is type 12");
    assert_eq!(stack_word(&cpu, &bus, 0), 0, "returns to the REP prefix");
    // Return: IRET handler at vector 12.
    bus.mem[0x800 + 12 * 4] = 0xCF;
    cpu.pcb.eoi(0x8000);
    let mut guard = 0;
    while !cpu.halted() && guard < 10_000 {
        cpu.step(&mut bus);
        guard += 1;
    }
    assert_eq!(cpu.regs[CX], 0);
    assert_eq!(cpu.ip, 3);
    for i in 0..1000 {
        assert_eq!(bus.mem[0x32000 + i], (i * 7) as u8);
    }
}

#[test]
fn sti_and_mov_ss_shadow() {
    // STI; HLT with an interrupt already pending: taken after HLT.
    let (mut cpu, mut bus) = setup(&[0xFB, 0xF4, 0xF4]);
    cpu.pcb.write16(0x38, 0x0000);
    cpu.set_int_pin(0, true);
    cpu.step(&mut bus); // STI
    cpu.step(&mut bus); // HLT (shadowed)
    assert!(cpu.halted());
    cpu.step(&mut bus); // interrupt
    assert_eq!(cpu.pc(), 0x800 + 12 * 4);
    assert_eq!(stack_word(&cpu, &bus, 0), 2);

    // MOV SS,AX; MOV SP,..: no interrupt in between.
    let (mut cpu, mut bus) = setup(&[0x8E, 0xD0, 0xBC, 0x00, 0x02, 0xF4]);
    cpu.regs[AX] = 0x2100;
    cpu.set_flags(FLAG_IF);
    cpu.pcb.write16(0x38, 0x0000);
    cpu.step(&mut bus); // MOV SS
    cpu.set_int_pin(0, true);
    cpu.step(&mut bus); // MOV SP runs in the shadow
    assert_eq!(cpu.regs[SP], 0x0200);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc(), 0x800 + 12 * 4);
}

#[test]
fn nmi_and_single_step() {
    let (mut cpu, mut bus) = setup(&[0x90, 0x90, 0xF4]);
    cpu.raise_nmi();
    cpu.step(&mut bus);
    assert_eq!(cpu.pc(), 0x800 + 2 * 4);
    assert!(cpu.pcb.peek16(OFF_INT_STATUS) & STATUS_DHLT != 0);

    let (mut cpu, mut bus) = setup(&[0x40, 0x40, 0xF4]);
    cpu.set_flags(FLAG_TF);
    cpu.step(&mut bus);
    assert_eq!(cpu.regs[AX], 1);
    assert_eq!(in_handler(&cpu), None);
    assert_eq!(
        cpu.pc(),
        0x800 + 4,
        "trapped to vector 1 after one instruction"
    );
    assert_eq!(stack_word(&cpu, &bus, 0), 1);
    assert!(stack_word(&cpu, &bus, 2) & FLAG_TF != 0);
    assert!(cpu.flags() & FLAG_TF == 0);
}

#[test]
fn halt_burns_clocks_and_timers_run() {
    let (mut cpu, mut bus) = setup(&[0xF4]);
    cpu.pcb.write16(0x62, 1000); // T2 max A
    cpu.pcb.write16(0x66, TMR_EN | TMR_INH | TMR_CONT);
    cpu.step(&mut bus);
    let mut clocks = 0;
    while clocks < 4000 {
        clocks += cpu.step(&mut bus);
    }
    // 4000+ clocks = 1000+ counts: wrapped once.
    assert!(cpu.pcb.timers[2].mode & TMR_MC != 0);
}

#[test]
fn timer_modes() {
    let mut p = Pcb186::new();
    // Timer 0: alternate A=10/B=20, continuous, interrupt.
    p.write16(0x52, 10);
    p.write16(0x54, 20);
    p.write16(0x56, TMR_EN | TMR_INH | TMR_INT | TMR_ALT | TMR_CONT);
    p.tick(10 * 4);
    assert!(p.timers[0].mode & TMR_RIU != 0, "now on max count B");
    assert!(!p.timer_output(0));
    assert_eq!(p.peek16(OFF_INT_STATUS) & 7, 1);
    p.tick(20 * 4);
    assert!(p.timers[0].mode & TMR_RIU == 0);
    assert!(p.timer_output(0));
    // EN only written when INH is set.
    p.write16(0x56, TMR_ALT);
    assert!(p.timers[0].mode & TMR_EN != 0);
    // Single shot: timer 1 stops after max count.
    p.write16(0x5A, 5);
    p.write16(0x5E, TMR_EN | TMR_INH);
    p.tick(100 * 4);
    assert!(p.timers[1].mode & TMR_EN == 0);
    assert!(p.timers[1].mode & TMR_MC != 0);
    // Prescale: timer 1 counts timer 2 max counts.
    p.write16(0x62, 4);
    p.write16(0x66, TMR_EN | TMR_INH | TMR_CONT);
    p.write16(0x58, 0);
    p.write16(0x5A, 1000);
    p.write16(0x5E, TMR_EN | TMR_INH | TMR_CONT | TMR_P);
    p.tick(40 * 4);
    assert_eq!(p.peek16(0x58), 10);
    // External clock: counts pulses only.
    p.write16(0x58, 0);
    p.write16(0x5E, TMR_EN | TMR_INH | TMR_CONT | TMR_EXT);
    p.tick(400);
    assert_eq!(p.peek16(0x58), 0);
    p.timer_pulse(1, 7);
    assert_eq!(p.peek16(0x58), 7);
    // Prescaler remainder is carried across calls (CLKOUT/4).
    let mut q = Pcb186::new();
    q.write16(0x62, 0);
    q.write16(0x66, TMR_EN | TMR_INH | TMR_CONT);
    for _ in 0..10 {
        q.tick(3);
    }
    assert_eq!(q.peek16(0x60), 7);
}

#[test]
fn master_mode_priorities_and_eoi() {
    let mut p = Pcb186::new();
    // Timer 2 interrupt (vector 19) and INT1 (13) pending; INT1 priority 1, timers 2.
    p.write16(0x32, 2); // TCR unmasked pri 2
    p.write16(0x3A, 1); // INT1 unmasked pri 1
    p.write16(0x62, 1);
    p.write16(0x66, TMR_EN | TMR_INH | TMR_INT | TMR_CONT);
    p.tick(4);
    p.set_int_pin(1, true);
    assert_eq!(p.master_acknowledge(), Some(MasterAck::Vector(13)));
    // INT1 in service blocks the lower-priority timer.
    assert!(!p.master_int_pending());
    p.eoi(13);
    assert_eq!(p.master_acknowledge(), Some(MasterAck::Vector(19)));
    p.eoi(0x8000);
    assert_eq!(p.peek16(OFF_IN_SERVICE), 0);
    // Priority mask hides level 2.
    p.tick(4);
    p.write16(OFF_PRI_MASK, 1);
    assert!(!p.master_int_pending());
    p.write16(OFF_PRI_MASK, 7);
    assert!(p.master_int_pending());
    // Mask register aliases the control registers' MSK bits.
    p.write16(OFF_MASK, 0x0001);
    assert!(p.peek16(0x32) & 8 != 0);
    assert!(!p.master_int_pending());
    // Poll register acknowledges.
    p.write16(OFF_MASK, 0);
    assert_eq!(p.read16(OFF_POLL), 0x8000 | 19);
    assert!(p.peek16(OFF_IN_SERVICE) & 1 != 0);
}

/// A machine with an external master 8259 whose IR6 is the 80186 slave and
/// IR2 another device with vector 0x42.
struct CascadeBus {
    inner: FlatBus,
    ir2: bool,
    acks: Vec<u8>,
}

impl Bus186 for CascadeBus {
    fn mem_read8(&mut self, a: u32) -> u8 {
        self.inner.mem_read8(a)
    }
    fn mem_write8(&mut self, a: u32, v: u8) {
        self.inner.mem_write8(a, v)
    }
    fn io_read8(&mut self, p: u16) -> u8 {
        self.inner.io_read8(p)
    }
    fn io_write8(&mut self, p: u16, v: u8) {
        self.inner.io_write8(p, v)
    }
    fn intr_line(&mut self, pcb: &Pcb186) -> bool {
        self.ir2 || pcb.slave_int_pending()
    }
    fn int_ack(&mut self, pcb: &mut Pcb186) -> u8 {
        let v = if self.ir2 {
            self.ir2 = false;
            0x42
        } else {
            pcb.slave_acknowledge().unwrap_or(0x47)
        };
        self.acks.push(v);
        v
    }
}

#[test]
fn irmx_mode_cascade_through_machine() {
    let (mut cpu, flat) = setup(&[0xFB, 0x90, 0x90, 0x90, 0x90, 0xF4]);
    let mut bus = CascadeBus {
        inner: flat,
        ir2: false,
        acks: vec![],
    };
    // iRMX mode, vector base 60h; timer 2 at level 5, timer 0 at level 0.
    cpu.pcb.write16(OFF_RELOCATION, 0x60FF);
    assert!(cpu.pcb.irmx_mode());
    cpu.pcb.write16(OFF_INT_VECTOR, 0x0060);
    cpu.pcb.write16(0x3A, 5); // T2 control: unmasked, level 5
    cpu.pcb.write16(0x62, 2);
    cpu.pcb.write16(0x66, TMR_EN | TMR_INH | TMR_INT | TMR_CONT);
    // Run until the timer fires and the handler (HLT at vector 65h) is reached.
    for _ in 0..20 {
        cpu.step(&mut bus);
        if cpu.sregs[CS] == 0 {
            break;
        }
    }
    assert_eq!(cpu.pc(), 0x800 + 0x65 * 4);
    assert_eq!(bus.acks, vec![0x65]);
    assert!(cpu.pcb.peek16(OFF_IN_SERVICE) & (1 << 5) != 0);
    // In service: the slave no longer requests even though the timer fires again.
    cpu.pcb.tick(64);
    assert!(!cpu.pcb.slave_int_pending());
    cpu.pcb.write8(OFF_EOI, 5); // specific EOI, level 5 (byte OUT as Opie does)
    assert_eq!(cpu.pcb.peek16(OFF_IN_SERVICE), 0);
    assert!(cpu.pcb.slave_int_pending());
    // An external device on the master.
    bus.ir2 = true;
    cpu.pcb.write16(OFF_MASK, 0x00FD);
    let mut cpu2 = cpu.clone();
    cpu2.set_flags(FLAG_IF);
    cpu2.step(&mut bus);
    assert_eq!(cpu2.pc(), 0x800 + 0x42 * 4);
}

#[test]
fn master_mode_cascade_pin() {
    struct B(FlatBus);
    impl Bus186 for B {
        fn mem_read8(&mut self, a: u32) -> u8 {
            self.0.mem_read8(a)
        }
        fn mem_write8(&mut self, a: u32, v: u8) {
            self.0.mem_write8(a, v)
        }
        fn io_read8(&mut self, p: u16) -> u8 {
            self.0.io_read8(p)
        }
        fn io_write8(&mut self, p: u16, v: u8) {
            self.0.io_write8(p, v)
        }
        fn cascade_ack(&mut self, pin: usize) -> u8 {
            0x70 + pin as u8
        }
    }
    let (mut cpu, flat) = setup(&[0x90, 0xF4]);
    let mut bus = B(flat);
    cpu.pcb.write16(0x38, 0x0020 | 0x0010); // INT0 cascade, level-triggered, unmasked
    cpu.set_int_pin(0, true);
    cpu.set_flags(FLAG_IF);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc(), 0x800 + 0x70 * 4);
}

#[test]
fn dma_memory_to_memory() {
    let (mut cpu, mut bus) = setup(&[0x90; 64]);
    for i in 0..16 {
        bus.mem[0x40000 + i] = i as u8 + 1;
    }
    let p = &mut cpu.pcb;
    p.write16(0xC0, 0x0000);
    p.write16(0xC2, 0x0004);
    p.write16(0xC4, 0x1000);
    p.write16(0xC6, 0x0004);
    p.write16(0xC8, 8);
    p.write16(0x34, 0); // DMA0 interrupt unmasked
                        // Word transfers, both pointers increment, memory, TC stop, INT, unsynchronized, start.
    p.write16(
        0xCA,
        DMA_DST_MEM
            | DMA_DST_INC
            | DMA_SRC_MEM
            | DMA_SRC_INC
            | DMA_TC
            | DMA_INT
            | DMA_CHG
            | DMA_ST
            | DMA_WORD,
    );
    for _ in 0..20 {
        cpu.step(&mut bus);
    }
    for i in 0..16 {
        assert_eq!(bus.mem[0x41000 + i], i as u8 + 1);
    }
    assert_eq!(bus.mem[0x41010], 0);
    assert_eq!(cpu.pcb.dma[0].count, 0);
    assert!(cpu.pcb.dma[0].control & DMA_ST == 0);
    assert!(cpu.pcb.peek16(OFF_REQUEST) & (1 << 2) != 0);
    // Source-synchronized: device-driven requests from an I/O port.
    let p = &mut cpu.pcb;
    p.write16(0xD0, 0x0080);
    p.write16(0xD2, 0);
    p.write16(0xD4, 0x2000);
    p.write16(0xD6, 0x0004);
    p.write16(0xD8, 2);
    p.write16(
        0xDA,
        DMA_DST_MEM | DMA_DST_INC | DMA_TC | 0x0040 | DMA_CHG | DMA_ST,
    );
    bus.io_in = 0x5A;
    assert!(cpu.dma_request(1, &mut bus));
    assert!(cpu.dma_request(1, &mut bus));
    assert!(!cpu.dma_request(1, &mut bus));
    assert_eq!(&bus.mem[0x42000..0x42003], &[0x5A, 0x5A, 0]);
}

#[test]
fn clock_counts_are_plausible() {
    // NOP, MOV AX,imm, MUL BX, DIV BX, JMP short $+2
    let (mut cpu, mut bus) = setup(&[0x90, 0xB8, 1, 0, 0xF7, 0xE3, 0xF7, 0xF3, 0xEB, 0x00]);
    cpu.regs[BX] = 3;
    let c: Vec<u32> = (0..5).map(|_| cpu.step(&mut bus)).collect();
    // MUL waits a clock for its second byte: the queue is still filling
    // after reset.
    assert_eq!(c, vec![3, 4, 37, 38, 14]);
}
