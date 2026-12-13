# Dorado (D1) Processor: Implementation Spec

Research notes for a hardware-accurate emulator. Everything here is about the processor: the control
section, the data section, and the processor side of the memory and IFU interfaces.

## Citation keys

| Key | Source |
|---|---|
| `M nnn` | `scratchpad/txt/Dorado_Hardware_Manual_Sep1981.txt`, line nnn (primary source) |
| `MA nnn` | `scratchpad/pdf/indigo__doradodocs__DoradoManual-A.press!8.txt` (a cleaner extraction of the same manual; used where the primary text is garbled) |
| `MF nnn` | `scratchpad/pdf/indigo__doradodocs__DoradoManual-Figs.press!8.txt` (the manual's figures) |
| `L nnn` | `D1Lang.Mc!14`, converted to `scratchpad/dorado/D1Lang.Mc_14.txt` |
| `ALU nnn` | `D1Alu.Mc!3`, converted to `scratchpad/dorado/D1Alu.Mc_3.txt` |
| `UA nnn` | `scratchpad/pdf/indigo__doradodocs__DoradoMicroAssembler.Press!8.txt` |
| `SIM:file nnn` | Midas Dorado simulator and reset sources, `scratchpad/dorado/sim/<file>` (CR-converted from `chm/_cd8_/doradosource/MidasDoradoSources.dm!27_/`). This is Midas's own software model of the processor, so it is strong evidence of intended behaviour but is not the hardware. |
| `BOOT nnn` | `scratchpad/txt/Dorado_Booting_Operation_and_Mechanisms_Apr80.txt` |

**Number notation:** all numbers are octal unless marked decimal. Bit 0 is the most significant bit
(the Xerox convention). `x[a:b]` is a bit field, inclusive, with a <= b counted from the MSB.

**Markers:** **OPEN** marks a point the sources leave unclear; the implementer has to choose.
**CONFLICT** marks sources that disagree; both readings are given.

---

## 1. Microinstruction format

### 1.1 Fields
Each microinstruction is 34 data bits plus 2 parity bits, 36 bits in all (M 641-663, M 729-731;
L 104-120).

| Bits (0 = MSB) | Field | Width | Meaning |
|---|---|---|---|
| 0-3 | RSTK[0:3] | 4 | RM address (low 4 bits), or the stack-pointer adjust when the instruction references the stack |
| 4-7 | ALUF[0:3] | 4 | ALUFM address, which selects the ALU operation. For shifts, ALUF[0:2] is the mask/Md control and ALUF[3] selects ALUFM 016 or 017 |
| 8-10 | BSEL[0:2] | 3 | B source / constant |
| 11-13 | LC[0:2] | 3 | Load control for RM and T |
| 14-16 | ASEL[0:2] | 3 | A source; also memory-reference start and shift |
| 17 | BLOCK | 1 | Block (I/O tasks) or StackSelect (emulator, task 0) |
| 18-25 | FF[0:7] | 8 | Function field; also the high branch address or a constant byte |
| 26-33 | JCN[0:7] | 8 | Jump control |

FF subfields: FA = FF[0:1], FB = FF[2:4], FC = FF[5:7] (M 1044-1047; L 104-120).

### 1.2 IM halves and parity
- IM is physically two 17-bit halves, each with its own parity bit (MF 960-980; M 660-663).
  - **Left half:** RSTK, ALUF, BSEL, LC, ASEL (17 bits) plus parity P016.
  - **Right half:** BLOCK, FF, JCN (17 bits) plus parity P1733.
- Parity is **odd** over each 17-bit half plus its parity bit (M 660-663, M 7212-7231).
- If **both** halves have bad parity, the instruction is a **breakpoint** rather than an error
  (M 724, M 7214-7216). D1Lang defines a BRKP field at octal positions 42-43, with `BREAKPOINT =
  BRKP[3]`, which sets both bad-parity bits (L 42-43, L 486). The DATA macro's parity computation
  is at L 1013-1034.
- How IM is written, and the byte numbering used when it is read, are in section 3.11.

### 1.3 FF validity (FFok)
- FF is interpreted as a function only when **FFok = (BSEL < 4) AND (JCN >= 020)**
  (M 1227-1230; SIM:d1simdec.bcpl 101).
  - BSEL >= 4 means FF is a constant byte.
  - JCN < 020 means FF is the high 8 bits of a long jump or call.
- The function actually decoded is **FFfunc = (ASEL < 4) ? (FF & 077) : FF** (SIM:d1simdec.bcpl 102;
  M 1044-1047, M 1232-1234).
  - When ASEL starts a memory reference (ASEL 0-3), FA = FF[0:1] is consumed as the reference
    modifier. Only FF[2:7] then selects a function, so only functions 000-077 are reachable.
  - A memory reference therefore cannot be combined with an FF function >= 100.

---

## 2. Timing, pipeline, bypassing

### 2.1 Clocks and cycles
- The clock period is nominally 30 ns decimal; footnote M 575 says it was actually 32 ns.
- One microinstruction cycle is 2 clocks, nominally 60 ns, with phases t0..t4 (M 530-576, Table 4
  at M 580-637).
- The baseboard sets the clock period to 64 ns per cycle (M 7486-7487).
- An emulator can treat the cycle as the atomic step. Ordering effects inside a cycle, and between
  cycles, are given below.

### 2.2 Pipeline (M 530-576, M 561-563)
- **t0:** MIR is loaded with the instruction at the address selected during the previous cycle.
- **First half of the cycle:** RM/STK and T are read.
- **t1-t3:** the ALU operates.
- **t3-t4:** RM, T and the other data registers are written from Pd or Md.
- Control registers load at **t2**: StkP, RBase (bypassed), Cnt, ALUFM, TIOA, MemBase, Link.
- Data registers load at **t3**: Q, ShC, and so on.
- Table 4 (M 580-637) gives the exact load time of each register.

### 2.2a Register load times (Table 4, M 580-637)
| Register | Load time | Notes |
|---|---|---|
| MIR, CIA | t0 | |
| TPC | t2 | Reading or writing it takes 3 cycles |
| Link | t2 | |
| StkP | t2 | A new value is visible to a read in the same instruction |
| RBase | t2 | RAM written at t3, bypassed |
| Cnt | t2 | |
| ALUFM | t2 | Output valid t1-t3 |
| TIOA | t2 | |
| MemBX | t2 | |
| MemBase | t2 | |
| BrkIns | t2 | |
| Br | t2 | |
| CFlags | t2 | |
| ShC | t3 | From RF<-A, WF<-A, ShC<-B; at t1 for the FF/BSEL-controlled shift |
| Q | t3 | All Q sources, including Multiply and Divide |
| PC | t3 | |
| Mcr | t3 | |
| ProcSRN | t3 | |
| TestSyndrome | t3 | |
| Pipe0-2 | t3 | |
| Pipe5 | t3 | |
| RM, STK, T | ShC | Bypassed. "ShC" in Table 4 here appears to be an OCR rendering of a clock-phase name. **OPEN:** the phase is probably the second half of the cycle, i.e. t3-t4 (M 561-563). |
| Md | t5 | "Mel" in the OCR text, bypassed |

Implementation consequence: anything loaded at t2 is visible to the **next** instruction. Registers
loaded at t3 also become visible to the next instruction (MIR loads at t0 of the next cycle).
Within one instruction, every read uses the old values, except the cases the manual calls out:
- StkP: the modified value is readable in the same instruction.
- Cnt: the decrement happens after the test.

### 2.3 Bypassing (M 561-563; glossary M 7781)
- If instruction i writes RM (or a STK word) or T, and instruction i+1 reads the same location,
  hardware bypass delivers the new value to i+1. An emulator that commits each instruction's
  writes before decoding the next one gets this for free.
- Parity is **not** checked on a bypassed read (M 7033-7231).
- **RBase.** RBase changes at t2 and is bypassed, so a following instruction sees the new RBase.
  The instruction that executes `Pointers<-B` still uses the **previous** RBase (M 770-772).

### 2.4 Multi-cycle operations
| Operation | Duration / rule | Source |
|---|---|---|
| IM read or write, RdTPC, LdTPC | 3 cycles (6 clocks), phases t1a-t1d | M 1992-1993; MF 1058-1170 |
| MidasStrobe<-B | 3 cycles | M 2037-2081 |
| Wakeup to task switch | at least 2 cycles: wakeup at t0, priority encode, BNT clocked at t2, CTASK loaded at t4 | M 1577-1656 |

### 2.5 Md availability (M 2220-2234)
- **Deferred use** (via LC, `T<-Md` / `RM<-Md`) may be in the instruction **immediately after**
  the Fetch.
- **Immediate use** (A<-Md, B=Md, or ShMd) must be at least the **second** instruction after the
  Fetch.
- An earlier use causes Hold until the data is ready (section 7).

---

## 3. Control section

### 3.1 Tasks
- There are 16 tasks, 0-15; 15 has the highest priority (M 1577-1656, M 4636-4757).
- **Task 0 (emulator):**
  - is always ready, has no Ready flop, and cannot block;
  - uses the BLOCK bit as StackSelect instead (M 1577-1656).
- **Task 15:** the fault task.
- **Task 12 (octal):** the hold/task simulator (TASKSIM) wakes this task (M 4609; M 1535-1553).
- Standard task assignments are in Table 22 (M 4597-4612).
- **Per-task state** (Table 4, M 580-637, "Task Specific = yes"):
  - TPC
  - Link
  - RBase
  - TIOA
  - MemBase
  - T
  - Md (each task has its own most-recent fetch data)
  - saved branch conditions (M 1182-1190)
  - Ready flop (task 0 has none)
- **Global, not per-task** (Table 4 "no"): MIR, CIA, IM, CTASK, StkP, Cnt, ALUFM, MemBX, ShC, Q,
  RM, STK, IFUM, BrkIns, PC, Br, MapBuf, DBuf, CFlags, Mcr, Asrn, ProcSRN, TestSyndrome, and
  Pipe0-5.
  - Because RBase, MemBase and TIOA are per task, an emulator should store them as arrays indexed
    by task.
  - The IFU reinitialises task 0's RBase and MemBase at each IFUJump (3.7).

### 3.2 Task switching (M 1577-1656, M 4636-4757; SIM:d1simcon.bcpl 95-130, 295-306)
- **Wakeups:**
  - Device wakeup lines are sampled at t0 and priority-encoded; the result, BNT (Best Next Task),
    is clocked at t2.
  - CTASK (current task) is loaded at t4, so a wakeup takes effect at least 2 cycles later.
- **When a switch happens.** At an instruction boundary, the processor switches to BNT when either:
  - BNT > CTASK (preemption), or
  - the current instruction is in a non-emulator task, has BLOCK = 1, and BNT is lower.
- **Ready flop.** A task's Ready flop:
  - is set by a device wakeup, by `Wakeup[n]` (FF 360-377), or when the task is preempted;
  - is cleared when the task blocks or when it is switched to (SIM:d1simcon.bcpl 100-110).
  - Task 0 is always ready.
- **TPC.** On a switch, the current task's next address (NEXT) is saved in its TPC, and the new
  task's TPC becomes the next address.
- **TaskingOff (FF 142):** inhibits switching.
  - It is atomic: if a switch is pending at the same time, the instruction is held
    (SIM:d1simcon.bcpl 321, 332).
- **TaskingOn (FF 143):** re-enables switching.
  - **CONFLICT:** M 1641-1642 says the effect is delayed by at least 2 instructions. UA 2122 says it
    takes effect at the next instruction. Follow the manual.
- **"Next lies" (M 2027-2033, M 4652-4681):**
  - If an instruction is held (section 7) and a switch to a higher task is pending, the higher task
    runs and the held instruction is re-executed later.
  - If it is held without a switch, the instruction repeats ("RepeatCurrent"; SIM:d1simcon.bcpl
    295-306).
  - Because of this, the NEXT/TPC values seen by Midas may not equal the instruction actually
    executed next.
- **Illegal sequences:** see M 4739-4757. Among them: blocking in the emulator, and STK references
  outside the emulator.

### 3.3 Next-address formation: JCN encodings
Sources: MF 903-980; manual figure M 8343-8417; L 972-1054; SIM:d1simcon.bcpl 223-265.

- CIA is the 12-bit current instruction address. The quadrant is CIA[0:3]; the page is CIA[0:5]
  (64 decimal words).
- TNIA is "this task's next instruction address".

| JCN pattern | Type | TNIA |
|---|---|---|
| 000-017 (`0000jjjj`) | Long jump / long call | CIA[0:3] (quadrant), then FF[0:7], then JCN[4:7]. FF is address, not a function. |
| `10jjjjjj` (200-277) | Local jump / call | CIA[0:5] (page), then JCN[2:7] |
| `11jjjjjj` (300-377) | Global call | CIA[0:3], then JCN[2:7], then 000000. Targets are the first word of each page in the quadrant. |
| JCN[0]=0, JCN[5:7] != 7, JCN[1:4] != `000x` | Conditional branch | CIA[0:5], then TNIA[10:15] = JCN[1], JCN[2], 0, JCN[3], JCN[4], R, where R is the branch-condition result |
| `0x1nn111` (047, 057, 067, 077) | IFUJump[n], n = JCN[3:4] | CIA[0:3], then IFaddr[4:13] from the IFU, then n |
| 107 | Return | Link (12 bits) |
| 117, 127, 137 | unused | **OPEN.** The simulator treats them as undefined. |
| 147 | RdTPC | see 3.11 |
| 157 | LdTPC | see 3.11 |
| 167 | Read IM | see 3.11 |
| 177 | Write IM | see 3.11 |
| 027, 037 | undefined | The simulator yields TNIA = 0 (SIM:d1simcon.bcpl ~260). **OPEN.** |

Notes on the conditional-branch targets:
- The **false** (R = 0) targets within the page are 04, 06, 20-26 (even), 40-46 (even) and 60-66
  (even). The **true** target is false+1.
- **CONFLICT:** UA 2187 lists the false targets as "4, 6, 10..36". The figure (MF 903-980) and
  SIM:d1simcon.bcpl 260 both agree with the layout above. Use the figure.

### 3.4 Calls, returns and Link (M 1815-1827; MF 934-937)
- **Call rule.** A long, local, global or conditional transfer is a **Call** iff the *unmodified*
  target address has TNIA[12:15] = 0, that is, the target is a multiple of 16 decimal (M 1815-1818).
  "Unmodified" means before branch-condition or dispatch ORing.
- **What loads Link.** A Call, a Return and an IFUJump all load
  `Link <- (CIA & 177700) | ((CIA + 1) & 77)`: CIA+1 with wrap inside the page (M 1825-1827).
- **Precedence.** `Link<-B` (FF 147), `RWCPReg` (FF 176) and the dispatches overrule the call's
  Link load when they appear in the same instruction.
- **Return (JCN 107).** TNIA = Link. A JCN branch condition cannot coexist with Return, but an FF
  branch condition can; it ORs into bit 15, so the target is Link | 1 (M 1756-1768).

### 3.5 Branch conditions
Sources: Table 13 (M 1773-1784); L 943-954; SIM:d1simcon.bcpl 352-365.

The condition is selected by JCN[5:7] for a conditional JCN, or by FF 060-067.

| Code | Condition |
|---|---|
| 0 | ALU = 0 |
| 1 | ALU < 0 (ALU[0]) |
| 2 | Carry' (true when the ALU carry-out = 0) |
| 3 | Cnt=0&-1: true if Cnt = 0; Cnt is then decremented whether or not it was zero |
| 4 | R < 0 (RM/STK output bit 0) |
| 5 | R odd (RM/STK output bit 15) |
| 6 | IOAtten' in I/O tasks; Reschedule in the emulator (task 0) |
| 7 | Overflow (FF 067 only; JCN[5:7] = 7 is not a conditional jump) |

- **ALU conditions (0, 1, 2, 7)** test the previous ALU result.
  - Specifically, they test the branch-condition flip-flops saved for the **same task** at t3 of
    that task's previous instruction (M 1182-1190, M 1786-1793).
  - FreezeBC (FF 076) prevents the save, so ALU conditions keep their values across that
    instruction.
  - ALU=0 and ALU<0 are updated on every ALU operation. Carry and Overflow change only on
    arithmetic operations (M 1182-1190).
  - **OPEN:** whether "previous" means previous in this task or previous instruction overall.
    Reading of M 1182-1193: the BCs are saved per task in a RAM, so they come from the task's own
    previous instruction.
- **R < 0 and R odd** test the RM/STK value actually read. They do not see RisId substitution
  (M 881-882).
- **Two conditions at once.** If both JCN and FF specify a condition, the two results are **ORed**
  into TNIA[15] (M 1756-1768).
- **Cnt.** Decrement happens after the test (M 885-892); Cnt=0&-1 on Cnt = 0 yields true and Cnt
  becomes 177777. If `Cnt<-B` is in the same instruction, it overrules the decrement.

### 3.6 Dispatches (M 1872-1914)
- **BigBDispatch<-B (FF 070):** ORs B[8:15] into TNIA[8:15] of the **next** instruction of the same
  task.
- **BDispatch<-B (FF 071):** ORs B[13:15] into TNIA[13:15], on the same timing.
- These are implemented through Link, which is why a dispatch overrules a call's Link load.
- LdTPC clears a pending dispatch (M 1872-1914).
- **Multiply** (FF 072) also ORs Q[14] into TNIA[14] of the next instruction of the same task
  (section 4.9).

### 3.7 IFUJump (M 3477-3741, M 1932-1938)
- **Address.** TNIA = CIA[0:3], then IFaddr[4:13] from the IFU dispatch, then n. If an FF branch
  condition is present and true, bit 15 is ORed in (entry n|1).
- **IFU advance.**
  - With **no** FF branch condition, the IFU advances to the next opcode.
  - With a branch condition true, IFU advance is disabled (M 1932-1938, M 3734-3741).
- **Registers set at t0 of the first instruction of the opcode** (M 3551-3553), even on the
  BC-true path:
  - `RBase <- RBaseB` from the IFU decode (0 or 1).
  - `MemBase <- 0,MemBX,MemB[1:2]`, or `034 + MemB[1:2]`, per the IFU decode.
- **Faults.** If the IFU has a fault, NotReady, or a Reschedule pending, IFUJump goes to the
  reserved trap locations (3.12) instead.
- **Restrictions.**
  - PCF<-B (FF 100) must be at least 2 instructions before an IFUJump (M 3477-3700).
  - IFU references are disabled during FF 120-127 and 160-167 (M 2352-2356).
- **Saved StkP.** StkP is saved at t2 of each IFU-dispatched instruction for RestoreStkP (M 816 ff).

### 3.8 Hold (M 2013-2025, M 2363-2430)
- **Effect.** Hold converts the current instruction into a no-op `Goto[.]`: same address, no
  register writes, no memory start, no function side effects.
  - Branch conditions and pending dispatches are preserved.
  - Task switching can still occur (3.2).
- **Hold sources:**
  - Md not yet ready, on immediate or deferred use (2.5).
  - Memory address section busy: a new reference while the previous one has not been accepted.
  - DBuf busy (Store data).
  - Pipe or fault-info access too early.
  - StkError (4.1.3).
  - The hold simulator (HOLDSIM, 4.12).
  - TaskingOff while a switch is pending (3.2).
  - IFU not ready or an IFU error on IFUJump (handled via traps).
  - External hold request (ExtHoldReq; for example the baseboard or Midas).
- **Emulator rule.** Evaluate all Hold conditions from the instruction's decode *before*
  performing any side effect. If any is true, perform none.

### 3.9 TaskingOff / TaskingOn
See 3.2. Also:
- Any IM or TPC access (JCN 147-177) requires TaskingOff (M 1967-2010).
- MidasStrobe also requires TaskingOff (M 2037-2081).

### 3.10 RescheduleNow / Reschedule / NoReschedule (FF 103, 132, 133; M 3695-3706, M 4036-4070)
- **Reschedule (FF 132)** sets the reschedule flag.
  - When set, the next IFUJump in the emulator goes to the Reschedule trap (*14-17; see 3.12).
  - Emulator branch condition 6 tests it.
- **NoReschedule (FF 133)** clears the flag.
- **RescheduleNow (FF 103)** forces a reschedule trap at the next IFUJump.
  - **OPEN:** the exact difference from Reschedule. M 3695-3706 implies that RescheduleNow is
    immediate, while Reschedule is synchronised with the IFU.

### 3.11 IM and TPC access (M 1967-2010; MF 1045-1172; L 1041-1054)
All of these require TaskingOff. After any of them, execution continues at CIA+1 (wrapping within
the page), and Link is overwritten with CIA+1.

**Read IM (JCN 167)**
- The IM address comes from Link. RSTK[2:3] selects one of 4 bytes of the 36-bit word:
  - byte 0: RSTK[0:3], ALUF[0:3], BSEL[0]
  - byte 1: P016, BSEL[1:2], LC[0:2], ASEL[0:2]
  - byte 2: BLOCK, FF[0:7]
  - byte 3: P1733, JCN[0:7]
- The next instruction must do `B<-Link` (FF 177). It receives the **inverted** 9-bit byte on
  B[7:15] and ones on B[0:6] (M 1967-2010).

**Write IM (JCN 177)**
- The IM address comes from Link. B supplies 16 bits of data.
- The RSTK bits select what is written:

  | RSTK bit | Meaning |
  |---|---|
  | RSTK[3] | 1 = left half, 0 = right half |
  | RSTK[1] | 1 = write bad parity |
  | RSTK[2] | supplies the 17th (most significant) bit of the half: RSTK[0] for the left half, BLOCK for the right |

- D1Lang IMWR codes in RSTK (L 1043-1046):

  | Code | Name | Meaning |
  |---|---|---|
  | 3 | LHR0POK | left half, RSTK0 = 1, parity OK |
  | 7 | LHR0PBAD | left half, RSTK0 = 1, parity bad |
  | 1 | LHR0'POK | left half, RSTK0 = 0, parity OK |
  | 5 | LHR0'PBAD | left half, RSTK0 = 0, parity bad |
  | 2 | RHBPOK | right half, BLOCK = 1, parity OK |
  | 6 | RHBPBAD | right half, BLOCK = 1, parity bad |
  | 0 | RHB'POK | right half, BLOCK = 0, parity OK |
  | 4 | RHB'PBAD | right half, BLOCK = 0, parity bad |

- **Parity.** Hardware computes odd parity for the half. "Parity bad" inverts it.
  - **OPEN:** whether parity is computed over the 17 bits written or in some other way. Odd
    parity over the 17 data bits is the natural reading of M 7212-7231.
- **LoadRam's view.** The LoadRam item format packs "LHParityBad, RStk[0], RHParityBad, Block"
  into the 4-bit `extraIM` field; word0/word1 are the left/right 16-bit halves (BOOT 341-353).
  This is consistent with the above.

**RdTPC (JCN 147) and LdTPC (JCN 157)**
- The task number is B[12:15]. Data travels through Link.
  - **LdTPC:** TPC[task] <- Link.
  - **RdTPC:** Link <- TPC[task], **complemented**. Read it afterwards with `B<-Link`.
- **CONFLICT:** UA 1621-1624 says LdTPC/RdTPC also involve RSTK's low bit. D1Lang encodes them
  purely in JCN. Follow D1Lang and the manual.

### 3.12 Reserved IM locations
Source: Table 14, from the clean copy MA 2008-2028 (the primary text at M 1944-1963 is garbled).
`*` means "in each quadrant / relative to the IFU dispatch base".

| Location | Use |
|---|---|
| *0-3 | IFU map fault |
| *4-7 | IFU data parity error |
| *14-17 | Reschedule |
| *34-37 | IFU NotReady |
| *74-77 | IFUM parity error |
| 7776 | Midas Call |
| 7777 | Midas crash / breakpoint return |

- The trap address is ORed with the ones' complement of InsSet into bits 8:9. The Reschedule trap,
  for example, appears at 14-17, 114-117, 214-217 or 314-317.
- **OPEN:** exactly which high bits the trap vectors use. Implement as quadrant 0, `(~InsSet & 3)
  << 6 | offset`, and verify against microcode listings.

---

## 4. Data section

### 4.1 RM and STK (M 754-883)

#### 4.1.1 RM
- 256 decimal words of 16 bits, with byte parity.
- **Read address** = RBase[0:3], RSTK[0:3] (M 754-763).
  - For I/O tasks, SubTask[0:1] is ORed into RBase[2:3] (M 762-763, M 4711-4724).
  - **CONFLICT:** glossary M 7872 places the SubTask bits differently ("RBase[3]..RSTK[1]").
    Prefer the body text.
- **Write address** is normally the same as the read address. FF can modify it:
  - FF 040-057: write address = RBase, FF[4:7]. This forces an **RM** write even if the
    instruction reads STK.
  - FF 220-237: write address = FF[4:7], RSTK[0:3]. SubTask is **not** applied.
- **Write source** is given by LC (4.4).
- **RBase** (4 bits) is changed by:
  - FF 200-217: RBase <- FF[4:7]
  - FF 106: RBase <- B[12:15]
  - FF 107 Pointers<-B: MemBase <- B[3:7] and RBase <- B[12:15]. The instruction itself uses the
    old RBase (M 770-772).
  - The IFU, at the start of an opcode: RBase <- 0 or 1 (M 3551-3553).

#### 4.1.2 STK (emulator only; M 774-845)
**Structure**
- STK is a **separate** memory of 256 decimal words x 16 bits, with odd byte parity. It is not RM
  (M 774-779).
- When task 0 executes with BLOCK = 1 (StackSelect), RM is disabled and STK is referenced instead.
- STK is addressed by the 8-bit **StkP**.
  - StkP[0:1] selects one of 4 regions of 100 (64 decimal) words.
  - StkP[2:7] is the word within the region. Valid words are 1-77; StkP[2:7] = 0 means the stack is
    empty.
  - StkP[0:1] never changes on an adjust (M 783-790, M 806-808).
  - UA 1755's "one of two stacks" is out of date; use the 4 regions.

**Adjust (Table 6, M 793-806)**
- RSTK[1:3] is a signed 3-bit value that is added to StkP[2:7]:

  | RSTK[1:3] | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
  |---|---|---|---|---|---|---|---|---|
  | Adjust | 0 | +1 | +2 | +3 | -4 | -3 | -2 | -1 |

- The new StkP is visible at t2 (Table 4).
- **Addresses** (M 781-783):
  - The **unadjusted** StkP is always the read address.
  - It is **normally** also the write address. ModStkPBeforeW (FF 027) makes the write use the
    **adjusted** StkP.
  - So a push writes with ModStkPBeforeW and +1; a pop reads the old top with -1.

**StkError** (M 810-818)
- StkError = BLOCK & Emulator & ( S + adj < 0 OR S + adj > 77 OR (RSTK[0] & (S = 0 OR S + adj = 0))
  ), where S = StkP[2:7] and adj is the signed value of RSTK[1:3].
  - Overflow means S + adj > 77; underflow means S + adj < 0.
  - RSTK[0] = 1 adds the "original or final StkP = 0" underflow check. The assembler sets it when
    reading STK and incrementing, or when writing at the modified address and decrementing
    (M 828-838).
  - **OPEN:** the primary text of the overflow bound is garbled ("> n 8"). The prose (M 786) says
    "increment StkP[2:7] > 77", so the bound is 77.
- **Effect.**
  - StkError causes **Hold**: the instruction does not execute.
  - It also wakes task 15 (the fault task).
  - StkOvf and StkUnd are latched in flip-flops, read by `Pd<-Pointers` (bits 8 and 9). The flops
    are recomputed at the next emulator stack operation (M 818-824).

**Other StkP operations**
- **StkP<-B** (FF 144): StkP <- B[8:15].
  - It is illegal together with a STK read or write. For example, `T<-Stack, StkP<-T` leaves StkP
    unchanged (M 840-843).
  - Read StkP back with `Pd<-TIOA&StkP` (FF 266, bits 8:15).
- **RestoreStkP** (FF 145): StkP <- the value saved at t2 of the last IFU-dispatched instruction
  (M 845 ff).

#### 4.1.3 RM and STK parity
- The read parity is checked as RAMPE (section 8), but not when the read is bypassed or when RisId
  substitutes the IFU.

### 4.2 T (M 908-912)
- One 16-bit register **per task**.
- Read on the A path (ASEL 6, or FF 021) and on the B path (BSEL 2). Written by LC (4.4).

### 4.3 Q and Cnt
- **Q** (M 896-905): 16 bits, shared by all tasks.
  - Loaded by `Q<-B` (FF 073), or by BSEL = 3 combined with an external B source (4.6).
  - Shifted by `Q lsh 1` (FF 150) and `Q rsh 1` (FF 151); both shift in 0.
  - Read by A<-Q (FF 023) and B<-Q (BSEL 3).
  - Multiply and Divide modify it (4.9).
- **Cnt** (M 885-892): 16 bits, shared by all tasks.
  - `Cnt<-B` (FF 146).
  - `Cnt<-small constant` (FF 340-357) loads 1-16 decimal: the value is FF[4:7], with 0 meaning
    16 decimal, so Cnt[11] = 1 iff FF[4:7] = 0 (M 1397-1398).
  - `Pd<-Cnt` (FF 264) gives the value **before** any decrement in the same instruction.
  - Decremented by branch condition 3 (3.5).

### 4.4 LC: load control (Table 10, M 1203-1218)
| LC | T | RM/STK |
|---|---|---|
| 0 | none | none |
| 1 | T <- Pd | none |
| 2 | T <- Md | RM <- Pd |
| 3 | T <- Md | none |
| 4 | none | RM <- Md |
| 5 | T <- Pd | RM <- Md |
| 6 | none | RM <- Pd |
| 7 | T <- Pd | RM <- Pd |

- **TgetsMd** (FF 075) with LC = 5 turns it into T <- Md and RM <- Md. TgetsMd with any other LC is
  illegal.
- **Md** here is the "deferred" Md: the data of this task's most recent fetch (2.5).

### 4.5 BSEL: B source (Table 7, M 927-938; SIM:d1simdec.bcpl 385-391)
| BSEL | B |
|---|---|
| 0 | Md |
| 1 | RM/STK (or the IFU via RisId) |
| 2 | T (or the IFU via TisId) |
| 3 | Q. If an external B source is selected in FF, the external source drives B instead, and Q <- B. |
| 4 | 0,,FF (high byte 0, low byte FF) |
| 5 | 377,,FF |
| 6 | FF,,0 |
| 7 | FF,,377 |

- **Constants.** BSEL >= 4 makes FF a constant, so no FF function executes (1.3).
- **Shift with a constant BSEL.** With ASEL = 7 and BSEL >= 4, the shift is FF-controlled instead
  (4.10) and the B source is forced to Q (M 1502-1506).
- **External B sources** are FF 160-177 (L 742-766; FFBSL1@ at L 227). See the FF table (4.11).
  - **Slow sources** (memory and control-section sources: FaultInfo, Pipe0-5, Config, DBuf,
    Link/CPReg) cannot feed arithmetic. Only data movement is allowed: the ALU op must be B
    (M 961-970).
  - The **IFU sources** (PCX', EventCnt, IFUM) may feed the ALU, unless the previous instruction
    used a slow source.

### 4.6 ASEL: A source and memory-reference start
Sources: Tables 8a/8b (M 1003-1042); crib M 9411-9442; L 575-606; SIM:d1simdec.bcpl 244-257.

**When FFok** (FA = FF[0:1] modifies the reference):

| ASEL | FA=0 | FA=1 | FA=2 | FA=3 | A source |
|---|---|---|---|---|---|
| 0 | PreFetch | Map (emulator, fault task) / IOFetch (I/O tasks) | LongFetch | Store | RM/STK |
| 1 | DummyRef | Flush (emulator, fault task) / IOStore (I/O tasks) | IFetch | Fetch | RM/STK |
| 2 | Store | Store | Store | Store | A <- Md / Id / Q / T for FA = 0/1/2/3 |
| 3 | Fetch | Fetch | Fetch | Fetch | A <- Md / Id / Q / T for FA = 0/1/2/3 |
| 4 | none | | | | A <- RM/STK |
| 5 | none | | | | A <- Id (IFU data) |
| 6 | none | | | | A <- T |
| 7 | shift | | | | A <- shifter (4.10) |

**When not FFok:**

| ASEL | Reference | A source |
|---|---|---|
| 0 | Store | RM |
| 1 | Fetch | RM |
| 2 | Store | T |
| 3 | Fetch | T |
| 4-7 | as above | as above |

**Memory reference address (Mar)**
- Mar is a copy of the A bus on every reference, and also on FF 120-127 (M 479-485, M 1082-1083).
- The virtual address is BR[MemBase] + Mar; see the memory spec.
- **"Long" references** (LongFetch, BrLo/BrHi loads) take the high address bits from B. See
  M 2150-2208.

**FF A-source overrides (FF 000-023)**
- FF 000-017: A <- FF[4:7] (a constant 0-17).
- FF 020: A <- RM. FF 021: A <- T. FF 022: A <- Md. FF 023: A <- Q.
- These are legal only when ASEL is 0, 1, 4 or 7 (M 1051-1090).
- With ASEL = 7 (shift), the FF A-source is ORed with the shifter output. The A bus is low-true,
  so a NOT-A ALU op gives (ShiftData AND NOT FFsrc) (M 1051-1090).

**A<-Id (IFU operand)**
- Implemented by substituting the IFU onto the R or T path:
  - **RisIFdata** if BSEL is even.
  - **TisIFdata** if (BSEL & 3) != 2 (SIM:d1simdec.bcpl 434-436).
- **IFU advance.** The IFU advances its operand pointer whenever Id is consumed, via RisId (FF 034),
  TisId (FF 035) or A<-Id. IFetch does **not** advance it (M 2164-2169).

### 4.7 ALU and ALUFM
Sources: M 1094-1145, M 1156-1194; ALU 38-77; SIM:d1simasm.asm 72-259.

**ALUFM**
- ALUFM is 16 entries addressed by ALUF[0:3]. Each entry holds 6 useful bits:
  - ALUFM[0]: carry-in.
  - ALUFM[3:7]: the function v (5 bits). ALUFM[7] = 1 selects logic mode.
- **Writing:** `Pd<-ALUFMRW` (FF 262) gives Pd <- ALUFM[ALUF], and writes ALUFM[ALUF] <- B[8],
  B[11:15]. So B bit 8 is the carry-in and B[11:15] is v.
- **Reading:** `Pd<-ALUFMEM` (FF 263) gives:
  - Pd[0] = DMux data
  - Pd[8] = ALUFM[0] (carry-in)
  - Pd[11:15] = ALUFM[3:7]

**Function formula** (derived from, and checked against, the Midas table in SIM:d1simasm.asm 72-198)
- Let S1 = v bit ALUFM[3], S0 = ALUFM[4], S3 = ALUFM[5], S2 = ALUFM[6], M = ALUFM[7].
  - X = A | (S0 & B) | (S1 & ~B)
  - Y = (S2 & A & ~B) | (S3 & A & B)
- **Arithmetic (M = 0):** F = X + Y + cin. Cout is the carry out of bit 0 of the 16-bit sum.
- **Logic (M = 1):** F = ~(X ^ Y).

Complete function table (v in octal):

| v | F | v | F |
|---|---|---|---|
| 00 | A | 01 | ~A |
| 02 | A + (A & ~B) | 03 | ~(A & B) |
| 04 | A + (A & B) | 05 | ~(A & ~B) |
| 06 | A + A | 07 | -1 (all ones) |
| 10 | A \| B | 11 | ~(A \| B) |
| 12 | (A \| B) + (A & ~B) | 13 | ~B |
| 14 | A + B | 15 | XNOR(A, B) |
| 16 | A + (A \| B) | 17 | A \| ~B |
| 20 | A \| ~B | 21 | ~(A \| ~B) = ~A & B |
| 22 | A + ~B (A - B - 1) | 23 | A XOR B |
| 24 | (A \| ~B) + (A & B) | 25 | B |
| 26 | A + (A \| ~B) | 27 | A \| B |
| 30 | -1 | 31 | 0 |
| 32 | (A & ~B) - 1 | 33 | A & ~B |
| 34 | (A & B) - 1 | 35 | A & B |
| 36 | A - 1 | 37 | A |

- Arithmetic entries are shown for cin = 0; add cin. "-1" entries are X + all-ones.
- **OPEN:** the 74181-style aliasing above (entries 30/32/34/36) is taken from Midas. Check entries
  that no microcode uses against the hardware if possible.

**Standard ALUFM contents** (ALU 38-77): the microcode convention, loaded by microcode at
initialisation.

| ALUF | Name | Word (carry-in, v) |
|---|---|---|
| 0 | B | 25 |
| 1 | A (arithmetic) | 0 |
| 2 | A+B | 14 |
| 3 | A+B+1 | 214 (carry-in 1) |
| 4 | A-B | 222 |
| 5 | A-B-1 | 22 |
| 6 | AND | 35 |
| 7 | OR | 27 |
| 10 | XOR | 23 |
| 11 | zero | 31 |
| 12 | A+1 | 200 |
| 13 | A-1 | 36 |
| 14 | NOT B | 13 |
| 15 | A AND NOT B | 33 |
| 16 | NOT A | 1 (used by shifts) |
| 17 | 2A | 6 |

- "Word" is ALUFM in B-format: B[8] = carry-in, shown as 200.
- Midas reset loads only ALUFM[16] = NOT A and ALUFM[0] = B (SIM:d1reset.bcpl 224-225).

**Carry modifiers**
- **XorCarry** (FF 024): complements this instruction's carry-in.
- **XorSavedCarry** (FF 025): carry-in = ALUFM[0] XOR the saved carry of the previous arithmetic
  operation in this task.
  - **CONFLICT in wording:** "last instruction" versus "previous operation". The saved carry
    changes only on arithmetic ops, so they agree in effect.
- **Carry20** (FF 026): forces a carry into ALU bit 11. The carry into bit 11 becomes (carry out of
  the low nibble) OR 1 (SIM:d1simasm.asm 214-235).
  - **CONFLICT:** M 1107 says "bit 12", M 1262 says "bit 11", and the UA says "Alu[13] octal". Use
    the simulator: the effect is adding 020 (+ cin) in the low byte, so the carry enters bit 11.

**Overflow**
- Overflow is computed as ALUFM[3] XOR A[0] XOR B[0] XOR F[0] XOR Cout (SIM:d1simasm.asm 214-259).
- It is meaningful only for A+B and A-B (M 1156-1157, M 1192-1194).

**Branch-condition flags** (M 1182-1190, M 1786-1793)
- ALU=0 and ALU<0 are set on every operation.
- Carry and Overflow are set only on arithmetic operations (M = 0).
- The flags are saved per task at t3, unless FreezeBC (FF 076) is in effect.
- For shift instructions, the flags use the **unmasked** ALU output (M 1532).

### 4.8 Pd mux (M 1159-1177; Table 11d M 1365-1393; SIM:d1simdec.bcpl 290-346)
| Pmux | Pd source | Selected by |
|---|---|---|
| 0 | ALU | default |
| 1 | zeros, Cnt (FF 264) or Pointers (FF 265) | FF |
| 2 | ALU left-shifted | FF 274/275, Multiply |
| 3 | ALU right-shifted | FF 270-273, Divide |
| 4 | ALUFM (FF 262/263) | FF |
| 5 | Input (FF 032/033) | FF |
| 6 | TIOA & StkP (FF 266) | FF |
| 7 | ShC (FF 267) | FF |

**Pd-source details**
- **`Pd<-Pointers`** (FF 265):
  - Pd[1:2] = MemBX
  - Pd[3:7] = MemBase
  - Pd[8] = StkOvf
  - Pd[9] = StkUnd
  - Pd[12:15] = RBase, with SubTask ORed in
  - all other bits 0
- **`Pd<-TIOA&StkP`** (FF 266): Pd[0:7] = TIOA, Pd[8:15] = StkP (the modified value).
- **`Pd<-ShC`** (FF 267).
- **`Pd<-Input`** (FF 032) and **`Pd<-InputNoPE`** (FF 033): I/O input bus, read from device TIOA;
  033 suppresses the parity check. See the I/O spec.

**ALU shifts of Pd** (FF 270-277). A barrel shift (ASEL = 7) together with an ALU shift is
illegal (M 1365-1393).

| FF | Name | Pd |
|---|---|---|
| 270 | rsh 1 | 0, F[0:14] |
| 271 | rcy 1 | F[15], F[0:14] |
| 272 | brsh 1 | Cout, F[0:14]. Undefined on a logic op. |
| 273 | arsh 1 | F[0], F[0:14] |
| 274 | lsh 1 | F[1:15], 0 |
| 275 | lcy 1 | F[1:15], F[0] |
| 276 | Divide | see 4.9 |
| 277 | CDivide | see 4.9 |

### 4.9 Multiply and Divide (M 1280-1281, M 1392-1393, M 1411-1418, M 1881-1883)
- **Multiply** (FF 072):
  - Pd <- Cout, F[0:14]
  - Q <- F[15], Q[0:14]
  - Q[14], sampled at t2 **before** this instruction's Q change, is ORed into TNIA[14] of the next
    instruction of the same task.
  - Emulator only.
  - **OPEN:** which Q[14] (before or after this instruction's Q shift). M 1411-1414 reads as
    "before".
- **Divide** (FF 276): Pd <- F[1:15], Q[0] and Q <- Q[1:15], Cout.
- **CDivide** (FF 277): as Divide, but Q[15] <- NOT Cout.

### 4.10 Shifter
Sources: M 1423-1530; MF 704-766; crib M 9502-9518; L 488-553.

**ShC register** (16 bits)

| Bits | Content |
|---|---|
| 0:1 | unused (**OPEN**: read back by Pd<-ShC?) |
| 2 | SHA select: 1 = T, 0 = R |
| 3 | SHB select: 1 = T, 0 = R |
| 4:7 | count |
| 8:11 | RMask count |
| 12:15 | LMask count |

**Operation (ASEL = 7, BSEL < 4)**
1. Form the 32-bit word SHA[0:15], SHB[0:15], where SHA and SHB are each R (RM/STK, or the IFU via
   RisId) or T (or the IFU via TisId), as ShC[2] and ShC[3] select.
2. Left-cycle the 32-bit word by `count` (0-15). The **low-order (rightmost) 16 bits** of the
   cycled word are the shifter output (M 1438-1448).
   - SHA = SHB = T gives a 16-bit cycle of T; SHA = SHB = R gives a 16-bit cycle of R.
   - Complementary selects give R..T or T..R.
3. The shifter output is put on A **complemented**, and the normal A source is disabled (an FF A
   source is ORed in, as in 4.6). The ALU executes ALUFM[016 + ALUF[3]], which must be a logic op
   (M 1449-1460). ALUFM 016 is conventionally NOT A, which yields the shifted data; ALUFM 017 is
   used by BitBlt and other operations whose ALU op is computed.
4. The masks are applied to the **ALU output**, not to the shifter output (M 1462-1470):
   - LMask: 0-15 decimal ones starting at bit 0.
   - RMask: 0-15 decimal ones starting at bit 15.
   - Bits under a selected mask are replaced by 0, or by Md in the ShMd modes.
   - Branch conditions use the **unmasked** ALU output (M 1532).

**ALUF[0:2] during a shift**

| ALUF[0:2] | Mode |
|---|---|
| 0 | NoMask |
| 1 | LMask |
| 2 | RMask |
| 3 | BothMasks |
| 4 | ShMdNoMask |
| 5 | ShMdLMask |
| 6 | ShMdRMask |
| 7 | ShMdBothMasks |

In the ShMd modes, masked bits come from Md instead of 0. This is an immediate Md use, with the
same Hold rule (2.5).

**Loading ShC** (P = A[8:11], S = A[12:15]; every count is & 017)
- **RF<-A** (FF 156): SHA = A[2], SHB = A[3], count = P + S + 1, RMask undefined, LMask = 15 - S
  (decimal 15).
- **WF<-A** (FF 155): count = 16 - P - S - 1, RMask = 16 - P - S - 1, LMask = P (16 and 15 decimal).
- **ShC<-B** (FF 157): ShC <- B, so B[2] = SHA, B[3] = SHB, B[4:7] = count, B[8:11] = RMask,
  B[12:15] = LMask.

**FF-controlled shift (ASEL = 7, BSEL >= 4; M 1502-1506)**
- SHA = BSEL[1], SHB = BSEL[2], count = FF[4:7], RMask = FF[4:7], LMask = FF[0:3].
- ShC is unchanged, and the B bus = Q.
- D1Lang's LDF / RSH / LSH / DPF / LCY / RCY macros (L 506-532) confirm these encodings.

### 4.11 Complete FF decode
Sources: Tables 11a-e (M 1249-1399); crib M 9443-9538; L 652-853.

- This table applies only when FFok (1.3).
- With ASEL < 4 (a memory reference), only 000-077 are reachable, because FF[0:1] is FA.
- FF values 160-177 are **B sources**: they drive B instead of BSEL's source, with BSEL = 3 (Q<-B
  as a side effect) or as the macros arrange; see 4.5 and L 742-766.

| FF | Function | Notes |
|---|---|---|
| 000-017 | A <- FF[4:7] | Constant on A; ASEL 0, 1, 4, 7 only |
| 020 | A <- RM/STK | |
| 021 | A <- T | |
| 022 | A <- Md | Immediate Md |
| 023 | A <- Q | |
| 024 | XorCarry | |
| 025 | XorSavedCarry | |
| 026 | Carry20 | |
| 027 | ModStkPBeforeW | |
| 030 | undefined | |
| 031 | ReadMap | Memory-system debug; see the memory spec |
| 032 | Pd <- Input | I/O read from TIOA device |
| 033 | Pd <- InputNoPE | Without the parity check |
| 034 | RisId | IFU data replaces RM/STK on R |
| 035 | TisId | IFU data replaces T |
| 036 | Output <- B | I/O write to TIOA device; parity generated |
| 037 | FlipMemBase | MemBase <- MemBase XOR 1 (Table 4) |
| 040-057 | RM write address <- RBase, FF[4:7] | Forces an RM write even with StackSelect |
| 060-067 | Branch condition FF[5:7] | 3.5; 067 = Overflow |
| 070 | BigBDispatch <- B | |
| 071 | BDispatch <- B | |
| 072 | Multiply | |
| 073 | Q <- B | |
| 074 | undefined | |
| 075 | TgetsMd | With LC = 5 only |
| 076 | FreezeBC | |
| 077 | no-op | |
| 100 | PCF <- B | IFU new PC |
| 101 | IFUTest <- B | IFU diagnostics |
| 102 | IFUTick | |
| 103 | RescheduleNow | |
| 104 | AckJunkTW <- B | Junk-task wakeup control. **OPEN:** M 1300 ff says B[15] = 1 turns it off. |
| 105 | MemBase <- B[3:7] | |
| 106 | RBase <- B[12:15] | |
| 107 | Pointers <- B | MemBase <- B[3:7], RBase <- B[12:15] |
| 110-117 | unused | |
| 120-121 | unused | Mar <- A still happens |
| 122 | CFlags <- A' | Memory-system control flags, complemented |
| 123 | BrLo <- A | Br[MemBase] low 16 bits |
| 124 | BrHi <- A | Br[MemBase] high bits |
| 125 | LoadTestSyndrome | MapBuf path |
| 126 | LoadMcr[A,B] | Memory control register |
| 127 | ProcSRN <- B[12:15] | |
| 130 | InsSetOrEvent <- B | IFU instruction set / event counter control |
| 131 | EventCntB <- B / GenOut | |
| 132 | Reschedule | |
| 133 | NoReschedule | |
| 134 | IFUMRH <- B | IFUM right half (address set up previously; see the IFU spec) |
| 135 | IFUMLH <- B | IFUM left half |
| 136 | IFUReset | |
| 137 | BrkIns <- B | IFU break instruction |
| 140 | UseDMD | Executes a manifold operation (9) |
| 141 | MidasStrobe <- B | Shifts in B[4]; 3 cycles |
| 142 | TaskingOff | |
| 143 | TaskingOn | |
| 144 | StkP <- B | B[8:15] |
| 145 | RestoreStkP | |
| 146 | Cnt <- B | |
| 147 | Link <- B | |
| 150 | Q lsh 1 | |
| 151 | Q rsh 1 | |
| 152 | TIOA <- B[0:7] | |
| 153 | undefined | |
| 154 | Hold&TaskSim <- B | 4.12 |
| 155 | WF <- A | |
| 156 | RF <- A | |
| 157 | ShC <- B | |
| 160 | B <- FaultInfo' | Slow B source |
| 161 | B <- Pipe0 | Slow |
| 162 | B <- Pipe1 | Slow |
| 163 | B <- Pipe2' | Slow |
| 164 | B <- Pipe3' | Slow |
| 165 | B <- Pipe4' | Slow |
| 166 | B <- Config' | Slow |
| 167 | B <- Pipe5 | Slow |
| 170 | B <- PCX' | IFU source |
| 171 | B <- EventCntA' | IFU source |
| 172 | B <- IFUMRH' | IFU source |
| 173 | B <- IFUMLH' | IFU source |
| 174 | B <- EventCntB' | IFU source |
| 175 | B <- DBuf | Slow |
| 176 | RWCPReg | Link <- B', B <- CPReg (baseboard/Midas communication register) |
| 177 | B <- Link | Also used to read IM and TPC results (3.11) |
| 200-217 | RBase <- FF[4:7] | |
| 220-237 | RM write address <- FF[4:7], RSTK | |
| 240-247 | TIOA[5:7] <- FF[5:7] | **OPEN:** TIOA[0:4] are unchanged (Table 11). |
| 250-253 | MemBaseX <- FF[6:7] | MemBase <- 0, MemBX, FF[6:7] |
| 254-257 | MemBX <- FF[6:7] | |
| 260-261 | undefined | |
| 262 | Pd <- ALUFMRW | ALUFM <- B[8], B[11:15] |
| 263 | Pd <- ALUFMEM | |
| 264 | Pd <- Cnt | |
| 265 | Pd <- Pointers | |
| 266 | Pd <- TIOA&StkP | |
| 267 | Pd <- ShC | |
| 270-277 | ALU shifts / Divide / CDivide | 4.8, 4.9 |
| 300-337 | MemBase <- FF[3:7] | |
| 340-357 | Cnt <- FF[4:7] | 0 means 16 decimal |
| 360-377 | Wakeup[FF[4:7]] | Sets the Ready flop of task FF[4:7] |

Notes:
- "'" means the source is read complemented: the hardware delivers the inverted value on B, and
  the microcode compensates.
- For IFU and memory register semantics (Pipe layout, FaultInfo, Config, PCX, EventCnt), see the
  memory and IFU specs. This spec covers only how the processor addresses them.

### 4.12 Hold and task simulator (M 1535-1553)
- **HOLDSIM** is an 8-bit recirculating shift register. When its bit 7 is a 1, Hold is generated
  two instructions later.
- **TASKSIM** is a 7-bit counter. When it overflows to 0200, it wakes the task wired by jumper,
  normally task 12 (octal) (M 4609).
- Both are loaded by Hold&TaskSim<-B (FF 154).
  - **CONFLICT:** Table 11c (M 1341) says "Hold reg <- B[0:7], Task reg <- B[9:15]". The text at
    M 1540 says "HOLDSIM[0:7] <- B[8:14],,0 and TASKSIM[0:6] <- B[1:7]". Neither can be verified
    against D1Lang, which only names the function.
  - **OPEN.** Low priority: these are diagnostics only, so an emulator can leave them as no-ops at
    first.

---

## 5. Processor side of the memory interface
Sources: M 2116-2234, M 2150-2208, M 2832-3086.

- **Starting a reference.** ASEL < 4 starts a reference (4.6).
  - Mar <- A. The base register is Br[MemBase], with MemBase 5 bits; for I/O tasks SubTask is
    ORed into MemBase[2:3] (M 2116-2117).
  - The reference types are:
    - Fetch
    - Store (data = B, written to DBuf with generated parity)
    - PreFetch
    - LongFetch (B supplies the high address bits)
    - IFetch (the fetch goes to the IFU's Id rather than Md; does not advance the IFU)
    - DummyRef
    - Map / IOFetch / Flush / IOStore, depending on the task class (4.6).
- **Md** is the per-task fetch data register (Table 4 "Md yes", t5, bypassed).
  - Deferred and immediate use, and the Hold rule, are in 2.5.
  - A new Fetch by a task does not disturb an earlier fetch's Md until the new data arrives.
    **OPEN:** see the memory spec for exact Md-replacement timing when a task fetches twice in a
    row.
- **When the memory system holds the processor** (M 2363-2430):
  - The address section is busy: a reference issued while the previous reference has not
    proceeded.
  - Md is not ready.
  - DBuf is busy.
  - Pipe0-5 or FaultInfo is read before the reference's entry is valid. Pipe3 and Pipe4 are valid
    only after any storage access; see Table 4.
- **Faults** (M 2979-3086):
  - Map faults and data errors on references wake the fault task (15).
  - The faulting task's reference completes with data that is meaningless, and the fault task reads
    FaultInfo and the Pipe registers.
  - The details belong in the memory spec.
- **Mar on non-reference FFs.** FF 120-127 also drive Mar from A, for CFlags, BrLo, BrHi and the
  memory-control loads (M 479-485, M 1082-1083).

## 6. Processor side of the IFU interface (M 3477-4290)
- **IFUJump**: 3.7.
- **Id**: operands come from the IFU via A<-Id, RisId or TisId; the IFU advances on each use.
  - **OPEN:** whether a held instruction that uses Id advances the IFU. Presumably not, since Hold
    suppresses side effects. The manual's IFU sections (M 3600-3741) should be read in the IFU spec.
- **PCF<-B** (FF 100) restarts the IFU at a new PC. It must be at least 2 instructions before the
  next IFUJump.
- **IFUReset** (FF 136); **BrkIns<-B** (FF 137); **IFUMRH<-B / IFUMLH<-B** (FF 134/135).
- **Reading the IFU state:**
  - B<-PCX' (FF 170): the PC of the current opcode.
  - B<-IFUMRH' / B<-IFUMLH' (FF 172/173).
- **Fault continuation microcode patterns** are at M 4152-4282.

## 7. Hold and abort rules: summary for implementers
- An instruction is either fully executed or fully converted to `Goto[.]` (Hold), with no partial
  effects (M 2013-2025).
- Before executing, evaluate all of the following. If any is true, the instruction is held:
  - memory Hold conditions (5)
  - immediate-Md not ready (2.5)
  - StkError (4.1.2)
  - HOLDSIM
  - TaskingOff with a switch pending
  - external hold (baseboard or Midas)
- **What a held instruction does:**
  - No register writes, no FF side effects, and no memory start.
  - Branch conditions and dispatch state are not consumed, and the ALU BCs are **not** re-saved
    (M 2013-2025).
  - The task's next address = CIA.
  - A task switch at that boundary is still allowed (3.2).
- **StkError** additionally wakes task 15.

## 8. Errors and parity (M 7033-7231)
- **Parity conventions.** All parity is **odd**.
  - RM, STK and T have byte parity; T is checked on read.
  - IM has 17-bit-half parity (1.2).
  - IFUM, Md (memory data), and the IOB (Input) have their own parity.
- **Error signals:**

  | Signal | Cause | Notes |
  |---|---|---|
  | RAMPE | RM / STK / T read parity error | Not when the read is bypassed or when Id is substituted |
  | MdPE | Md parity error | |
  | IOBPE | Input parity error | Suppressed by FF 033 |
  | IMlhPE / IMrhPE | IM half parity error | Halt after t2 |
  | MemoryPE | memory error | Others are memory-system errors; see the memory spec |

  - If both IM halves are bad, the instruction is a breakpoint, not an error.
- **Halt.** Error halts stop the processor clock: after t4 normally, or after t6 for errors in
  deferred Md.
  - The MIRDebug feature allows single-stepping and freezing the MIR (M 7033-7100).
  - Halting is enabled by Mcr / MCR "NoWake" style bits and manifold control. **OPEN:** the halt
    enable is configured by Midas through the DMux and manifold. See M 7100-7231 for the
    enable-bit list.
- **Parity generation.** Parity is generated on B for: Store (DBuf), Map, Output, and IM writes
  (M 7212-7231).

## 9. DMux, manifold and Midas interface (M 2037-2081)
- **MidasStrobe<-B** (FF 141):
  - Shifts B[4] into an 11-bit DMux address.
  - Takes 3 cycles and needs TaskingOff.
  - DMux data is read one bit at a time through `Pd<-ALUFMEM` bit 0.
- **UseDMD** (FF 140) executes the manifold operation that is addressed (clock control, reset
  lines, and so on).
- The baseboard and Midas reach the processor through:
  - CPReg, the 16-bit register read by RWCPReg (FF 176);
  - direct MIR loading, used to execute an instruction;
  - clock control: single step, halt, run.
- Midas executes instructions by loading MIR directly and strobing the clock (SIM:d1reset.bcpl
  Xct / LoadMIR / DoStrobe).
- **Emulator requirement:** expose a "load MIR and execute one cycle" hook. Without it, the reset
  and boot paths cannot be reproduced the way the hardware does them.

## 10. Reset and boot

### 10.1 Midas hardware reset sequence (SIM:d1reset.bcpl, esp. 200-330; ResetControl)
Midas resets the machine by executing instructions through MIR, in this order:
1. Load ALUFM[16] <- NOT A and ALUFM[0] <- B (d1reset 224-225).
2. Memory system:
   - ProcSRN <- 0
   - Mcr <- NoWake
   - TestSyndrome <- 200
   - two IOFetches, to get Asrn >= 2 (the memory-init sequence at M 3351-3370; Mcr bits at
     M 3311-3349)
3. ResetControl:
   1. TaskingOn, IFUReset, NoReschedule.
   2. TIOA set.
   3. A junk IFUTest <- 1.
   4. A B <- FaultInfo read, to clear the fault state.
   5. For every task: T <- 0, Link <- 7777, and TPC <- 7777 (via LdTPC).
   6. CIA is set by executing a RETURN with Link = 7777.
   7. The ClrReady strobe clears all Ready flops.
4. IM is reset to "local branch to self":
   - left half 0104: ASEL = 4, BSEL = 1, ALUF = 0, RSTK = 0, LC = 0;
   - right half 037600 + (I & 77): FF = 077 (no-op), JCN = local jump to its own page offset.
   - The 16-bit data words exclude the 17th bits (RSTK[0] and BLOCK), which are supplied separately
     by the write's RSTK[2] (3.11).
     - Right word 037600 + n is FF = 077 (no-op) and JCN = 0200 + n, a local jump to its own page
       offset n = I & 77.
     - Left word 0104 is RSTK[1:3] = 0, ALUF = 0, BSEL = 1, LC = 0 and ASEL = 4.
   - So an uninitialised IM word loops on itself harmlessly.
   - **OPEN:** the values of RSTK[0] and BLOCK in this pattern (probably 0).
5. IFUM is reset.

### 10.2 Hardware state an emulator should establish at power-on, for the equivalent behaviour
- CTASK = 0. All TPCs = 7777. Link = 7777. No Ready flops set.
- Tasking on. Reschedule off. IFU reset.
- ALUFM[0] = B and ALUFM[16] = NOT A. The other entries are undefined; microcode loads the standard
  table (4.7).
- RM, STK, T, Q, Cnt, ShC, StkP and RBase are **undefined**. Real hardware has random contents
  with bad parity; boot microcode "corrects parity in all registers and memories" (BOOT 195-196).
  - An emulator may zero them but should not *rely* on zero.
  - **OPEN:** whether to model initial bad parity at all.
- **Location 7777.** Execution starts at 7777 for task 0 after a Midas reset (Midas crash/breakpoint
  location, 3.12). Real boot starts the loaded microcode at its start address.

### 10.3 Baseboard boot (BOOT 165-213)
Power-on, or a 3-push of the boot button, starts this sequence:
1. The baseboard microcomputer halts the Dorado and issues an I/O reset. It resets or disables Hold
   and the fault-task wakeup (BOOT 176-177).
2. It force-loads a ~50-instruction "Bootstrap" microprogram into IM. This is slow, presumably
   through the same MIR / IM-write path Midas uses. It then starts the Dorado (BOOT 177-181).
3. Bootstrap receives the ~700-instruction "Initial" microprogram from the baseboard EPROM through
   **CPReg** (RWCPReg, FF 176), at relatively high speed, and writes it into IM. It then jumps to
   Initial. Bootstrap and Initial occupy disjoint IM regions (BOOT 183-191).
4. Initial:
   - corrects parity everywhere;
   - initialises the memory system;
   - notifies the baseboard (BOOT 195-200);
   - enables the Display, Ethernet and Junk tasks;
   - reads the keyboard;
   - Ether-boots the emulator microcode into main memory;
   - calls **LoadRam** (BOOT 201-208).
5. **LoadRam** loads IM and IFUM from an array of 4-word Items in main memory (BOOT 338-358):
   - Item word 0 holds: `extraIM` [4 bits: LHParityBad, RStk[0], RHParityBad, Block], `unused` [9],
     and `type` [3: IM = 0, IFUM = 1, End = 2].
   - Word 1 is the address.
   - Words 2-3 are the data: left and right halves for IM, or the IFUM halves. For IFUM, the address
     includes the instruction set number in the two high bits.
   - In an **End** item, word 2 is the checksum (the two's-complement sum of all words is 0) and
     word 3 is the start address.
   - With flag = TRUE, LoadRam turns tasking off and jumps to the start address with tasking still
     off (BOOT 365-369). The conventional start address is 1076, InitMap (BOOT 302-303).
6. The emulator microcode:
   - zeroes memory;
   - initialises I/O;
   - performs an Alto-style software boot (BOOT 214-219).

The baseboard's mechanism for force-loading Bootstrap is not documented beyond "forcibly loads"
(**OPEN**). For an emulator, the practical routes are:
- **(a)** Directly write IM from a host-side MB/LoadRam image, set TPC[0] to the start address,
  turn tasking off, and run. This is equivalent to Midas "RUN-PROGRAM", which then "starts the
  Dorado as if a 2-push boot" (BOOT 134-138).
- **(b)** Implement a CPReg-based host interface and run genuine Bootstrap/Initial images, if they
  can be found (sources in BootstrapSources.dm, BOOT 273-275).

---

## 11. Conflicts between sources (summary)
1. **Hold&TaskSim<-B bit positions**: Table 11c (M 1341) versus the text (M 1540). See 4.12.
2. **Carry20 bit**: M 1107 "bit 12", M 1262 "bit 11", UA "Alu[13] octal". The simulator injects the
   carry at bit 11 (adds 020 in the low byte).
3. **TaskingOn delay**: M 1641-1642 says at least 2 instructions; UA 2122 says the next instruction.
4. **SubTask OR position into RBase**: M 762-763 says RBase[2:3]; glossary M 7872 differs.
5. **LdTPC / RdTPC encoding**: UA 1621-1624 adds an RSTK low-bit requirement; D1Lang (L 1041-1054)
   is JCN-only.
6. **Conditional-branch false targets**: UA 2187 "4, 6, 10..36" versus the figure and simulator
   "04, 06, 20-26, 40-46, 60-66".
7. **Number of stacks**: UA 1755 says two; the manual (M 783-786) says four regions of 100.
8. **XorSavedCarry wording**: "last instruction" versus "previous operation". The effect is the
   same, because the saved carry changes only on arithmetic ops.
9. **Garbled text**: the primary manual text of Table 14 is garbled; MA 2008-2028 is used instead.

## 12. OPEN items (summary)
1. JCN 027, 037, 117, 127 and 137 behaviour. The simulator yields 0 or undefined.
2. The exact Reserved-location address formula (quadrant and InsSet bits).
3. Whether ALU BCs are tested from the same task's previous instruction (believed yes, per-task
   RAM).
4. The exact semantics of RescheduleNow versus Reschedule.
5. IM-write parity computation details; the RSTK[0] and BLOCK values in the IM reset pattern.
6. Multiply's Q[14] sampling (pre-shift, believed).
7. ShC[0:1] readback.
8. The overflow bound in the StkError formula (77, believed).
9. Hold&TaskSim bit layout.
10. Halt-enable configuration.
11. Initial parity state.
12. The baseboard force-load mechanism.
13. Md-replacement timing for back-to-back fetches; IFU advance on held Id-using instructions
    (defer to the memory and IFU specs).
14. Unverified 74181 aliases in rarely used ALU functions.
15. The exact clock phase written as "ShC" in Table 4 for RM, STK and T writes.
