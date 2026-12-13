# Xerox 1132 (Dorado, D1): software that runs, and how it was set up

This page lists the Dorado software Dunnock has been tested with. The
emulator was written from the Dorado Hardware Manual and PARC's microcode
sources (AEmu, DMesa, Bootstrap/Initial, TriDisk); alanswx/xerox-dorado is
used only to cross-check behaviour.

## The machine

- Processor, control store (4K words), 16 tasks, ALU/ALUFM, shifter,
  stack, IFU and memory system (map, cache, pipe, base registers) at the
  64 ns cycle.
- Display controller (DispY, and DispM when `dorado.dispm` is set) with the
  terminal back channel for keyboard, mouse and keyset.
- Trident disk controller (T-80 and T-300 drives).
- 3 Mb Ethernet with the same emulated Pup boot, name and file server the
  Dolphin uses.

The microcode is loaded straight into the control store at power-on (the
real machine's baseboard and Initial do this over the Ethernet or from the
disk). Choose it in the machine settings (`dorado.microcode`):
`AltoMesaDorado.eb` (Alto emulator with Alto Mesa) or `CedarDorado.eb`.

An Alto pack (`.dsk` or `.bfs` CopyDisk dump) mounted as the hard disk is
copied once into a T-300 image beside it (`<name>.dorado`), into Alto
partition 19, the partition AEmu boots from by default. The mapping from
Diablo addresses to Trident sectors is AltoDiabloDisk.mc's.

## Results

| Software | Result |
| --- | --- |
| Alto OS 20/16, Alto Executive 12 (Mesa 6 basic disk), AltoMesaDorado microcode | Boots from the Trident to the Executive; `?` lists files. |
| Bravo 7.6 | Starts, inserts text, quits back to the Executive. |
| Alto Ethernet boot (no disk) | AEmu falls back to the Ethernet and boots boot file 0, DMT, which runs its memory test and bouncing logo and broadcasts its status. |
| Alto Mesa 6 (Mesa Compiler 6.1) | `compiler charIOPack` compiles (660 tokens, 390 code bytes) and returns to the Executive; `type compiler.log` shows the log. |

![Alto Executive on the Dorado](img/img-d1-alto-exec.png)

![Bravo on the Dorado](img/img-d1-bravo.png)

![The Mesa compiler's log on the Dorado](img/img-d1-mesa-compiler.png)

## Headless sessions

```
cargo test --release --lib --no-run
B=target/release/deps/dunnock-<hash>
D1CTL=<dir> D1DISK=Mesa6.bfs $B --ignored dorado_session --nocapture
```

Commands are appended to `<dir>/cmd` (`type TEXT`, `key NAME down|up`,
`mouse DX DY`, `click l|m|r`, `shot FILE.png`, `save`, `quit`, and the
debugging commands `pc`, `hist N`, `until PC RING`, `va ADDR`, `br N OFF`,
`dev`). `D1MC` picks the microcode, `D1BOOTDIR` the boot server's
directory, `D0FTPDIR` the file server's.

## Cross-check against alanswx/xerox-dorado

The processor, memory and IFU were compared, area by area, with the
reference emulator's behaviour and the primary sources. Fixed from that
review: branch condition FF 067 tests Overflow' (D1Lang `~OVERFLOW'`, as 062
tests Carry'), which every signed Mesa jump uses; a BrkIns opcode is
consumed only when the IFU actually dispatches it, not on a NotReady trap;
BDispatch and BigBDispatch load Link from B (HM 1893-1895). Where the two
disagree and the Hardware Manual sides with Dunnock (StkError holds, FF
A-source ORed onto the shifter output, FF 266 reading the adjusted StkP),
Dunnock's behaviour was kept.
