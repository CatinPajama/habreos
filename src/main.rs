#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;
use alloc::boxed::Box;
use alloc::vec;
use bootloader::BootInfo;
use core::panic::PanicInfo;
use habre::allocator::init_heap;
use habre::page::{
    BootInfoFrameAllocator, PhysFrame, active_level_4_table, map_page, translate_addr,
};
use habre::println;
use habre::{halt, init};

#[cfg(test)]
use habre::test_runner;

#[cfg(not(test))]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{}", info);
    loop {}
}

#[cfg(test)]
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    use habre::test_panic_handler;

    test_panic_handler(&info);
}

#[unsafe(no_mangle)]
pub extern "C" fn _start(boot_info: &'static BootInfo) -> ! {
    init();
    // println!("Welcome to Habre");
    #[cfg(test)]
    test_main();
    let phys_mem_offset = boot_info.physical_memory_offset;
    println!("{}", phys_mem_offset);
    let mut boot_info_frame_allocator =
        unsafe { BootInfoFrameAllocator::init(&boot_info.memory_map) };
    init_heap(&mut boot_info_frame_allocator, phys_mem_offset);

    let a = vec![1, 2, 3, 4, 5];
    for i in a.iter() {
        println!("{}", i);
    }
    /*
    map_page(
        0,
        PhysFrame::new(0xb8000),
        &mut boot_info_frame_allocator,
        phys_mem_offset,
    );
    let l4_table = unsafe { active_level_4_table(phys_mem_offset) };
    for (i, entry) in l4_table.iter().enumerate() {
        if !entry.is_unused() {
            println!("L4 Entry {}: {:?}", i, entry);
        }
    }

    let page_ptr: *mut u64 = core::ptr::null_mut::<u64>();
    unsafe { page_ptr.offset(400).write_volatile(0x_f021_f077_f065_f04e) };
    */

    halt();
}
