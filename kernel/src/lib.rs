#![no_std]
#![cfg_attr(test, no_main)]
#![feature(custom_test_frameworks)]
#![feature(linked_list_retain)]
#![feature(naked_functions_rustic_abi)]
#![feature(abi_x86_interrupt)]
#![test_runner(crate::test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;
use crate::port::Port;
use core::{arch::asm, panic::PanicInfo};
pub mod allocator;
pub mod block;
pub mod gdt;
pub mod gpt;
pub mod interrupt;
pub mod irq_mutex;
pub mod keyboard;
pub mod page;
pub mod pic;
mod port;
pub mod registers;
mod serial;
pub mod userspace;
// pub mod vga_buffer;
pub mod framebuffer;
pub mod fs;
pub mod pci;

use crate::{gdt::GDT, interrupt::IDT, pic::PIC};

pub trait Testable {
    fn run(&self) -> ();
}

impl<T> Testable for T
where
    T: Fn(),
{
    fn run(&self) {
        serial_print!("{}...\t", core::any::type_name::<T>());
        self();
        serial_println!("[ok]");
    }
}

#[cfg(test)]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    serial_println!("[failed]\n");
    serial_println!("Error: {}\n", info);
    exit_qemu(QemuExitCode::Failed);
    loop {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum QemuExitCode {
    Success = 0x10,
    Failed = 0x11,
}

pub fn exit_qemu(exit_code: QemuExitCode) {
    let mut port = Port::<u32>::new(0xf4);
    port.write(exit_code as u32);
}

pub fn test_runner(tests: &[&dyn Testable]) {
    serial_println!("Running {} tests", tests.len());
    for test in tests {
        test.run();
    }
    exit_qemu(QemuExitCode::Success);
}

pub fn test_panic_handler(info: &PanicInfo) -> ! {
    serial_println!("[failed]\n");
    serial_println!("Error: {}\n", info);
    exit_qemu(QemuExitCode::Failed);
    halt();
}

pub fn init() {
    GDT.init();
    IDT.init();
    PIC.lock().init(0x20, 0x28);
    // interrupt::enable();
}

pub fn halt() -> ! {
    loop {
        unsafe {
            asm!("hlt");
        }
    }
}

#[cfg(test)]
#[unsafe(no_mangle)]
pub extern "C" fn kmain() -> ! {
    init();
    test_main();
    halt();
}
