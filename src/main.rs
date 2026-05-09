#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

use core::{arch::asm, panic::PanicInfo};
use habre::interrupt;
use habre::{gdt::GDT, interrupt::IDT, pic::PIC, println, test_panic_handler, test_runner};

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
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    IDT.lock().init();
    GDT.lock().init();
    PIC.lock().init(0x20, 0x28);
    interrupt::enable();
    println!("Welcome to Habre");
    #[cfg(test)]
    test_main();

    // fn stack_overflow() {
    //     stack_overflow(); // for each recursion, the return address is pushed
    // }
    //
    // // trigger a stack overflow
    // stack_overflow();
    loop {}
}
