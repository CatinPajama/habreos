# habre

A minimal x86_64 OS kernel written in Rust, booted with Limine.

[![Run with QEMU VM](https://github.com/CatinPajama/habreos/actions/workflows/qemu.yml/badge.svg)](https://github.com/CatinPajama/habreos/actions/workflows/qemu.yml)

![habre booting in QEMU](https://github.com/CatinPajama/habreos/raw/recordings/habre.gif)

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

## Run with QEMU VM

The [Run with QEMU VM](.github/workflows/qemu.yml) workflow builds the ISO, boots
it in QEMU on GitHub Actions and records the screen, using
[etchdroid/qemu-kvm-action](https://github.com/etchdroid/qemu-kvm-action).
It fails if the screen freezes, which usually means a hang or a panic.

It runs on pull requests and on pushes to `main`, or by hand from the Actions tab.
Each run has a `recording` artifact (MP4 and GIF), and runs on `main` also update
the GIF above.
