# Full-Stack

[Open the IDE](https://lpc4.github.io/Full-Stack/ide/) ·
[Read the Guide](https://lpc4.github.io/Full-Stack/guide/) ·
[Build locally](#getting-started) · [License](#license)

Follow a line of HLL from source code to a running RISC-V machine. The IDE lets you
inspect each compiler stage, step through instructions and watch registers change.
The compiler, assembler, linker and virtual machine run locally, even in the browser.

```
HLL source -> typed IR -> RISC-V assembly -> ELF object -> executable -> RV64 VM
```

## Try a first program

1. [Open the sum lesson](https://lpc4.github.io/Full-Stack/ide/?file=programs%2Flessons%2F01_sum%2Fsum.s).
   The loop adds the numbers from 1 through 10.
2. Click **debug**, then **CPU**. Click **clear** under Breakpoints and click the
   gutter beside `j done` on line 14 to set a breakpoint there.
3. Use **step** to watch `t0` accumulate the sum, or press the play button to reach
   `done`. Look for `37` in the last two hex digits of `t0`. That's 55 in decimal.
   The last jump loops there so you can inspect the machine. Stop when you're finished.

![Debugger paused at done with the sum 0x37 in register t0](assets/readme/debugger.png)

Next, [open the HLL example](https://lpc4.github.io/Full-Stack/ide/?file=programs%2Flessons%2F08_hll%2Fcompiler_pipeline.hll)
and build it to see how `return 1 + 1` becomes RISC-V assembly.


## Highlights

- **A self-hosting toolchain inside the VM.** Boot the kernel, drop into the shell, write
  an `.hll` or `.s` file in the in-VM editor, compile it with `cc`, assemble it with `as`,
  link it with `ld`, and `run` the result, all without leaving the guest. The compiler (`/bin/cc`),
  assembler (`/bin/as`), and linker (`/bin/ld`) are themselves HLL programs compiled by
  this toolchain and executed as user processes.
- **A real interactive OS.** An S-mode kernel with Sv39 paging, per-process address
  spaces, a round-robin preemptive scheduler, an inode read-write filesystem, and a
  shell with pipes, redirection, background jobs, and file management. Foreground
  programs return to the prompt on exit and can be interrupted with Ctrl-C.
- **A complete front-to-back compiler.** Lexer, parser, semantic analysis, typed SSA
  IR, register allocation + slot coloring, RV64IMAFD code generation with an optional
  peephole pass, an assembler, and an object linker that emits ELF-64 with relocations.
- **A cycle-stepped VM with real I/O.** A 5-stage pipelined RV64IMAFD core driving a
  UART console, a keyboard event device, and a 320x240 framebuffer, enough to run a
  spinning cube you steer with WASD, a live Mandelbrot renderer, and Conway's Game of Life.
- **An IDE around the whole thing.** Workspace explorer, editor with live diagnostics,
  quick open and project search, a machine dock with console and framebuffer, a
  stepping debugger, OS-level inspectors, and an opt-in time-travel scrubber.
- **A Guide beside the IDE.** Clean lesson routes teach the system from
  assembly upward, with runnable examples and source links.


## What you can do in the booted OS

Boot the kernel target (the IDE's machine dock, or `fsc run kernel.elf`) and you land
at a shell prompt running as pid 1:

```
$ ls
/bin
/home
$ cd home/src
$ edit hello.hll        ; line editor: append, insert, substitute, delete, write
$ cc hello.hll hello.s  ; compile HLL -> assembly, inside the VM
$ as hello.s hello.o    ; assemble -> a relocatable object
$ as stdlib.s stdlib.o  ; assemble the tiny stdlib it links against
$ ld stdlib.o hello.o hello  ; link the objects -> a runnable ELF
$ run hello             ; exec it as a child process; the shell reaps it
HLL0
Y
[exit 36]
$ as array.s array.elf  ; as can also wrap a standalone .s straight into a runnable ELF
$ run array.elf
[exit 42]
$ cube                  ; spinning wireframe cube in the framebuffer tab (WASD to rotate)
$ mandelbrot            ; Mandelbrot set rendered to the framebuffer
$ life                  ; Conway's Game of Life on a toroidal grid
```

The shell, editor (`edit`), compiler (`cc`), assembler (`as`), and linker (`ld`) are
ordinary HLL programs in `programs/user/`, compiled by this pipeline and
installed into the filesystem image. Nothing about them is privileged, they reach the
kernel only through `ecall`.


## The IDE

`cargo run --release` (or the [hosted web build](https://lpc4.github.io/Full-Stack/ide/))
opens a small IDE built with egui:

- **Workspaces.** The explorer shows a real folder on disk. Bundled presets open a
  demo workspace of example programs or the guided assembly lessons; run
  configurations are discovered from the workspace and shown in the run panel.
- **Editor.** Syntax highlighting, editor tabs, quick open, project-wide search, and
  live as-you-type diagnostics rendered inline with click-to-jump from a problems pane.
- **Machine dock.** Boots the built program, shows the UART console and framebuffer
  side by side, and forwards your keyboard to the guest (text to the UART, key events
  to the keyboard device when the framebuffer tab is focused).
- **Debugger.** A pinned debug tab steps the live machine by cycle, instruction, or
  source line, with breakpoints, run-to-line, a call stack pane, and views of the
  pipeline, registers, caches, and disassembly.
- **Inspectors.** Tokens, AST, IR, assembly, CFG, memory map, and ELF layout for every
  build, plus OS-level panels: a process inspector with per-process stack view, a live
  syscall trace, and a filesystem tree with file preview.
- **Time travel.** An opt-in scrubber snapshots the VM as it runs and lets you drag
  execution back through history.


## The language

HLL is a small systems language built around explicit, predictable memory access:

- `T*` is a pointer and is never implicitly dereferenced; use `@ptr` to read or write
  through it, and `&var` to take an address.
- Structs, enums, fixed arrays, slices and ranges, and inline aggregate returns via
  multiple-return-value structs.
- Struct literals use `.field = value` (a leading `:` introduces a type, never a value),
  with omitted fields zero-filled and contextual inference of the struct type.
- `enum`/`match` with exhaustiveness checking and literal patterns, and a `?` operator
  for error propagation.
- Generics with monomorphization, `interface` bounds on type parameters, and dynamic
  interface values for runtime polymorphism.
- Methods and associated constants/types via `impl` blocks, plus non-capturing lambdas
  and function pointers.
- Destructuring bindings and buffer-based string interpolation
  (`fmt := import("format")`, then `fmt.format_into(buf[..], "user={name}")`),
  extensible through a `Format` interface.
- `defer` for deterministic cleanup, and `new` / `free` for manual memory management.
- Compile-time evaluation of pure functions, loops, and recursion, plus compile-time
  layout reflection over types.
- `asm { }` blocks for inline RISC-V assembly, and C interop through `external`
  declarations.
- `assert`, `panic`, and `print` built in, and a small standard library shared between
  hosted and kernel targets: heap allocators, `Vec`, owned strings, arena and pool
  allocators, and text formatting.

The language (HLL v2) is considered feature-complete. The full grammar and semantics are in the [language specification](crates/hll-to-ir/_LANG_SPECIFICATIONS.md).


## Architecture

```
HLL Source
  -> Lexer / Parser        tokens, AST
  -> Semantic Analysis     type checking, diagnostics
  -> IR Compiler           typed SSA IR
  -> RISC-V Emitter        register allocation, slot coloring, RV64IMAFD assembly
  -> Assembler             per-file .o objects (.text/.data/.rodata/.bss + symbols)
  -> Object Linker         symbol resolution + relocation -> ELF-64
  -> Virtual Machine       5-stage pipelined CPU
```

- **Per-file compilation.** Each HLL source (stdlib modules and user code alike)
  compiles to its own `.o` and is linked with full relocation, exactly like a real
  toolchain. No source concatenation happens before assembly.
- **The VM.** A 5-stage in-order pipeline (IF/ID/EX/MEM/WB) with data forwarding,
  load-use hazard detection, and 2-bit branch prediction over a three-level write-back
  cache hierarchy with configurable latencies, plus an Sv39 MMU, M/S/U privilege
  modes, CLINT/PLIC interrupt controllers, an NS16550A UART, a keyboard event device,
  and a linear framebuffer.
- **The OS runtime.** M-mode boot firmware (PMP, delegation, trap handlers), an S-mode
  paging kernel with a round-robin scheduler, an inode-based read-write filesystem,
  and the userspace shell and toolchain.
- **Three target modes.** *Hosted* (Linux RV64 syscall ABI), *freestanding*
  (bare-metal, no OS dependencies), and *kernel* (the full OS above).
- **Optional optimization.** IR-level constant folding and dead-code elimination, and
  a peephole pass over the emitted assembly.

See the [specifications](#documentation) for the full detail of each stage.


## Getting started

Install Rust with [rustup](https://rustup.rs/) and run these commands from the repository
root. The checked-in `rust-toolchain` selects Rust 1.92.0 and the WebAssembly target.

```sh
# Native desktop IDE (egui)
cargo run --release

# CLI without desktop dependencies
cargo run --release --no-default-features --bin fsc -- help

# Run all workspace tests, including the slower kernel tests
cargo test --workspace

# Browser IDE
cargo install --locked --version 0.21.14 trunk
trunk serve            # dev server with hot-reload at /ide/
trunk build --release  # static bundle in dist/ide/
```

For the [Guide preview](guide/README.md), run `cargo install --locked --version 0.15.0 wasm-pack`
and then `cargo run -p full_stack_guide -- serve --root guide`. Open
[localhost:8000/guide/](http://localhost:8000/guide/). Runnable examples need HTTP.


## CLI (`fsc`)

```sh
cargo build --release --bin fsc

fsc hll-to-ir  program.hll -o program.ir          # compile to IR
fsc hll-to-asm program.hll -o program.s           # compile to assembly
fsc hll-to-asm program.hll --emit-o -o program.o  # compile to relocatable object
fsc link       main.hll utils.hll -o program.elf  # compile and link multiple sources
fsc run        program.hll                        # compile and run on the VM
fsc run        program.s                          # load raw assembly text
fsc run        kernel.elf                         # load a pre-linked ELF
fsc fmt                                           # format every .hll and .s file here
```


## Repository layout

| Path | Contents |
|------|----------|
| `src/` | The IDE: editor, machine dock, debugger, inspectors, pipeline, sessions |
| `crates/hll-to-ir/` | Lexer, parser, semantic analysis, IR compiler, stdlib bundles |
| `crates/hll-ir/` | Shared typed IR, operand traversal, and structural verification |
| `crates/ir-to-asm/` | IR to RISC-V assembly: register allocation, slot coloring, peephole |
| `crates/asm-to-binary/` | Assembler, linker, ELF output (executables and relocatable objects) |
| `crates/riscv-model/` | Shared RISC-V register definitions and instruction encodings |
| `crates/virtual-machine/` | VM: 5-stage CPU pipeline, caches, MMU, devices, bus |
| `crates/os-runtime/` | Boot firmware, kernel sources, and standard library |
| `crates/fs-utils/` | Shared `.build` manifest parser |
| `crates/fs-utils/source-fmt/` | Formatter for HLL and assembly sources (`cargo fmt-hll`) |
| `crates/fs-utils/syntax-highlight/` | Syntax highlighting shared by the IDE and the Guide |
| `programs/user/` | Boot-FS userspace tools, demos, samples, and fixtures |
| `programs/example/` | Host-compiled example HLL programs, one folder per program |
| `programs/lessons/` | Guided RISC-V assembly lessons, one folder per lesson |
| `programs/test/` | Golden compiler fixtures and integration HLL inputs |
| `benches/` | Reproducible compiler and VM benchmark suite, analysis, and figures |
| `tests/` | Rust integration tests (VM execution, compiler suite, kernel boots) |
| `guide/` | Full-Stack Guide generator, authored lesson, figures, theme, and WASM sandbox |


## Documentation

Each crate has a specification covering its design and contract.

| Area | Document |
|------|----------|
| HLL language | [`_LANG_SPECIFICATIONS.md`](crates/hll-to-ir/_LANG_SPECIFICATIONS.md) |
| IR design | [`_IR_SPECIFICATIONS.md`](crates/ir-to-asm/_IR_SPECIFICATIONS.md) |
| RISC-V backend | [`_RISCV_SPECIFICATIONS.md`](crates/asm-to-binary/_RISCV_SPECIFICATIONS.md) |
| VM and CPU | [`_VM_SPECIFICATION.md`](crates/virtual-machine/_VM_SPECIFICATION.md) |
| OS and kernel runtime | [`_OS_SPECIFICATION.md`](crates/os-runtime/_OS_SPECIFICATION.md) |

The [Guide](https://lpc4.github.io/Full-Stack/guide/) connects these stages through
runnable lessons. For example, [Functions](https://lpc4.github.io/Full-Stack/guide/cpus-and-assembly/functions/)
shows where execution resumes after a call.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="guide/figures/function_call_and_return.dark.svg">
  <img src="guide/figures/function_call_and_return.svg" width="540" alt="The first call to max saves the next instruction in ra and returns there with 12 in a0.">
</picture>


## Testing

```sh
cargo test --workspace --lib
cargo test --workspace
cargo test -- --nocapture   # show UART output
```

The suite spans unit tests, golden IR/assembly snapshots in `programs/test/`, VM
execution tests that compile HLL and assert on UART output, and kernel integration
tests that boot the shell, assemble and run a program in the guest, and verify a clean
exit.

## License

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE),
at your option.
