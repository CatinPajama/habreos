# habre

A minimal x86_64 OS kernel written in Rust, booted with Limine.

## Status

- Limine boot protocol (framebuffer, memory map, HHDM)
- 4-level paging + bitmap frame allocator
- Free-list heap allocator
- GDT / IDT, PIC, PS/2 keyboard, serial
- Round-robin scheduler with userspace tasks (fib, prime) via `syscall`

## Setup

```sh
rustup toolchain install nightly --target x86_64-unknown-none
# apt install qemu-system-x86 xorriso
make run        # build ISO + boot in QEMU
make debug      # boot with GDB stub (-s -S)
make test       # unit tests + QEMU run
make clean
```
