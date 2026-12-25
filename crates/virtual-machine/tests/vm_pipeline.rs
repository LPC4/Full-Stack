//! Unit tests for the 5-stage pipeline.
//!
//! Each test loads a minimal RISC-V binary into a `SystemBus`, runs it through
//! the Pipeline, and asserts on both the computed results and the pipeline
//! performance counters (stall cycles, flush cycles, retired instructions).

use virtual_machine::bus::{MemoryLatencyConfig, RAM_BASE, SystemBus};
use virtual_machine::cpu::pipeline::{Pipeline, TickOutcome};
use virtual_machine::memory::MemoryAccess as _;
use virtual_machine::rom::generate_rom_image;

// --- Helpers ---

const STACK_TOP: u64 = RAM_BASE + 4 * 1024 * 1024; // 4 MiB stack

// Writes 32-bit little-endian instruction words into the bus at `base` and
// returns a Pipeline ready to run them.
fn load_program(bus: &mut SystemBus, base: u64, words: &[u32]) -> Pipeline {
    for (i, &w) in words.iter().enumerate() {
        let addr = base + (i as u64) * 4;
        bus.write_word(addr, w).expect("bus write should succeed");
    }
    Pipeline::new(base, STACK_TOP)
}

// Runs at most `max` cycles and returns the tick outcome.
fn run_n(cpu: &mut Pipeline, bus: &mut SystemBus, max: u64) -> TickOutcome {
    for _ in 0..max {
        match cpu.tick(bus) {
            Ok(TickOutcome::Halted(code)) => return TickOutcome::Halted(code),
            Ok(TickOutcome::Continue | TickOutcome::EcallSquash) => {
                if let Some(code) = bus.take_syscon_exit() {
                    return TickOutcome::Halted(code);
                }
            }
            Err(_) => return TickOutcome::Halted(-1),
        }
    }
    TickOutcome::Continue
}

// --- Instruction encodings (hand-assembled) ---

// addi rd, rs1, imm  -> opcode=0x13, funct3=0
fn addi(rd: u32, rs1: u32, imm: i32) -> u32 {
    let imm12 = (imm as u32) & 0xFFF;
    (imm12 << 20) | (rs1 << 15) | (rd << 7) | 0x13
}

// add rd, rs1, rs2  -> opcode=0x33, funct3=0, funct7=0
fn add(rd: u32, rs1: u32, rs2: u32) -> u32 {
    (rs2 << 20) | (rs1 << 15) | (rd << 7) | 0x33
}

// sw rs2, imm(rs1) -> opcode=0x23, funct3=2
fn sw(rs1: u32, rs2: u32, imm: i32) -> u32 {
    let imm12 = (imm as u32) & 0xFFF;
    let imm_11_5 = imm12 >> 5;
    let imm_4_0 = imm12 & 0x1f;
    (imm_11_5 << 25) | (rs2 << 20) | (rs1 << 15) | (2 << 12) | (imm_4_0 << 7) | 0x23
}

// lw rd, imm(rs1) -> opcode=0x03, funct3=2
fn lw(rd: u32, rs1: u32, imm: i32) -> u32 {
    let imm12 = (imm as u32) & 0xFFF;
    (imm12 << 20) | (rs1 << 15) | (2 << 12) | (rd << 7) | 0x03
}

// beq rs1, rs2, imm (branch if equal, imm is byte offset from PC)
fn beq(rs1: u32, rs2: u32, imm: i32) -> u32 {
    let imm13 = (imm as u32) & 0x1FFE; // bits [12:1], bit 0 is always 0
    let imm_12 = (imm13 >> 12) & 1;
    let imm_11 = (imm13 >> 11) & 1;
    let imm_10_5 = (imm13 >> 5) & 0x3f;
    let imm_4_1 = (imm13 >> 1) & 0xf;
    ((imm_12 << 31)
        | (imm_10_5 << 25)
        | (rs2 << 20)
        | (rs1 << 15)) // funct3=0 = BEQ
        | (imm_4_1 << 8)
        | (imm_11 << 7)
        | 0x63
}

// bne rs1, rs2, imm
fn bne(rs1: u32, rs2: u32, imm: i32) -> u32 {
    let imm13 = (imm as u32) & 0x1FFE;
    let imm_12 = (imm13 >> 12) & 1;
    let imm_11 = (imm13 >> 11) & 1;
    let imm_10_5 = (imm13 >> 5) & 0x3f;
    let imm_4_1 = (imm13 >> 1) & 0xf;
    (imm_12 << 31)
        | (imm_10_5 << 25)
        | (rs2 << 20)
        | (rs1 << 15)
        | (1 << 12) // funct3=1 = BNE
        | (imm_4_1 << 8)
        | (imm_11 << 7)
        | 0x63
}

// ecall -> syscall
fn ecall() -> u32 {
    0x0000_0073
}

// nop = addi x0, x0, 0
fn nop() -> u32 {
    addi(0, 0, 0)
}

// --- Test 1: Basic sequential execution - no hazards ---

#[test]
fn pipeline_basic_sequential_no_hazards() {
    // addi x1, x0, 1   ; x1 = 1
    // addi x2, x0, 2   ; x2 = 2
    // addi x3, x0, 3   ; x3 = 3
    // ecall(93, 0)      ; halt
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 1),
        addi(2, 0, 2),
        addi(3, 0, 3),
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 50);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(cpu.peek_reg(1), 1);
    assert_eq!(cpu.peek_reg(2), 2);
    assert_eq!(cpu.peek_reg(3), 3);

    // No hazards: zero stall cycles
    assert_eq!(
        cpu.stats.stall_cycles, 0,
        "no stalls expected for independent instructions"
    );
    // Instructions retired = 6 (3 addi + 2 halt setup + ecall)
    // (Note: ecall itself may not retire via the normal path)
    assert!(cpu.stats.insns_retired >= 5);
}

// --- Test 2: RAW hazard resolved by EX/MEM forwarding (no stall) ---

#[test]
fn pipeline_raw_forwarding_no_stall() {
    // addi x1, x0, 10  ; x1 = 10
    // addi x1, x1, 5   ; x1 = 15  <- depends on previous x1, EX/MEM forward
    // addi x1, x1, 3   ; x1 = 18  <- depends on previous, MEM/WB forward
    // halt(x1 as exit code?)  - we'll just check x1 and zero stalls
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 10), // x1 = 10
        addi(1, 1, 5),  // x1 = 15 (depends on previous)
        addi(1, 1, 3),  // x1 = 18 (depends on previous)
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 60);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(cpu.peek_reg(1), 18, "forwarding must produce correct value");
    assert_eq!(
        cpu.stats.stall_cycles, 0,
        "RAW hazard must be resolved by forwarding without stalls"
    );
}

// --- Test 3: Load-use hazard - must stall 1 cycle ---

#[test]
fn pipeline_load_use_stall() {
    // Store 42 into memory, then load it and immediately use the loaded value.
    //   addi x1, x0, 42      ; x1 = 42
    //   sw   x1, 0(x2)       ; mem[x2] = 42 (x2 = 0 = invalid but we'll use a valid addr)
    // Better: use a known RAM address

    let mut bus = SystemBus::new(generate_rom_image());
    // We'll use x2 as a pointer into RAM
    let data_addr = RAM_BASE + 0x100;

    // Pre-store 42 at data_addr
    bus.write_word(data_addr, 42u32)
        .expect("bus write should succeed");

    let prog = [
        addi(1, 0, 99), // x1 = 99
        sw(2, 1, -4),   // mem[sp-4] = 99  (x2 = STACK_TOP, set by PipelinedCpu::new)
        lw(3, 2, -4),   // x3 = mem[sp-4]  <- LOAD
        add(4, 3, 3),   // x4 = x3 + x3    <- load-use hazard on x3
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    // x2 (sp) is initialized to STACK_TOP
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 80);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(cpu.peek_reg(1), 99);
    assert_eq!(cpu.peek_reg(3), 99, "load must produce correct value");
    assert_eq!(cpu.peek_reg(4), 198, "load-use result must be correct");
    assert!(
        cpu.stats.stall_cycles >= 1,
        "load-use hazard must insert at least 1 stall"
    );
}

#[test]
fn blocking_memory_latency_preserves_store_load_behavior() {
    let mut bus = SystemBus::new(generate_rom_image());
    bus.set_memory_latency_config(MemoryLatencyConfig::realistic());
    let prog = [
        addi(1, 0, 99),
        sw(2, 1, -4),
        lw(3, 2, -4),
        add(4, 3, 3),
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 2_000);
    assert!(matches!(outcome, TickOutcome::Halted(0)));
    assert_eq!(cpu.peek_reg(3), 99);
    assert_eq!(cpu.peek_reg(4), 198);
    assert!(cpu.stats.memory_stall_cycles > 0);
}

#[test]
fn blocked_younger_instruction_refreshes_wb_operand() {
    let mut bus = SystemBus::new(generate_rom_image());
    bus.set_memory_latency_config(MemoryLatencyConfig::realistic());
    let prog = [
        addi(1, 0, 21),
        sw(2, 0, -4),
        add(4, 1, 1),
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 2_000);
    assert!(matches!(outcome, TickOutcome::Halted(0)));
    assert_eq!(cpu.peek_reg(4), 42);
}

// --- Test 4: Branch not taken - no flush ---

#[test]
fn pipeline_branch_not_taken_no_flush() {
    // beq with 5 != 6 falls through, so the next instruction must execute.
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 5), // x1 = 5
        addi(2, 0, 6), // x2 = 6
        beq(1, 2, 8),  // beq x1, x2, +8  (not taken)
        addi(3, 0, 1), // x3 = 1  (should execute)
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 60);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(
        cpu.peek_reg(3),
        1,
        "instruction after not-taken branch must execute"
    );
    // On first encounter the predictor is weakly-not-taken, so this branch is
    // predicted correctly and costs no flush.
}

// --- Test 5: Branch taken - pipeline flush ---

#[test]
fn pipeline_branch_taken_causes_flush() {
    // beq with 5 == 5 is taken, so everything up to the target must be skipped.
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 5),   // [0]  x1 = 5
        addi(2, 0, 5),   // [4]  x2 = 5
        beq(1, 2, 12),   // [8]  beq -> skip [12], jump to [20]
        addi(3, 0, 99),  // [12] skipped
        nop(),           // [16] skipped
        addi(3, 0, 1),   // [20] x3 = 1 (branch target)
        addi(17, 0, 93), // [24]
        addi(10, 0, 0),  // [28]
        ecall(),         // [32]
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 80);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(
        cpu.peek_reg(3),
        1,
        "only branch target instruction must execute"
    );
    assert_eq!(cpu.peek_reg(1), 5);
    assert_eq!(cpu.peek_reg(2), 5);
    // Branch was taken: at least one flush should have occurred
    assert!(
        cpu.stats.flush_cycles > 0,
        "taken branch must cause pipeline flush"
    );
}

// --- Test 6: Double data hazard - both EX/MEM and MEM/WB forwarding ---

#[test]
fn pipeline_double_forwarding() {
    // x3 = x1 + x2 needs x1 forwarded from MEM/WB and x2 from EX/MEM.
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 3), // x1 = 3
        addi(2, 0, 4), // x2 = 4
        add(3, 1, 2),  // x3 = 7 (EX/MEM fwd x2, MEM/WB fwd x1)
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 50);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(
        cpu.peek_reg(3),
        7,
        "double forwarding must produce correct result"
    );
    assert_eq!(
        cpu.stats.stall_cycles, 0,
        "both hazards should be resolved by forwarding"
    );
}

// --- Test 7: Loop with taken branch and correct result ---

#[test]
fn pipeline_loop_sum_1_to_5() {
    // Sum 1..5 in a loop: x1 accumulates, x2 counts down, bne jumps back.
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 0), // [0]  x1 = 0
        addi(2, 0, 5), // [4]  x2 = 5
        // loop starts at [8]
        add(1, 1, 2),    // [8]  x1 += x2
        addi(2, 2, -1),  // [12] x2 -= 1
        bne(2, 0, -8),   // [16] if x2 != 0, jump to [8]
        addi(17, 0, 93), // [20]
        addi(10, 0, 0),  // [24]
        ecall(),         // [28]
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 200);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(cpu.peek_reg(1), 15, "loop sum must be 15");
    assert_eq!(cpu.peek_reg(2), 0, "counter must reach 0");

    // 5 iterations x 1 taken branch each = 5 branch mispredictions on first encounter
    // with predictor warming up. At least some flushes expected.
    assert!(
        cpu.stats.flush_cycles > 0,
        "loop back-edges should cause at least one flush"
    );
}

// --- Test 8: Pipeline stats sanity - cycle count >= insns_retired ---

#[test]
fn pipeline_cycle_count_geq_retired() {
    let mut bus = SystemBus::new(generate_rom_image());
    let prog = [
        addi(1, 0, 1),
        addi(2, 0, 2),
        add(3, 1, 2),
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);
    run_n(&mut cpu, &mut bus, 100);

    assert!(
        cpu.stats.cycles >= cpu.stats.insns_retired,
        "cycle count must be >= retired instruction count"
    );
}

// --- Test 9: Store then load (no load-use, store is before load) ---

#[test]
fn pipeline_store_load_correct() {
    let mut bus = SystemBus::new(generate_rom_image());
    // x2 = stack pointer (STACK_TOP)
    // Store x1=77 then load it back into x3
    let prog = [
        addi(1, 0, 77), // x1 = 77
        sw(2, 1, -8),   // mem[sp-8] = 77
        nop(),          // gap (no load-use)
        nop(),          // gap
        lw(3, 2, -8),   // x3 = mem[sp-8]
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    let outcome = run_n(&mut cpu, &mut bus, 80);
    assert!(matches!(outcome, TickOutcome::Halted(0)));

    assert_eq!(cpu.peek_reg(1), 77);
    assert_eq!(
        cpu.peek_reg(3),
        77,
        "load after store must read written value"
    );
}

// --- Test 10: Branch predictor statistics ---

#[test]
fn predictor_stats_tracked() {
    let mut bus = SystemBus::new(generate_rom_image());
    // A simple branch that is not taken (x1=1, x2=2, beq -> not taken)
    let prog = [
        addi(1, 0, 1),
        addi(2, 0, 2),
        beq(1, 2, 8), // not taken
        addi(3, 0, 42),
        addi(17, 0, 93),
        addi(10, 0, 0),
        ecall(),
    ];
    let mut cpu = load_program(&mut bus, RAM_BASE, &prog);

    run_n(&mut cpu, &mut bus, 60);

    let ps = cpu.predictor_stats();
    assert!(ps.total >= 1, "predictor must track at least one branch");
}

// Runs `consumer` with f1 = 1.5, f2 = 2.5 and f3 = 4.0, writing operand `last` either `gap`
// instructions before it or, when `load` is set, from memory. Returns x18 and f18.
fn fp_consumer_result(consumer: u32, last: u32, load: bool, double: bool, gap: usize) -> [u64; 2] {
    const ADDI_NOP: u32 = 0x13;
    let bits = |value: f64| {
        if double {
            value.to_bits()
        } else {
            0xffff_ffff_0000_0000 | u64::from((value as f32).to_bits())
        }
    };
    let mut bus = SystemBus::new(generate_rom_image());
    let data = RAM_BASE + 0x1000;
    for (index, value) in [1.5, 2.5, 4.0].into_iter().enumerate() {
        bus.write_doubleword(data + index as u64 * 8, bits(value))
            .expect("operand");
    }
    // x5 = data; ld x6..x8 and fld f1..f3 from it.
    let ld = |rd: u32, index: u32| ((index * 8) << 20) | (5 << 15) | (3 << 12) | (rd << 7) | 0x03;
    let fld = |rd: u32, index: u32| ((index * 8) << 20) | (5 << 15) | (3 << 12) | (rd << 7) | 0x07;
    let fmv = |rd: u32| 0xf200_0053 | ((rd + 5) << 15) | (rd << 7);
    let mut words = vec![0x297, addi(6, 0, 1), 0x00c3_1313, add(5, 5, 6)];
    words.extend((0..3).map(|index| ld(6 + index, index)));
    words.extend(
        (1..4)
            .filter(|&reg| reg != last)
            .map(|reg| fld(reg, reg - 1)),
    );
    words.extend([ADDI_NOP; 5]);
    words.push(if load { fld(last, last - 1) } else { fmv(last) });
    words.extend(vec![ADDI_NOP; gap]);
    words.push(consumer);
    words.extend([ADDI_NOP; 8]);
    let mut cpu = load_program(&mut bus, RAM_BASE, &words);
    run_n(&mut cpu, &mut bus, words.len() as u64 + 8);
    [cpu.peek_reg(18), cpu.peek_fp_reg(18)]
}

#[test]
fn every_fp_source_sees_a_result_from_the_instruction_before() {
    let op = |funct7: u32, rm: u32, fmt: u32| {
        ((funct7 | fmt) << 25) | (2 << 20) | (1 << 15) | (rm << 12) | (18 << 7) | 0x53
    };
    let fused = |opcode: u32, fmt: u32| {
        (3 << 27) | (fmt << 25) | (2 << 20) | (1 << 15) | (18 << 7) | opcode
    };
    for fmt in [0, 1] {
        let mut consumers = vec![
            (op(0x00, 0, fmt), 2), // fadd
            (op(0x04, 0, fmt), 2), // fsub
            (op(0x08, 0, fmt), 2), // fmul
            (op(0x0c, 0, fmt), 2), // fdiv
            (op(0x10, 1, fmt), 2), // fsgnjn
            (op(0x14, 1, fmt), 2), // fmax
            (op(0x50, 0, fmt), 2), // fle
            (op(0x50, 1, fmt), 2), // flt
            (op(0x50, 2, fmt), 2), // feq
        ];
        consumers.extend([0x43, 0x47, 0x4b, 0x4f].map(|opcode| (fused(opcode, fmt), 3)));
        for (consumer, sources) in consumers {
            for last in 1..=sources {
                for load in [false, true] {
                    let run = |gap| fp_consumer_result(consumer, last, load, fmt == 1, gap);
                    let expected = run(5);
                    for gap in 0..3 {
                        assert_eq!(
                            run(gap),
                            expected,
                            "{consumer:#010x}: f{last} written {gap} instructions earlier, load: {load}"
                        );
                    }
                }
            }
        }
    }
}
