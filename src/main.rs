#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

use core::{arch::asm, panic::PanicInfo};
use habre::{gdt::GDT, interrupt::IDT, pic::PIC, println, test_panic_handler, test_runner};
use habre::{halt, init, interrupt};

#[cfg(not(test))]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{}", info);
    loop {}
}

#[cfg(test)]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    test_panic_handler(&info);
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    init();
    println!("Welcome to Habre");
    #[cfg(test)]
    test_main();
    halt();
}
