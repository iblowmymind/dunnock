# Dorado (D1) Memory System and IFU: implementation spec

This is a research spec for a hardware-accurate Rust emulator. It contains no code.

## 0. Conventions and sources

- Bit numbering is big-endian (as in all Dorado documents): bit 0 is the MSB of a 16-bit word,
  bit 15 the LSB. A 28-bit VA is numbered VA[4:31] (HM 2119-2121). Values marked "B" or
  written with leading 0 (e.g. 0o130361) are octal.
- Timing: clock = 30 ns nominal (32 ns in practice); cycle = 2 clocks = 60 ns (HM 531-546, 571-572).
  An instruction issued at t0 has t1, t2 (= t0 of the next instruction), t3, t4; "cycle N after X"
  counts instructions.
- Citations:
  - **HM nnnn** = line nnnn of `/tmp/claude-0/s/972004144638/scratchpad/txt/Dorado_Hardware_Manual_Sep1981.txt`
    (OCR text; "fo", "+-", "t-", "~" all mean the assignment arrow "←"; "8" often means "B"; "0" often means "Q" or "O").
  - **FIG n** = Figure n of the manual. Figures are NOT in the OCR text; they were rendered from
    `/tmp/claude-0/s/972004144638/scratchpad/pdf/indigo__doradodocs__DoradoManual-Figs.press!8.pdf`
    (page n = Figure n), e.g. FIG 10 = "The Pipe and Other Memory Registers" (D1MemReg.sil, 6/26/80).
    Rendered PNGs: `/tmp/claude-0/s/972004144638/scratchpad/figs/f-NN.png`.
  - **D1Lang nnn** = line of `chm/indigo/doradosource/D1Lang.Mc!14` after `tr '\r' '\n'`
    (copy at `/tmp/claude-0/s/972004144638/scratchpad/conv/D1Lang.mc`).
  - **EMemDefs**, **DMesaFaults**, **XMFaultTask** = AemuSources.dm!82_/EMemDefs.mc, DMesaSources.dm!84_/DMesaFaults.mc,
    AemuSources.dm!82_/XMFaultTask.mc (CR-converted copies under `/tmp/claude-0/s/972004144638/scratchpad/conv/`).
  - **memDefs**, **memSubrsX**, **memSubrsC** = diagnosticsubrs.dm!8_/memDefs.mc etc. (memory diagnostics; copies
    under `/tmp/claude-0/s/972004144638/scratchpad/conv/diag/`).
  - **IfuDefs**, **ifuRamSubrs** = IfuSources.dm!51_/IfuDefs.mc, ifuRamSubrs.mc.
  - **Prin5** = MidasDoradoSources.dm!26_/d1prin5.bcpl (Midas pretty-printer for Pipe/Map).
  - **SimIfu** = MidasDoradoSources.dm!26_/d1simifu.bcpl (Midas DMux-level IFU simulator; also d1simmem*.bcpl for memory).
    These are cycle-accurate signal-level checkers and are the best source if finer detail is ever needed.
  - The Bravo source of the manual is in `conv/DoradoManual.dm!7_/` (d1memory1.bravo, d1memory2.bravo,
    d1ifu1.bravo, d1ifu2.bravo, d1processor.bravo, d1fastio.bravo...). Use it to disambiguate OCR damage; text is
    identical to the OCR but cleaner.
- **OPEN** marks things not resolvable from the sources; **CONFLICT** marks places where sources disagree and
  which reading I recommend.

---------------------------------------------------------------------------------------------------

## 1. Overview of the memory system

- Three more-or-less autonomous parts: address section (cache address/tags, BR adder, pipe allocation),
  cache data section, storage (several automata: map, memory, ST, Ec1, Ec2) (HM 2089-2091, 2365-2371, Table 15 HM 2508-2527).
- Inputs: NEXT (task of next cycle), Subtask, Mar (16 bits, driven from A by the processor or by the IFU),
  MemBase, B, fast input bus. Outputs: B (external sources), Md, F/G registers for the IFU, fast output bus
  (data + task + subtask + fault), Hold (HM 2093-2097).
- VA (28 bits) = BR[MemBase] + D, D = 16-bit unsigned displacement on Mar (HM 2099-2101, 2113-2121).
- Cache references move single 16-bit words; fast I/O moves 256-bit munches (16 words) between devices and storage (HM 2102-2106).
- Storage pipeline accepts a new request every 8 cycles; a read takes 28 cycles to complete (HM 2107-2108).
  Overview: munch of 16 words transmitted in about 1.68 us (28 cycles), bandwidth "533 MHz" bits (HM 294-298).
- Pipe: 16-entry ring of 6 words each recording every reference (HM 400-404, 2108-2110).

## 2. Addressing: MemBase, MemBX, BR, VA

### 2.1 Registers
| Register | Size | Task-specific | Notes | Source |
|---|---|---|---|---|
| MemBase | 5 bits | yes | selects BR[0..31]; read on Pd[3:7] by Pd←Pointers | HM 444-448, 2114-2116, Table 4 HM 605-607 |
| MemBX | 2 bits | no | "stack pointer" for 4 groups of 4 BRs | HM 450-451, Table 4 HM 604 (task-specific: no) |
| BR[0..31] | 28 bits (VA[4:31]) | no (shared memory) | 32 base registers on memory boards | HM 395-398, 2116-2121 |
| Mar | 16-bit bus | - | low-true on backplane; carries A on processor refs, else IFU address | HM 479-487 |

- Load timing (Table 4, HM 604-607, 614): MemBX and MemBase load at t2 from FF (F2/F1); MemBase also t2 for
  "MemBase xor 1" (FlipMemBase). BR loads at t2 from A (BrLo←/BrHi←).
- Subtask: for io tasks, Subtask[0:1] are OR'ed into MemBase[2:3] to form the 5-bit BR number sent to memory
  (HM 2115-2117). (Same trick for RBase[2:3] in RM addressing, HM 762-763.)
- IFU references always use BR 31 (the code base); D = word displacement in code segment (HM 2140-2142).
- Base register contents can be read back only indirectly: "The contents of the base register are VA-D on
  any reference" (HM 2147-2148); DummyRef← with D=0 then B←Pipe0/Pipe1 is the idiom (HM 397-398, 2333-2336).

### 2.2 Ways to load MemBase / MemBX (FF decodes, octal FF values)
| FF | Function | Source |
|---|---|---|
| 037 | FlipMemBase: MemBase ← MemBase xor 1 | HM 1269 (Table 11a FB=3 FC=7), D1Lang 669 |
| 105 | MemBase ← B[3:7] | HM 1299, D1Lang 696 |
| 107 | Pointers←B: MemBase ← B[3:7], RBase ← B[12:15] (previous RBase used for this instruction's read and write) | HM 1301, 769-771 |
| 250-253 | MemBaseX←FF[6:7]: MemBase[0]←0, MemBase[1:2]←MemBX[0:1], MemBase[3:4]←FF[6:7] | HM 1373-1374, D1Lang 776-778 |
| 254-257 | MemBX ← FF[6:7] | HM 1375, D1Lang 779 |
| 300-337 | MemBase ← FF[3:7] | HM 1396, D1Lang 848 |
| 265 | Pd←Pointers: Pd[1:2]←MemBX, Pd[3:7]←MemBase, Pd[8]←StkOvf, Pd[9]←StkUnd, Pd[12:15]←RBase | HM 1381-1382 |
| (IFU dispatch) | at t0 of first instruction of an opcode: MemBase ← 0,MemBX[0:1],MemB[1:2] if MemB[0]=0, else 34B+MemB[1:2] (i.e. 034..037) | HM 3551-3556, 4410-4413; D1Lang 1080-1086 |

### 2.3 BR load functions
- FF 123 **BrLo←A**: BR[MemBase][16:31] ← A[0:15]. FF 124 **BrHi←A**: BR[MemBase][4:15] ← A[4:15]
  (A[0:3] ignored). Both drive Mar from A (HM 1309-1313; D1Lang 708-709). Loaded at t2 (Table 4 HM 614).
- These are among the "8 FF decodes [120-127] that drive Mar from A" (HM 1309) and therefore block IFU
  references in that cycle (HM 2351-2355).
- Mcr.DisBR: BRs are not added to D and cannot be written (HM 3335-3336, FIG 10).

### 2.4 VA computation per reference type (HM 2158-2170, 1050-1058, 2195-2209)
- Ordinary: VA = BR[MemBase'] + zero-extend(D), D from Mar; 28-bit add, carry out of bit 4 dropped (OPEN: overflow
  behaviour above 2^28 not documented; wrap is the natural assumption).
- LongFetch←: VA = (B[4:15] ,, Mar[0:15]) + BR[MemBase] (HM 2162-2163, 1057-1058). B supplies the high 12 bits.
- IFetch←: like a fetch but BR[24:31] replaced by Id from the IFU: VA = (BR[4:23],,Id) + D (HM 2164-2169).
  Does NOT advance the IFU's Id sequence; pair with TisId/RisId to advance (HM 2167-2169, 4423-4424).
  OPEN: which 8 bits of the 16-bit Id are substituted (presumably Id[8:15], i.e. the operand byte value).
- IFU fetch: VA = BR[31] + (0,,PCF[0:14]) (word address); IFU drives Mar[1:15] from PCF (FIG 12: "Mar.1..15'").
- Effective VA width: 28 bits on the paths, but cache tag (4k cache: VA[7:21] stored + row VA[22:27]) limits
  to 2^25 and the map (std config VA[10:23]) limits to 2^22..2^24 (HM 2122-2125, 2553-2565, 3224-3234). The cache does
  NOT compare VA[4:6] (4k-word cache) → aliasing if software uses those bits (FIG 9).

---------------------------------------------------------------------------------------------------

## 3. Processor reference encoding (ASEL/FF)

### 3.1 ASEL when "FF is ok" (Table 8a, HM 1003-1026; D1Lang 573-602)
"FF is ok" = FF not used for long goto/call, as BSEL constant, or FF-controlled shift (HM 1040-1041).
When ASEL = 0..3 and FF ok, FF[0:1] (= FA) select the reference variant and FF[2:7] is decoded as function 0..63
only (FA forced to 0 for function decoding) (HM 1044-1048, 1225-1227).

| ASEL | FF[0:1] | Reference | Address (D) source |
|---|---|---|---|
| 0 | 0 | PreFetch← | RM/STK |
| 0 | 1 | Map← (emulator/fault task) / IOFetch← (io task) | RM/STK |
| 0 | 2 | LongFetch← | RM/STK (+ B[4:15]) |
| 0 | 3 | Store← | RM/STK |
| 1 | 0 | DummyRef← | RM/STK |
| 1 | 1 | Flush← (emulator/fault) / IOStore← (io task) | RM/STK |
| 1 | 2 | IFetch← | RM/STK |
| 1 | 3 | Fetch← | RM/STK |
| 2 | 0/1/2/3 | Store← | Md / Id / Q / T |
| 3 | 0/1/2/3 | Fetch← | Md / Id / Q / T |
| 4 | - | A←RM/STK (no ref) | |
| 5 | - | A←Id | |
| 6 | - | A←T | |
| 7 | - | shift | |

(OCR lost the ASEL=0/1 row labels; reconstructed from D1Lang 575-599: REF0@ = ASEL 0, REF1@ = ASEL 1 with
FA = 0/1/2/3 as listed; FETCH_RB = ASEL[1] (FA=3 default), STORE_RB = ASEL[0] (FA=3).)

Table 8b (FF not ok): ASEL 0 = Store←RM/STK, 1 = Fetch←RM/STK, 2 = Store←T, 3 = Fetch←T, 4-7 as above (HM 1028-1038).

- Within the RM/STK cases the A source can be overridden by the FF "A←" functions 000-023 (FF[4:7] constant,
  RM/STK, T, Md, Q) — legal only when the otherwise-selected source would be RM/STK (HM 1051-1072, Table 11a HM 1254-1258).
- **RMap←** (map read without modifying) = ASEL 0, FF = 131B (FA=1 → Map←, low six bits 031 = ReadMap) (D1Lang 591-592; HM 1265).
- Store←, Map←, LongFetch← need data on B in the same instruction (DBuf←/MapBuf← are synonyms for B←) (HM 2211-2216).
- IOFetch←/IOStore← cannot be encoded by emulator (task 0) or fault task (15); Map←/Flush← only by tasks 0 and 15
  (HM 2179-2184, 2292-2293, 2321-2322). D1Lang enforces via ILLIO@/ILLEF@ (D1Lang 590-598).
- The processor drives Mar only during references and FF 120-127 (HM 481-485).

### 3.2 The ten reference types (HM 2150-2216)
| Ref | Semantics |
|---|---|
| Fetch←, IFetch←, LongFetch← | ("fetches") one-word read of VA into task's Md (HM 2218-2222) |
| Store← | write B into VA (via DBuf) (HM 2160, 2246-2256) |
| PreFetch← | bring munch containing VA into cache; does not clobber Md; never faults (map fault not reported) (HM 2170, 2258-2262) |
| DummyRef← | write VA into pipe entry; no cache/map/storage activity (HM 2171-2172, 2330-2336) |
| Flush← | remove munch containing VA from cache, writing it back first if dirty (HM 2173-2174, 2315-2328) |
| Map← | write map entry for VA's page from B + TIOA[0:1]; clears Ref; ReadMap modifier (HM 2175-2177, 2609-2661) |
| IOFetch← | munch storage→device on fast output bus (io tasks) (HM 2178-2179, 2265-2293) |
| IOStore← | munch device→storage on fast input bus (io tasks) (HM 2183-2184, 2296-2303) |
| internal: IFU reads, dirty-victim writes, FlushStore fake-reads (HM 2185-2187) |

---------------------------------------------------------------------------------------------------

## 4. Md, DBuf, Store and Hold timing

### 4.1 Md (HM 509-511, 2218-2244, Table 4 HM 623)
- Md is a task-specific RAM ("task-specific Md RAM", HM 2399-2403); Md loaded by cache, bypassed.
- On a cache hit with the cache not busy, Md is ready at **t3 of the instruction following the fetch** (HM 2225-2226):
  - **Deferred** use (Md loaded into RM or T via LC, written t3-t4): legal in the instruction right after the fetch, no hold (HM 2228-2230).
  - **Immediate** use (Md onto A or B, needed by t2; or into the shifter masker, needed by t3): not ready until the
    **second** instruction after the fetch; referencing it in the first instruction holds 1 cycle (HM 2232-2236).
- Md remains valid until and during the next fetch by the same task. A Store← between Fetch← and ←Md: ←Md holds
  until the Store completes, then delivers the fetch data as if no store intervened (HM 2240-2244).
- LC encodings involving Md (Table 10 HM 1203-1219): LC=2 T←Md,RM←Pd; 3 T←Md; 4 RM←Md; 5 T←Pd,RM←Md;
  T←Md+RM←Md = LC 5 + TgetsMd (FF 075) (HM 1217-1219). BSEL=0 is Md (HM 931). FF 022 A←Md.
- Md parity is checked by the processor on ←Md (error halt MdPE, Table 27 HM 7096-7101, 7123).

### 4.2 DBuf / Store← (HM 2246-2256, 2391-2394)
- Store← loads DBuf (on MemD board) from B in the same instruction (DBuf loaded FHC, Table 4 HM 622).
  On a hit DBuf passes to the cache data section in the next cycle; on a miss DBuf stays busy during the storage access
  and is written into the cache afterwards.
- DBuf is neither task- nor reference-specific: any Store← (any task) holds while DBuf is busy; LongFetch← also holds
  in this case (it uses B too). Barring misses, back-to-back Store←s never hold. A fetch or ←Md by the same task holds
  for an unfinished Store←.
- FF 175 **B←DBuf** reads DBuf (non-task-specific, "data from last Store←"; used by the fault task to recover data of
  a faulted store) (HM 1360, 3105-3106).
- Byte parity of B is stored into the cache with Store← data (HM 7130-7132, 7259-7260).

### 4.3 Situations When Hold Occurs (HM 2386-2427) — implement all of these
1. A fetch, Store← or ←Md is held after a preceding fetch or store **by the same task** has missed, until all 16 words
   of the cache entry are loaded (about 28 cycles) (HM 2388-2389). Md is only delivered after the whole munch is in (HM 3288-3292).
2. Store← held while DBuf busy (any task); LongFetch← likewise (HM 2391-2394).
3. An immediate ←Md is held in the cycle after a fetch or store, and in the cycle after a deferred ←Md (hardware holds
   even when both are by the same task) (HM 2397-2403).
4. Any reference or ←Md is held while the address section is busy (←Md erroneously too) (HM 2405-2408).
5. B←Pipei held when coincident with any memory-system use of the pipe; each memory use locks the processor out for
   2 cycles; the memory accesses the pipe t2..t4 after any reference, so B←Pipei is held in the instruction after any
   reference. Storage reads/writes access the pipe twice more; references loading the cache a third time (HM 2410-2414, 2924-2931).
6. Map←, LoadMcr, LoadTestSyndrome, ProcSRN← are NOT held for MapBuf busy — software must poll MapBufBusy (Pipe5[0]) (HM 2416-2418).
7. Flush←, Map←, DummyRef← are NOT held for a preceding fetch/store in progress; emulator/fault task must issue ←Md first
   (HM 2420-2422, 2896-2910). Observed: Map← without waiting for a previous Store← → infinite DBufBusy hold (HM 2907-2910).
8. Non-memory holds: StkError (processor), hold simulator, TaskingOff+task switch, IFUJump on first cycle of an IFU
   error (one-cycle hold), ExtHoldReq (unused) (HM 2424-2430, 2015-2020).
- Hold semantics: converts the instruction into Goto[.] while freezing branch conditions/dispatches; retried next cycle
  unless a task switch occurs (re-executed when the task resumes) (HM 2372-2378, 2013-2024). Mcr.DisHold suppresses
  all memory hold (HM 3340-3341).

### 4.4 Address Section Busy (HM 2432-2489)
- Busy only if a previous reference has not yet been passed to the cache data section (hit) or storage (storage ref,
  or miss). Passed immediately unless destination busy or being-loaded condition (HM 2434-2438).
- Always busy in **the two cycles after a miss**, and **the cycle after Flush←, Map←, IOFetch←, IOStore←** (lets ASRN
  advance; unnecessary but present for emulator/fault-task misses) (HM 2440-2447). Consequence: the reference right
  after DWT's IOFetch← is held 1 cycle (HM 6233-6235, 7640-7642).
- Six other causes (HM 2451-2483):
  1. Cache ref / PreFetch← miss / FlushStore: as the first data word arrives, storage takes another address-section cycle.
  2. A hit that cannot be passed because the data section is transferring munches; data section busy only during the
     last 10 of the ~28 miss cycles (9 for PreFetch or IOFetch← with dirty hit).
  3. Storage busy: storage accepts a reference ≥ 8 cycles after the previous one; successive cache references ≥ 10
     cycles apart; successive writes ≥ 11 apart; 4k-chip storage ≥ 13 apart.
  4. A cache write (miss with dirty victim, or FlushStore) ties up the address section until the storage write starts,
     8 cycles after the miss's storage reference starts. New munch fetch starts before the dirty-victim store.
  5. A reference causing a cache write that follows any other miss ties up the address section until that miss finishes.
  6. Busy in the cycle after any reference that hits a row in which any column is BeingLoaded; any reference except
     IOFetch←, DummyRef←, Map← that hits such a row stays in the address section until BeingLoaded clears (first 19 of
     28 cycles), then proceeds (fetch/store still held during the last 9 cycles while data section busy).
- Storage references arise from: miss (read), miss with dirty victim (read then write), Flush← dirty hit (FlushStore
  read + victim write), every io reference, Map← (map only, but storage timing) (HM 2491-2501).

### 4.5 Latency summary (derived; cite)
- Hit fetch: deferred use next instruction (0 hold); immediate use 2nd instruction (or 1 hold cycle) (HM 2225-2236).
- Store hit: no hold, can issue every cycle (HM 2253-2254, 2369-2371).
- Clean miss: ←Md succeeds about 27-28 cycles after the Fetch← (Table 15: Fetch at cycle 0, address section 1,
  map automaton 2-9, memory automaton 7-14, Ec1 14-21, Ec2 21-28, "←Md succeeds" at 27) (HM 2508-2524).
  Dirty victim write occupies address section 2-9, ST automaton 3-18, map 10-17, memory 15-22, Ec1 22-29, Ec2 29-36.
- IFU: no extra processor latency for a hit if the IFU pipe is full.
- Map←: MapBuf written to map ~9 cycles after (barring delays) → MapBufBusy off (HM 2617-2620); "Map written at t14" (HM 2648-2652).
- Fault reporting: Pipe3/4 map info best case at t14, EC info at t48 (HM 2975-2977, Table 4 HM 633-634).
- OPEN: exact per-cycle hold counts for the many busy interactions beyond the above; the Midas simulator
  (d1simmem.bcpl, d1simmemx.bcpl, d1simmemd.bcpl) encodes these at signal level if exactness is needed.
  Recommended emulator model: per-reference state machine with: address section 1 cycle; hit → data section next
  cycle; miss → storage read 28 cycles with data section busy in last 10; storage start spacing 8/10/11 cycles.

---------------------------------------------------------------------------------------------------

## 5. The Map

### 5.1 Configuration (Table 16, HM 2547-2560)
| Map IC | Page | VM | Map addressed by |
|---|---|---|---|
| 16k (2^14) | 256 (2^8) | 2^22 | VA[10:23] |
| 2^14 | 2^10 | 2^24 | VA[8:21] |
| 2^14 | 2^12 | 2^26 | VA[6:19] (needs 16k cache) |
| 64k (2^16) | 2^8 | 2^24 | VA[8:23] |
| 2^16 | 2^10 | 2^26 | VA[6:21] (16k cache) |
| 2^16 | 2^12 | 2^28 | VA[4:19] (16k cache, no addr parity) |
| 2^18 | 2^8 / 2^10 | 2^26 / 2^28 | VA[6:23] / VA[4:23] (chips didn't exist) |
- Overview says Map is "16k or 64k-word x 19-bit (+parity)", "Addressed by VA[10:23]" (HM 405-408) → standard is
  256-word pages. **OPEN**: which map size (16k vs 64k entries) to emulate; recommend a parameter (default 64k entries,
  VA[8:23], 256-word pages, matches Pilot/Cedar-era machines; 16k-entry VA[10:23] for 1979 machines). Map size is not
  reported in Config' (OPEN whether microcode probes it).
- Map hardware: 21 x 1 MOS RAMs per entry: 16 RP + WP + Dirty + Ref + duplicate Dirty (Dirtyb) + odd parity
  (HM 2720-2723). Parity = xor of the two B byte-parity bits and TIOA.0 (WP); Ref not covered; Dirty duplicated so parity
  unaffected when both Dirty bits set (HM 2724-2726). Map RAM needs refresh like storage (HM 2731).
- Map read on a miss/IOFetch/IOStore starts at t4, real address to storage at t14 (HM 2728-2729).

### 5.2 Entry format and flags (HM 2583-2597)
- RP: 16-bit real page number; flags: **WP**, **Dirty**, **Ref**.
- WP: write protect. Dirty: set by any IOStore← or dirty-victim write — **Store← does not set map Dirty** (only when the
  dirty munch is later evicted/flushed). Ref: set by any storage reference except Map←; cleared by Map←.
- **Vacant = WP & Dirty** (HM 2594-2595). Real address space < 2^24 words → high RP bits ignored but kept (HM 2625-2627).
- Ref set by any cache reference or PreFetch← that misses, any IOFetch←/IOStore←; dirty victim / dirty flush-hit set
  Ref and Dirty of its page (HM 2665-2669).

### 5.3 Faults (HM 2599-2607)
- Every storage reference maps. Non-vacant → proceeds; else storage reference aborted, MapTrouble reported.
- **Page fault**: vacant entry. **WP fault**: Store← that misses, IOStore←, or dirty-victim write with WP true.
- On a MapTrouble storage write, storage keeps old contents but the map's Dirty bit is still set (HM 3027-3031).

### 5.4 Writing the map: Map← (HM 2609-2652)
- Only tasks 0/15. Map← first writes B[0:15] and TIOA[0:1] into **MapBuf** (MemX board) and sets **MapBufBusy**
  (Pipe5[0]); ~9 cycles later MapBuf is written into the map entry for VA, MapBufBusy clears.
- B[0:15] = RP, **TIOA.0 = WP, TIOA.1 = Dirty**; Ref written 0. (EMemDefs: TIOAvacantmapEntry = 140000, TIOAwProtect =
  100000, i.e. TIOA bits 0/1 = WP/Dirty.)
- Like other storage refs, returns the *previous* map contents in the pipe entry (Pipe3/Pipe4) — valid when MapBufBusy
  goes false (poll Pipe5). Quadword and syndrome are not written by Map← (keep previous junk) (HM 2629-2635, 2966-2968).
- Map← never wakes the fault task even if the previous entry was Vacant or had bad parity (MapTrouble shown in pipe) (HM 2628-2631, 3022-3023).
- Map← does not touch Md or DBuf; uses the private pipe entry (ProcSRN). Another Map←, LoadMcr, LoadTestSyndrome,
  ProcSRN← must not be issued until MapBufBusy is off (shared MapBuf, no hold) (HM 2637-2646).
- MapBuf timing: B latched in MapBuf t2..; TIOA[0:1] clocked into MapBuf at t2; MapBuf → Mcr/TestSyndrome/ProcSRN at t3,
  or into the Map at t14 if no delays (HM 2648-2652).
- **ReadMap** (FF 031, with Map← = "RMap←"): entry is not modified; old contents read from pipe (HM 2654-2661, 1265).
  OPEN: whether RMap← still clears Ref (text says "prevents the map entry from being modified" → assume no change at all).

### 5.5 Flushing (HM 2663-2716)
- Changing RP/WP/Dirty or sampling Ref/Dirty requires flushing the page's munches first (16 Flush← per 256-word page).
- Whole-cache clear trick: use Mcr UseMcrV/McrV per column + PreFetch← to vacant pages → column filled with vacant
  entries; ~9 cycles per PreFetch (HM 2697-2716). Implies: a PreFetch← miss that page-faults still allocates the victim
  column and leaves it Vacant (emulate!).

---------------------------------------------------------------------------------------------------

## 6. The Cache

### 6.1 Organization (HM 3210-3242, FIG 9)
- 64 rows x 4 columns = 256 entries; each entry: 15 VA tag bits + 1 address parity + 4 flags + one munch
  (256 data bits + 32 check/parity bits) → 4k words (HM 3212-3216). (Expandable to 256 rows / 16k words, never built.)
- 4k cache addressing (FIG 9): VA[4:6] unused; **tag = VA[7:21]**; **row = VA[22:27]**; **word in munch = VA[28:31]**.
  16k cache: tag VA[5:19] (VA[4] unused or replaces parity), row VA[20:27] (HM 3224-3234).
- Lookup compares tag with the 4 columns of the row (HM 3239-3242). Vacant entries never match (HM 3275).
- Multiple entries for the same munch must never exist (cache malfunctions) (HM 2681-2684, 2692-2695).
- Data section has byte parity; error corrector recomputes byte parity when loading from storage (HM 7255-7258).

### 6.2 Flags per entry (HM 3268-3285)
- **Dirty**: set by Store←, cleared when loaded from storage; causes write-back when chosen as victim (map Dirty set then).
  Also set after a Store← that misses even if the miss faults (HM 3162-3166).
- **Vacant**: set by a Flush← hit, an IOStore← hit, or a Store← into a write-protected entry; cleared when loaded from
  storage. NOT set after SE or DE.
- **WP**: copy of map WP when the entry is loaded. Store← into a WP entry: entry invalidated (Vacant), "cache fault",
  and the map reports a WP fault (the store is processed as a miss → storage reference → WPFlt).
- **BeingLoaded**: set while the entry awaits storage data; any reference hitting the same row stays in the address
  section until it clears; following references/←Md held.

### 6.3 Replacement: VNV memory (HM 3246-3266)
- Per row: Victim (2 bits) and NextV (2 bits).
- On a miss, or a hit in Victim: Victim ← NextV. On a miss, hit in Victim, or hit in NextV:
  NextV ← (Victim[0]' , NextV[1]') (i.e. 2-bit value Victim.0' ,, NextV.1') — a value different from both old NextV and Victim.
  Used for fetches, Store←, PreFetch←, IFU fetches; NOT for IOFetch←, IOStore←, Map←.
  (Implementation note: apply the "Victim←NextV" and "NextV←..." using OLD values simultaneously.)
- Flush←: Victim written with 0 on a miss or with the hit column; NextV ← Victim.0' ,, NextV.1'. A dirty hit fabricates
  a FlushStore which again does Victim←NextV, NextV←Victim.0',,NextV.1' (VNV garbaged) (HM 3255-3261).
  OPEN: whether "Victim.0'" refers to the old or newly written Victim in the Flush case; assume old values.
- Mcr.UseMcrV: McrV/McrNV replace Victim/NextV for all misses (HM 3328-3332).

### 6.4 Per-reference cache behaviour (summary)
| Ref | Hit | Miss |
|---|---|---|
| Fetch/IFetch/LongFetch | word → Md (task) | storage read of munch into victim column (dirty victim written back after); Md after all 16 words |
| Store← | DBuf → cache word, Dirty←1 (if WP entry: Vacant←1, treated as miss → WP fault) | read munch, then write word, Dirty←1 |
| PreFetch← | nothing more | load munch; no Md change; map faults not reported to fault task (SE/DE are) |
| IFU fetch | word → F | load munch; map fault signalled to IFU |
| Flush← | clean: Vacant←1 immediately; dirty: FlushStore (BeingLoaded on, useless storage read, Vacant←1, then victim write) | no-op |
| IOFetch← | dirty hit: munch sent from cache (with storage timing); clean hit: from storage | from storage; no cache entry made |
| IOStore← | entry made Vacant (no write-back even if dirty) | storage write only |
| DummyRef←, Map← | no cache action | |
(HM 2218-2336, 2263-2303, 2315-2328)

---------------------------------------------------------------------------------------------------

## 7. Storage

- Modules: two identical boards each; up to 4 modules (slots 0..3); 16k-bit chips → 256k quadwords/module (1M words),
  64k chips → 1M quadwords (4M words); max 16M words; all modules same size; not interleaved: slot i holds the i-th
  quarter of real memory (HM 3170-3180). (**CONFLICT**: Table 1 says "one to four 256k x 16-bit memory modules
  (16k chips)" HM 383-384 and HM 292 says max 2^22 words; trust HM 3170-3174: 1M words/module with 16k chips.)
- Config' reports M0..M3 present and ChipSize (0=4k,1=16k,2=64k,3=256k) (FIG 10; HM 3181-3184). Memory adjusts automatically.
- Storage address (FIG 9, 256-word pages): munch address = RP[0:15],,VA[24:27] (20 bits; with VA[28:31] the 24-bit real
  word address). 1k-word pages: munch address = RP[0:15],,VA[22:27]; 4k-word pages: RP[0:15],,VA[20:27] (FIG 9; the
  high RP bits are unused ("x") for smaller chip sizes, per the FIG 9 storage-has table). ECC quadword address (HM 3124-3127): RP[0:15],,VA[24:27],,quadword[0:1] (256-word pages)
  or RP[2:15],,VA[22:27],,quadword (1k pages).
  Emulator model: real word address = (RP << 8) | VA[24:31] for 256-word pages, masked to installed storage size.
  OPEN: behaviour for RP beyond installed storage (address wraps/aliases per chip size wiring in FIG 9 storage table).
- Refresh: one refresh reference every 16 us, 8 cycles (13 with 4k RAMs); defers to normal refs in first 8 us of the
  period, preempts in the last 8 us (HM 3194-3207). Emulator may ignore except for timing.
- Clocks: memory clocks run whenever RunRefresh is true even with the processor halted (HM 3300-3309).

## 8. Error correction (HM 3108-3166, FIG 11)

- Munch = 4 quadwords; each quadword = 64 data + 8 check bits (HM 3110-3111). SEC-DED per quadword.
- Reported per munch: the first DE if any, else the last SE (HM 3118-3120). Pipe4 records Quadword (index of reported
  quadword) and the 8-bit Syndrome.
- LoadTestSyndrome: TestSyndrome[0:7] xor'ed into check bits on storage writes; bit 8 "DisEC'" (EMemDefs tsyn.econ = 200
  → bit 8 = 1 enables correction) (FIG 10). When enabled, SEs are corrected; DEs leave data unmodified (HM 3121-3123).
- Syndrome interpretation (HM 3129-3160, FIG 11, Prin5 lines ~95-120):
  - 0 → no error.
  - Exactly one 1 bit → check bit error (200→cb0 ... 001→cb7), data unchanged.
  - Odd parity, ≥3 ones: syndrome[4:6] = word code: 011→word0, 101→word1, 110→word2, 111→word3; other codes → DE
    ("triple error"); syndrome[0:3] = bit-in-word with bits reversed (bit number = s3 s2 s1 s0).
  - Even number of ones (non-zero) → DE. Syndrome[7] = parity of syndrome.
- FIG 11 gives the complete H-matrix (which data bits feed each of the 8 check bits, and the syndrome value for each
  data bit error in each word, e.g. word0 bit0 → 007, bit1 → 206...). The emulator only needs this if it injects errors;
  recommended: model storage as error-free, always syndrome = 0 (pipe Syndrome = TestSyndrome on read-after-test-write is
  the only observable, HM 3156-3160, 3454-3458).
- Storage writes leave garbage in EcFault/Syndrome per HM 3154-3155, but HM 2966-2967 says IOStore← and dirty-victim
  writes zero Syndrome and EcFault and only Map← leaves junk. **CONFLICT**: follow HM 2966-2968 (zero them).

---------------------------------------------------------------------------------------------------

## 9. The Pipe

### 9.1 Structure and addressing (HM 2832-2910)
- 16 entries x 6 words (Pipe0..Pipe5), addressed by 4-bit SRN.
- **ProcSRN** (4 bits, loaded by FF 127 ProcSRN←B from B[12:15], via MapBuf at t3; Table 4 HM 629): selects the entry
  read by B←Pipei AND is the private entry used by **all task 0 and task 15 references except PreFetch← that misses
  (and the implied FlushStore/victim references)** (HM 2867-2871).
- **ASRN** (invisible, readable in Config'/FaultInfo' bits 4:7): ring pointer over SRNs 2..15 for all other references
  (io tasks, emulator PreFetch misses, FlushStore, victim writes). Assigned at t2; **advanced to the next ring value iff
  the reference starts the map** (HM 2884-2887). A reference starts the map unless it is DummyRef←, a cache reference or
  PreFetch← that hits, or a Flush← that misses or clean-hits (HM 2889-2892). Ring order: OPEN whether 2→3→…→15→2 (assume so).
- Convention: emulator keeps ProcSRN=0; fault task uses 1 for its own refs and restores 0 before blocking (HM 2875-2882).
- Emulator has one private entry → must ←Md before Map←, Flush←, DummyRef← if a fetch/store may be in progress (HM 2896-2906).

### 9.2 Bit layouts (FIG 10; FF numbers HM 1347-1354, D1Lang 746-753)
All layouts below are the **high-true logical** values; "Raw" says what B←PipeN actually puts on B.

**Pipe0 — FF 161 B←Pipe0 (=VaHi), raw high-true**
| bits | field |
|---|---|
| 0:3 | read as 1111 |
| 4:15 | VA[4:15] |
(DMesaFaults: "The @#&%*!$ hardware returns ones in VAHi[0:3]"; masks with 7777.)

**Pipe1 — FF 162 B←Pipe1 (=VaLo), raw high-true**: bits 0:15 = VA[16:31]. VA readout is in the same bit positions as
BrLo←/BrHi← (FIG 10).

**Pipe2 — FF 163 B←Pipe2', raw = NOT(layout)** (microcode always does NOT(Pipe2'): DMesaFaults 57, memSubrsX 818-822)
| bits | field |
|---|---|
| 0:1 | RefType: 0 undefined, 1 storage read (Fetch/Store/PreFetch/IOFetch/IFU fetch), 2 storage write (IOStore or dirty victim write), 3 Map← or non-storage op |
| 2:3 | SubTask |
| 4:7 | Task |
| 8 | EmuFault (from FaultInfo, not stored in pipe) |
| 9:11 | NFaults-1 (7 = no fault) (from FaultInfo) |
| 12:15 | SRN of first fault (from FaultInfo) |
(memDefs 73-84; Prin5 case 1.) Bits 8:15 duplicate B←FaultInfo' but reading via Pipe2' does not reset them (HM 2845-2849, 3080-3082).
OPEN: RefType for Flush←/DummyRef← presumably 3; for a FlushStore read presumably 1.

**Pipe3 — FF 164 B←Pipe3' (=Map'), raw = NOT(RP)**: bits 0:15 = RP from the map (the *old* map contents for Map←)
(memSubrsX `rscr _ not(Pipe3')`; FIG 10 "Real page no. (RP)").

**Pipe4 — FF 165 B←Pipe4' (=Errors'), mixed polarity**
Logical high-true layout (Prin5 case 2; Table 17; EMemDefs/memDefs):
| bit | field |
|---|---|
| 0 | Ref (old map Ref) |
| 1 | MapTrouble |
| 2 | WP (old map WP) |
| 3 | Dirty (old map Dirty) |
| 4 | MemError |
| 5 | EcFault |
| 6:7 | Quadword (index of reported quadword) |
| 8:15 | Syndrome (8:11 reversed bit-in-word, 12:14 word code, 15 parity) |
Raw encoding: NOT(raw) = FIG 10 labelling = {Ref, MapTrouble', WP, Dirty, MemError', EcFault', Quadword', s0..s3,
wordcode', parity} — confirmed by microcode: EMemDefs pipe4.notMapTrouble=b1, notMemError=b4, notEcFault=b5 applied to
NOT(Errors') (DMesaFaults 56, 67). So **raw = logical XOR 0o130361 when Quadword is treated as in FIG 10**.
**CONFLICT**: manual says "150361B xor Pipe4' produces high-true values" (HM 2838-2840, also in the Bravo source) —
inconsistent with FIG 10 and with the fault-handler microcode in bits 1/2; believed to be a typo for 130361.
Diagnostics (memSubrsX 814-817) compute true = NOT(raw) xor (b1,b4,b5,b12,b13,b14), i.e. they treat raw Quadword as
low-true (mask 131761). **OPEN**: polarity of Quadword bits 6:7 (no production code reads it; pick FIG 10 / 130361).
Fault decode (Table 17 HM 3005-3014; Prin5): MapTrouble,MemError,EcFault = 1,1,x MapPE; 1,0,x page fault or WP fault;
0,0,0 none; 0,1,x DE; 0,0,1 SE. WPFlt vs PageFlt: WPFlt iff map WP=1, Dirty=0 and Pipe5.Store'=0 (store) (HM 3016-3019; DMesaFaults 196-203).

**Pipe5 — FF 167 B←Pipe5 (=PRef), raw high-true** (FIG 10; memDefs 111-125; Prin5)
| bit | field | stored in pipe? |
|---|---|---|
| 0 | MapBufBusy | not really pipe; global (read via Pipe5) |
| 1 | FlushStore (dirty victim write triggered by Flush←) | pipe |
| 2 | ProcTag ("Tag", "cache tag bit") — OPEN meaning; likely "reference used ProcSRN" | pipe |
| 3 | CacheRef (fetch or Store←) | pipe |
| 4 | Store' (0 = Store←) | pipe |
| 5 | IFURef | pipe |
| 6:7 | ColVic: cache column of hit, or of victim on miss | pipe (written at t4) |
| 8 | Dirty (cache flag) | read from cache address section for row of last ref, column of hit/victim |
| 9 | Vacant | " |
| 10 | WP | " |
| 11 | BeingLoaded | " |
| 12:13 | NextVictim (row's NextV) | " |
| 14:15 | Victim (row's V) | " |
"Pipe5[0:7] are in the Pipe, Pipe5[8:15] are values read from cache address section during last ref" (FIG 10, HM 2849-2852).
With Mcr.DisCF the four flags read as 0 (HM 3408-3409).

**Config' — FF 166 B←Config'** (FIG 10; memDefs 148-161): bits 0:3 ProcSRN, 4:7 ASRN, 8 M0, 9 M1, 10 M2, 11 M3,
12:13 ChipSize (0=4k,1=16k,2=64k,3=256k x1 chips), 14 MapDirtyb, 15 MapParity. Raw polarity: name is primed → assume
raw = NOT(layout). OPEN: confirm polarity (memDefs comments "Rev C encoding for icType"; EMemDefs ChipSize = b12,b13,
"bits per chip = 2^(12+2n)"; M0bit=200 etc. — EMemDefs uses these after reading, inversion not shown).

**FaultInfo' — FF 160 B←FaultInfo'** (FIG 10; memDefs 127-137; EMemDefs 23-25): bits 0:3 ProcSRN, 4:7 ASRN, 8 EmuFault,
9:11 NFaults-1 (7 = none), 12:15 SRN of first fault. Raw = NOT(layout) (DMesaFaults reads NOT(Pipe2')/tests fi.* bits;
"All ones => no fault", "All zeroes => one fault", DMesaFaults 60-66). **Reading B←FaultInfo' resets EmuFault and FaultCnt**
(and kills a pending fault-task wakeup, HM 3080-3081, 3366). **CONFLICT**: Table 11c (HM 1347) says "B[8:11]←SRN for 1st
fault, B[12:15]←number of faults" — contradicted by FIG 10 and all microcode; use FIG 10.

### 9.3 When pipe fields are written / valid (HM 2912-2977)
- Pipe0,1,2,5 (VA, task, subtask, cache control) written at t3 of the reference (end of address-section cycle) and
  readable in the next instruction (B←Pipei held 1 cycle there); FlushStore and ColVic written at t4 (HM 2926-2931, 2969-2974).
- Pipe3/Pipe4 map info written after the map read (best case t14), EC info after storage read (t48) (HM 2975-2977).
- Entries are not reset at reference onset; Pipe3/4 not written unless storage is accessed → may describe an older reference (HM 2933-2936).
- DummyRef←: only Pipe0/1/2 meaningful; Flush←: Pipe5 cache info also valid (HM 2950-2953).
- Fetch/Store: completion of map read indistinguishable from completion → do ←Md then read pipe (HM 2955-2960).
- IOFetch/IOStore/PreFetch: no completion signal (HM 2962-2964).
- Illegal: ALU arithmetic on pipe data; B←Pipei in the same instruction as a reference (HM 2842-2844).
- IFU refs are disabled in cycles doing FF 160-167 (B←FaultInfo', B←Pipei, B←Config') and 120-127 (HM 2351-2355).

---------------------------------------------------------------------------------------------------

## 10. Faults and errors

### 10.1 Unrecoverable errors → MemoryPE (halt if enabled) (HM 2985-2997, Table 27 HM 7107-7110, 7243-7247)
- Cache data byte-parity error detected on write of a dirty victim / dirty Flush hit (not on ←Md or IFU read: processor
  checks Md parity → MdPE; IFU checks F/G parity → IFU trap).
- Fast input bus parity error. Cache address memory parity error.
- No parity on Mar or BR (HM 7239-7241).

### 10.2 Faults (HM 2999-3088)
- Indicated by MapTrouble/MemError/EcFault in Pipe4; fault task (task 15) woken unless Mcr.NoWake.
- Which refs can fault: MapTrouble on fetch/store that miss, IOFetch←, IOStore←, FlushStore, dirty-victim write → wake.
  Flush←, DummyRef← never MapTrouble. Map←, PreFetch←, IFU fetch may record MapTrouble in the pipe but **never wake**
  the fault task; IFU map faults go to the IFU (§12.7) (HM 3020-3026).
- SE/DE: on any cache ref or PreFetch← that misses, or IOFetch←; never Map←, IOStore←, DummyRef←, Flush← (HM 3033-3035).
  SE wakes fault task only if Mcr.ReportSE' = 0 (and NoWake=0) — note the bit is named "ReportSE'" in Mcr bit 14, i.e.
  1 = don't report SEs (HM 3036-3037, 3345, FIG 10, EMemDefs mcr.noReportSE=b14). Data errors on IFU fetches and
  PreFetches ARE reported to the fault task (HM 3039-3042, 3976-3993).
- IOFetch fault line to the device: DE only, never SE (HM 3037-3038, 2283-2287, 4797-4799).
- Mcr.WMiss: wake fault task on every miss (HM 3344).
- On a fault (HM 3044-3070):
  - Hold continues until the fault is reported (if rules obeyed).
  - EmuFault ← 1 if the faulting entry is the private entry (0 or 1) pointed at by ProcSRN.
  - FirstFaultSRN loaded if FaultCnt = -1 (no faults) or FirstFaultSRN was 0 (sic). FaultCnt incremented.
  - FaultInfo updated and fault task woken at the end of the storage pipeline, early enough that it runs before the
    faulting task's hold terminates. Any operation that might fault is illegal with tasking off.
  - References leave the pipeline in entry order (dirty-victim write after its miss's read).
  - The faulting task is not blocked; hold terminates as though no fault; the fault task may change its TPC (LdTPC).
- Fault task model: DMesaFaults 43-90 / XMFaultTask (read Errors', Pipe2', check NFaults/EmuFault/MapTrouble, then
  RdTPC/LdTPC the emulator to a trap routine; stack errors via Pd←Pointers bits 8/9).

---------------------------------------------------------------------------------------------------

## 11. Other memory FF functions and registers

| FF | Name | Action | Source |
|---|---|---|---|
| 031 | ReadMap | with Map←: don't modify map (RMap←) | HM 1265 |
| 026 | Carry20 | carry-in to ALU bit 11 (add 16 for munch stepping) | HM 1262, 2305-2307 |
| 122 | CFlags←A' | write the 4 cache flags of entry (row of last reference, column of hit/victim) from Mar bits 8:11; data inverted: to set flags F, put NOT F (diag memSubrsC 429-434, 518-520); Mar must be stable in the previous instruction too | HM 1311, 3402-3417, FIG 10 |
| 123 | BrLo←A | BR[16:31] ← A | HM 1312 |
| 124 | BrHi←A | BR[4:15] ← A[4:15] | HM 1313 |
| 125 | LoadTestSyndrome | TestSyndrome ← DBuf (bits 0:7 syndrome, 8 DisEC' (1=EC on)); use after Store← with TaskingOff | HM 1314, 3464-3469, FIG 10, D1Lang 710 |
| 126 | LoadMcr[A,B] | Mcr[0:10] from Mar (A), Mcr[13:15] from B (via MapBuf), loaded t3 | HM 1315, FIG 10, Table 4 HM 628, D1Lang 711 |
| 127 | ProcSRN←B | ProcSRN ← B[12:15] (through MapBuf, t3) | HM 1316, D1Lang 712 |
| 160-167, 175 | B← FaultInfo'/Pipe0-5/Config'/DBuf | see §9.2 | HM 1347-1360 |
CONFLICT: LoadTestSyndrome source — DBuf per HM 1314, 3464, D1Lang 710; Table 4 (HM 621) and HM 2641-2652 say MapBuf is
shared with "LoadTestSyndrome". Recommend DBuf (explicit text + example code HM 3464-3469), but block it during MapBufBusy too.

**Mcr** (FIG 10; HM 3311-3349; memDefs 53-69):
| bit | field |
|---|---|
| 0 | dVA←Vic: on each reference write the cache tag of (row of VA, column Victim) into pipe VA (VA[4:21]); also prevent map and storage automata from starting (no ring entries) |
| 1 | FDMiss: force every cache reference to miss and write the victim even if clean; such misses don't hold |
| 2 | UseMcrV |
| 3:4 | McrV |
| 5:6 | McrNV |
| 7 | DisBR |
| 8 | DisCF (flags read 0, not written) |
| 9 | DisHold |
| 10 | NoRef (disable storage references) |
| 11:12 | unused |
| 13 | WMiss |
| 14 | ReportSE' (1 = don't wake on SE) |
| 15 | NoWake |
Normal operation: all 0 except possibly ReportSE'. Illegal to load while references in progress (HM 3347-3349).
EMemDefs CONFLICT: defines mcr.disCF and mcr.disBR both as b8 (typo); memDefs has disBr=b7, disCF=b8 = FIG 10.
Mcr is not readable by the processor (only via DMux) (HM 3313-3315).

---------------------------------------------------------------------------------------------------

## 12. Fast I/O (HM 4761-4808, 2265-2303)

- Transaction = exactly one munch (16 aligned words); one word per clock (16 clocks = 8 cycles) (HM 4762-4765, 2271-2273).
  Low 4 VA bits ignored by the hardware (HM 2272).
- Initiated by IOFetch← / IOStore← (io tasks only); no further processor interaction except fault reporting (HM 4775-4778).
- IOFetch←: if not in cache → from storage, no cache entry made; in cache and clean → still from storage; in cache and
  dirty → from cache but with storage timing. Data goes on the fast output bus (Fout) with task and subtask of the issuing
  instruction; Fault line set at the last word if a fault other than corrected SE (HM 2271-2287, 4797-4799).
  Does not disturb Md, DBuf, MapBuf (HM 2290).
- IOStore←: always to storage; any cache entry for the munch is made Vacant without write-back; device supplies 16 words
  over the fast input bus when asked; memory supplies task/subtask for identification (HM 2296-2303). Sets map Ref and Dirty.
- CONFLICT: HM 4784-4786 says "Fin bus (IOFetch's) or Fout bus (IOStore's)", contradicting HM 517-523 (Fout = error corrector
  → fast output device) and HM 2280-2283. Use: IOFetch → Fout, IOStore → Fin.
- Both buses: 16 data + 2 byte-parity bits; Task, Subtask, Next sync signal (HM 4793-4801).
- Fetch transport happens at the end of the reference (after error correction); store transport at the beginning in parallel
  with mapping; so a fetch's transport may follow a later store's (HM 4778-4782). Ordering of storage references preserved (HM 4770-4773).
- Latency: worst-case ~49.5 cycles wakeup→last word for fetch; store ~40 (HM 4813-4836). Data arrives ~20 cycles after the
  first IOFetch← (display analysis HM 6445-6447). New munch every 8 cycles max.
- Display (DDC): DWT (very high priority, subtasks 0=channel A, 2=channel B) loop:
  `ACount←(ACount)-T, Branch[DWTCheck,R<0]; AAddress←(IOFetch←AAddress)+(Output←T), Block, Branch[DWTStart];`
  with T = 20B (munch step) and BR loaded by BrLo/BrHi from DHT parameters; DDC spaces DWT wakeups ≥ N cycles (≥8)
  (HM 6169-6214). The DDC receives words alternately into REven/ROdd and writes 32-bit FIFO words (HM 5791-5822).
  The device identifies its data by the task/subtask on the bus.
- Emulator model: on IOFetch← issue, schedule (after storage queueing) delivery of 16 words to the device registered for
  (task, subtask); on IOStore← request 16 words from the device.

---------------------------------------------------------------------------------------------------

## 13. IFU

### 13.1 Overview (HM 3477-3534, FIG 12)
- 4 instruction sets (InsSet[0:1]) x 256 opcodes; opcodes 1, 2 or 3 bytes; operand bytes α, β (HM 3488-3493).
- PC: 16-bit byte displacement from BR 31 (code base): bits 0:14 word offset, bit 15 byte select; wraps at segment ends
  (no detection) (HM 3496-3502). Pipe PCs: PCF (word PC, the fetch/write pointer), PCFG (read pointer), PCJ, PCM, PCX
  (HM 4357-4364, FIG 12). B←PCX' reads PC of the current opcode, inverted (HM 3624-3626).
- **Byte order kludge**: InsSet 0 and 1: byte 0 of a word = bits 0:7; InsSet 2 and 3: byte 0 = bits 8:15 (HM 3504-3507).
- Start: InsSetOrEvent←B selects set, then PCF←B; IFU fetches words BR[31]+PCF[0:14] from the cache, starting at byte
  PCF[15] (HM 3509-3512).
- F and G (16-bit) are on the memory board (MemD); single bytes move to J (opcode) / H (operand) on the IFU board; InsSet
  and J address IFUM (1024 x 24 bits + 3 parity) (HM 3514-3520, 4366-4378).

### 13.2 IFUM entry format (Table 18 HM 3522-3539; Table 20 HM 3650-3690; D1Lang 149-158, 1071-1118; IfuDefs 261-301)
IFUM word = two 16-bit halves written/read through B. Logical fields: Length' (2), TPause' (1), TJump' (1), IFaddr' (10),
RBaseB' (1), MemB (3), Sign (1), PackedA (1), N (4), + 3 parity.

**LH (high-order) half — IFUMLH←B / B←IFUMLH'**
| B bits | field (write) | read via NOT(B←IFUMLH') |
|---|---|---|
| 0:2 | (ignored) | IdCnt: count of ←Id's since start of opcode |
| 3:4 | (ignored) | InsSet |
| 5 | PackedA | PackedA |
| 6:15 | IFaddr' = NOT(starting address bits TNIA[4:13]) | IFaddr' |
(IfuDefs ifuLHmaskC = 3777 = low 11 bits; D1Lang 152-153 "IFD@ IM address high-true (transformed by MicroD, inverted,
and put in 6:17)"; DMesaFaults 161-163 `T_NOT(IFUMLH'); T AND 14000` tests InsSet.)

**RH (low-order) half — IFUMRH←B / B←IFUMRH'**
| B bit(s) | field |
|---|---|
| 0 | Sign |
| 1 | IPar.0: even parity over N, MemB[1:2], IFaddr[0:1] |
| 2 | IPar.1: even parity over IFaddr[2:9] |
| 3 | IPar.2: even parity over PackedA, Sign, Length', MemB.0, RBaseB', TPause', TJump' |
| 4:5 | Length' (encoded: length 1 → 2, 2 → 1, 3 → 0; 3 = length 0 illegal) |
| 6 | RBaseB' (inverted RBase init: stored = 1 xor RBase) |
| 7:9 | MemB (0-3: MemBX-relative; 4-7: BR 34B-37B) |
| 10 | TPause' |
| 11 | TJump' |
| 12:15 | N (17B = no N operand) |
Read back: NOT(B←IFUMRH') = the written word (ifuRamSubrs 97-105).
Type encoding (TPause',TJump'): regular = 1,1; pause = 0,1; jump = 1,0 (D1Lang 1104-1113: TYPE'@[3]/[1]/[2]).
Length' = AND[3, NOT length] (D1Lang 1099). RBaseB' = XOR[1,rbase] (D1Lang 1105). 1-byte jump: Sign = disp bit 5,
PackedA = disp bit 4, N = disp[0:3] low 4 bits (6-bit signed displacement) (D1Lang 1110-1113).
Parity ("even parity") per ifuRamSubrs 484-530: parity bit = 1 iff the covered field bits (as stored) have an odd
number of ones (so the group incl. parity bit is even). IFUM parity is checked on every read; failure → RamParityErr trap.

**CONFLICT**: Table 11c (HM 1328-1330, also Bravo d1processor 290-291) lists FF 134 "IFUMRH←B: PackedA←B.5, IFaddr'←B[6:15]"
and FF 135 "IFUMLH←B: Sign, PE, Length', ...", i.e. the halves swapped relative to Table 20 and the diagnostics. D1Lang
719-720: IFUMRH_ = FF 134, IFUMLH_ = FF 135; diagnostics write the 11-bit PackedA/IFaddr word with IFUMLH_. Therefore:
**FF 134 = IFUMRH←B loads the Sign/parity/Length'/.../N half; FF 135 = IFUMLH←B loads PackedA/IFaddr'.** Reads: FF 172 =
B←IFUMRH', FF 173 = B←IFUMLH' (HM 1357-1358, D1Lang 758-759).

IFUM write protocol (HM 3661-3673, 4108-4150): addressed by InsSet and BrkIns; ≥1 intervening instruction after BrkIns←/
InsSetOrEvent←; data must be on B for two cycles (t1..t3), tasking off; IFUReset before (twice, ≥36 cycles apart, if fetches
may be outstanding) and after (to clear BrkPending). Read: two instructions after BrkIns←, one after InsSet.
For an emulator: write IFUM[InsSet*256+BrkIns] half at the FF; ignore glitch rules.

### 13.3 IFUJump and dispatch (HM 1917-1960, 3545-3556, 3722-3830, 4410-4416, FIG 6)
- JCN encoding: 001nn111 → IFUJump[n] = JCN 047, 057, 067, 077 (octal) for n = 0..3 (FIG 6; D1Lang 975-976).
  TNIA = CIA[2:3] ,, IFaddr[4:13] ,, n (FIG 6, HM 1920-1923). Link ← CIA+1 on every IFUJump (HM 1929).
- At t0 of the target instruction (if not a trap and not a conditional hold-back): RBase ← RBaseB (0/1);
  MemBase ← 0,MemBX,MemB[1:2] (MemB[0]=0) or 34B+MemB[1:2] (MemB[0]=1); N, Sign, Length, PackedA, α loaded into X;
  β to M if Length=3 (HM 3551-3556, 4410-4416). StkP saved at t2 of an instruction dispatched by the IFU (for RestoreStkP,
  FF 145) (HM 819-820, Table 11c HM 1337).
- **Conditional exit**: an FF branch condition true in the same instruction as IFUJump[n] disables IFU advance: control
  goes to entry n OR 1 (e.g. IFUJump[2,cond] → entry 3) of the *next* opcode's vector, but the IFU does not advance, so the
  current opcode continues; RBase and MemBase are nevertheless initialized as if the next opcode started (HM 1931-1940,
  3734-3743). (Branch condition ORs 1 into TNIA[15] per normal conditional rules.)
- Entry vector length 1-4 per instruction set (INSSET[i,n], D1Lang 1073-1095); trap vectors follow same convention (HM 3827-3829).
- IFUJumps confined to the current 4k IM quadrant (HM 1710-1712).

### 13.4 Operand delivery (←Id) (Table 19 HM 3566-3601; HM 3584-3601, 4418-4430; SimIfu 412-433)
Sources of Id: ASEL=5 A←Id; Fetch←Id/Store←Id (ASEL 2/3, FF[0:1]=1); RisId (FF 034) replaces RM/STK, TisId (FF 035)
replaces T on A/B/shifter; IFetch← uses Id without advancing (HM 503-506, 1266-1267, 2164-2169).
Each "taking" of Id advances to the next item. Sequence:
| Type | Length | PackedA | Sequence of ←Id values |
|---|---|---|---|
| Jump | 1 or 2 | - | Length, Length, Length, ... (displacement consumed internally) |
| Jump | 3 | - | illegal |
| Regular/Pause | 1 | - | N (if N≠17B), Length, Length, ... |
| Regular/Pause | 2 | 0 | N (if ≠17B), α (sign-extended iff Sign=1), Length, ... |
| Regular/Pause | 2 | 1 | N (if ≠17B), α[0:3], α[4:7], Length, ... |
| Regular/Pause | 3 | 0 | N (if ≠17B), α (sign-ext iff Sign), β, Length, ... |
| Regular/Pause | 3 | 1 | N (if ≠17B), α[0:3], α[4:7], β, Length, ... |
- Values: N delivered zero-extended 0..15 (DMesaLS: LIN1 with N=0 does (ID-1) RCY 1 = 177777; LINI N=2 → 100000);
  α delivered zero-extended 0..255 when Sign=0 (DMesaLS 146-152: LINB = (ID) OR 177400); sign-extended to 16 bits when
  Sign=1 (OPEN: exact extension width — assume full 16-bit sign extension from α[0]); nibbles 0..15; β 0..255 (OPEN: β is
  never sign-extended — assumed); Length = 1, 2 or 3.
- Length after operands is used for fall-through: `T←(Id)-(PCX')-1` = PCX + Length (HM 3632-3638).
- Opcodes need not consume operands before IFUJump except 3-byte opcodes, which must consume α (both nibbles if packed)
  before the IFUJump (not concurrently) (HM 3592-3601, 4425-4428). At most 7 ←Id's per opcode (IdCnt is 3 bits) (HM 3600-3601, 4181-4184).
- Arithmetic on Id is allowed (IFU is a fast B source) unless the previous instruction used a slow external B source (HM 964-970).

### 13.5 Opcode types and PC handling (HM 3603-3646, 3628-3646)
- **Regular**: successor = byte after last operand. **Jump**: successor = PC + displacement, where Length=1:
  displacement = 6-bit signed Sign,PackedA,N (range PC-40B..PC+37B); Length=2: α (Sign=0, i.e. 0..255 forward) or
  sign-extended α (Sign=1); Length=3 illegal (HM 3608-3614). Displacement is added to PcJ (FIG 12 "Jump displacement",
  "PcJ", "Adder") — i.e. relative to the jump opcode's own byte PC (consistent with HM 3610-3611 "PC - 40 to PC + 37").
- **Pause**: no successor; IFU stops fetching; program must PCF←B before the next IFUJump (HM 3603-3605, 3617-3618).
- Conditional jumps: encoded as jump (on false, PCF←fall-through) or regular (on true, PCF←target) (HM 3628-3646).
- **PCF←B** (FF 100): load PCF at t3, clear and restart the pipeline. PCF←B does not change PCX. IFUJump illegal in the PCF←
  instruction and the next one; IFU NotReady until ≥ the 5th cycle after PCF← (HM 3642-3646, 3663, Timing HM 3833-3838).
- **B←PCX'** (FF 170): PC of the currently executing opcode, inverted; changes only on IFUJump (HM 3624-3627, 3677).
  At traps, PCX = PC of the opcode that would have executed (HM 3911-3914).
- IFU pipeline fill: stays 5-6 bytes ahead; on a jump opcode recognized in J, F/G/H are discarded and refilled (HM 3616-3622).

### 13.6 IFU FF functions (Table 11b/11c HM 1289-1360; Table 20 HM 3650-3720; D1Lang 691-759)
| FF | Name | Action |
|---|---|---|
| 100 | PCF←B | as above |
| 101 | IFUTest←B | test register: B[0:7] TestFG, 8 TestParity, 9 TestFault, 10 TestMemAck, 11 TestMakeF←D, 12 TestFH', 13 TestSH', 14 TestEn, (15 disables junk-task wakeups per HM 4288-4291); also dismisses junk wakeup (HM 1293) |
| 102 | IFUTick | tick IFU clocks once per TestFH/TestSH |
| 103 | RescheduleNow | trap the next successful IFUJump (if ≥ 2 cycles later); Reschedule BC not affected |
| 104 | AckJunkTW←B | B[15]=1 disables junk wakeups (not IFU proper) |
| 130 | InsSetOrEvent←B | B[0]=1: InsSet ← B[6:7] at t3; B[0]=0: event counter control B[4:15]. Illegal unless IFU paused/reset or PCF← precedes next IFUJump |
| 132 | Reschedule | see §13.8; also sets Reschedule branch condition (emulator) |
| 133 | NoReschedule | clear reschedule trap request and branch condition |
| 134 | IFUMRH←B | (see CONFLICT §13.2) |
| 135 | IFUMLH←B | |
| 136 | IFUReset | halt/clear IFU pipeline, clear errors, test features, BrkPending; not Reschedule, not InsSet; IFUTest ← 1 (HM 4287-4289) |
| 137 | BrkIns←B | BrkIns ← B[0:7] at t3 (Table 4 says t2), set BrkPending; BrkIns replaces the next opcode loaded into J, then BrkPending clears; also IFUM address |
| 170 | B←PCX' | |
| 172 | B←IFUMRH' | |
| 173 | B←IFUMLH' | |
| 034/035 | RisId/TisId | Id replaces RM/STK resp. T |
Branch condition 6 (JCN[5:7]=6 or FF 066) = Reschedule in the emulator, IOAtten' in other tasks (Table 13 HM 1773-1785).

### 13.7 Traps (HM 1942-1960, 3901-3993; FIG 12; IfuDefs 216-228)
- When a trap condition exists, the IFU substitutes a trap address for IFaddr at the next IFUJump; the trap vector is
  entered exactly like an opcode (entries n = 0..3 per IFUJump[n]); RBase, MemBase and Id are set per the opcode PCX
  points at, except for NotReady (all undefined) (HM 3903-3916).
- Trap address (TNIA[4:13]) = (3-InsSet)<<6 (i.e. the 1's complement of InsSet in TNIA bits 8:9, octal 300/200/100/000)
  OR the base below; TNIA[14:15] = n (HM 1956-1959; DMesaFaults 103 `MesaTrapBase = 300 - InsSet<<6`):
| Priority | Condition | Base (octal) |
|---|---|---|
| 1 (highest) | IFUM parity error (RamParityErr) | 74 |
| 2 | NotReady | 34 |
| 3 | Reschedule | 14 |
| 4 | FG (cache data) parity error | 04 |
| 5 (lowest) | IFU map fault ("K fault") | 00 |
  (priority HM 3917-3918; addresses FIG 12 trap table and IfuDefs 216-227; e.g. Reschedule at 14-17,114-117,214-217,314-317 HM 1957-1958.)
- **NotReady**: IFU lacks opcode+operands. Usual handler: `FreezeBC, IFUJump[n]` in each entry (HM 3920-3936).
  IFUJumps that hit NotReady are not counted for Reschedule (HM 4049-4050).
- **IFUM parity**: the IFUJump to the affected opcode traps (HM 3938-3939).
- **FG parity**: bad parity on any byte from memory; PCX correct but the faulty byte may be ahead of PCX (HM 3941-3948).
- The IFU holds an IFUJump one cycle prior to an FG-parity or IFUM-parity trap (HM 3950-3951, 2017-2018). IFUReset
  required after these before restart (HM 3953-3954).
- **Map fault on IFU fetch**: memory does not wake the fault task; signals the IFU (Fault with MakeF←D), which carries the
  fault through its pipeline; the IFUJump to an opcode with ≥1 byte (opcode or operand) in the faulted word goes to the map
  fault vector (HM 3020-3026, 3963-3974, 1954-1956). Faults on bytes fetched speculatively past a jump/pause are discarded.
  Fault task must skip pipe entries created by IFU map faults (HM 3967-3968). Mesa handler re-fetches [PCX..PCX+len) with
  processor fetches to provoke a normal fault (DMesaFaults 121-138).
- **SE/DE on IFU fetch**: reported to fault task like processor fetches; IFU proceeds with the (corrected) data; fault task
  runs before the F register is loaded from the bad munch; on DE the fault task clears the munch and uses RescheduleNow
  (HM 3976-3993).
- Trap entry: after Reschedule trap the IFU is undefined except PCX'; PCF← required to restart (HM 4069-4071).

### 13.8 Reschedule (HM 3695-3706, 4036-4071)
- Reschedule (FF 132): sets WantResched; next IFUJump dispatches normally but the reschedule trap address drops into IFAddr
  at t2 of that instruction; the following successful IFUJump traps — unless it is in the instruction immediately after the
  first, in which case the third traps. Sets emulator Reschedule branch condition.
- RescheduleNow (FF 103): trap the next successful IFUJump if it is ≥ 2 cycles later; BC unaffected.
- Flip-flops remain set until NoReschedule; not cleared by IFUReset (system reset must do NoReschedule).
- SimIfu (lines ~95-115) models: FF132 → WantResched=1; FF103 → ReschedPending=1; FF133 → both 0; ReschedPending set
  when WantResched & an IFU dispatch (XLd) occurs.

### 13.9 Breakpoints and IFUReset (HM 4010-4106)
- IFUReset: clears errors, stops IFU references, clears BrkIns feature and test features. A second IFUReset ≥ 36 cycles later
  guarantees complete reset (outstanding refs may complete and disturb F/G) (HM 4010-4032).
- BrkIns←B then PCF←: first opcode loaded into J is replaced by BrkIns (HM 4084-4091, 3681-3685). IFUReset required before
  BrkIns← (HM 4105-4106).

### 13.10 Pipeline mechanics (HM 4347-4433, FIG 12)
- Levels F, G (16-bit, memory board), H, J (bytes), M, X; each with a valid bit.
- After PCF←: IFU starts a reference at t1 of any cycle in which the processor is not using Mar (≤ 2 outstanding);
  cache word stored in F at t1, drops to G at t2; bytes to H at t3 / J at t4; bypass F/G→J when H invalid (HM 4366-4374).
- IFU references are not made while the processor makes a reference or executes FF 120-127 or 160-167 (also when the
  processor's referencing instruction is held); allowed during ←Md hold (HM 2351-2361, 3893-3897).
- Second IFU reference is issued only when memory is about to deliver data for the first (MakeF←D) (HM 2349-2350, 4331-4338).
- A jump invalidates F; an in-flight reference cannot be abandoned — its data is discarded when it arrives (HM 4379-4383).
- J loaded at even clock from next opcode; H at following odd clock from the next byte (HM 4388-4393).
- M loads from J (at t2) when M is (about to be) invalid and: Length=1; or Length=2 and H valid; or Length=3 and H valid
  and (F or G valid). If Length=3, β then drops from G into H (t3) (HM 4395-4403).
- Detailed per-clock sequences for restart at even/odd byte and 1/2/3-byte, jump cases: HM 4435-4530 (reproduce for
  cycle accuracy). Summary (HM 3831-3881): IFUJump succeeds on the 5th cycle after PCF← (1-byte opcode, or 2-byte at even
  byte), else 6th; a jump opcode creates a 3-cycle bubble; streams of 1-byte opcodes at 1/cycle never NotReady; 2-byte
  opcodes with α and no N at 1/cycle give 25% NotReady (40% if at odd bytes); each processor Mar cycle delays the IFU by one.
- IFU needs one memory reference per 2 bytes.

### 13.11 IFU testing (HM 4285-4345)
TestEn: IFU makes no memory refs; TestFG/TestParity substitute F/G byte and parity; TestFault, TestMemAck (memory accepted
ref, at t2 of a t1 ref), TestMakeF←D (memory loads F at t3); TestFH'/TestSH' enable half-cycle clocks on IFUTick.
Low priority for an emulator (diagnostics only); OPEN how much to implement.

---------------------------------------------------------------------------------------------------

## 14. FF quick reference for memory/IFU (octal)
000-017 A[12:15]←FF[4:7]; 020 A←RM/STK; 021 A←T; 022 A←Md; 023 A←Q; 026 Carry20; 031 ReadMap; 034 RisId; 035 TisId;
037 FlipMemBase; 075 TgetsMd; 076 FreezeBC; 100 PCF←B; 101 IFUTest←B; 102 IFUTick; 103 RescheduleNow; 105 MemBase←B;
107 Pointers←B; 122 CFlags←A'; 123 BrLo←A; 124 BrHi←A; 125 LoadTestSyndrome; 126 LoadMcr; 127 ProcSRN←B;
130 InsSetOrEvent←B; 132 Reschedule; 133 NoReschedule; 134 IFUMRH←B; 135 IFUMLH←B; 136 IFUReset; 137 BrkIns←B;
145 RestoreStkP; 160 B←FaultInfo'; 161 B←Pipe0; 162 B←Pipe1; 163 B←Pipe2'; 164 B←Pipe3'; 165 B←Pipe4'; 166 B←Config';
167 B←Pipe5; 170 B←PCX'; 172 B←IFUMRH'; 173 B←IFUMLH'; 175 B←DBuf; 250-253 MemBaseX←; 254-257 MemBX←; 265 Pd←Pointers;
300-337 MemBase←FF[3:7].
(HM 1249-1397; D1Lang 560-848; Midas Figs crib FIG 17 text lines 2848-2865 of the Figs txt.)
Rules: memory-section B sources (160-167, 175) are slow — no arithmetic ALU ops with them (HM 958-963, 2842).
With a memory reference in ASEL only FF 000-077 are available (HM 1044-1048).

---------------------------------------------------------------------------------------------------

## 15. Open questions (consolidated)
1. Pipe4 raw polarity mask: manual 150361B vs FIG 10/microcode-consistent 130361B; Quadword (bits 6:7) polarity unknown.
2. Config' raw polarity (assumed inverted), Pipe5 bit 2 "ProcTag" meaning.
3. Map size (16k vs 64k entries) and page size of the target machine; behaviour for VA bits outside the map/cache range and
   RP beyond installed storage.
4. LoadTestSyndrome source: DBuf (text) vs MapBuf (Table 4).
5. ReadMap: does RMap← leave Ref unchanged (assumed yes).
6. Id formats: exact sign-extension of α when Sign=1; which Id bits IFetch← substitutes for BR[24:31]; β extension.
7. ASRN ring order and initial value; whether ASRN skips 0/1 (stated: ring is SRNs 2..15).
8. RefType values for Flush←, DummyRef←, FlushStore.
9. Exact cycle-level hold behaviour for interacting busy conditions beyond the documented rules (Midas d1simmem*.bcpl has
   signal-level logic if needed).
10. VNV update in Flush← (old vs new Victim in NextV formula).
11. IFUTest bit 15 (junk wakeup disable) vs Table 20 which lists only bits 0:14; IFUReset loads IFUTest with 1.
12. Manual internal conflicts resolved above: IFUMLH/IFUMRH FF assignment (Table 11c swapped); FaultInfo' layout
    (Table 11c wrong); Fin/Fout naming in Fast IO chapter; storage module size in Table 1.
