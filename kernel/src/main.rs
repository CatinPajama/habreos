#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::GlobalAlloc;
use core::panic::PanicInfo;
use habre::allocator::{self, ALLOCATOR, HEAP_SIZE, HEAP_START, LinkNode, init_heap};
use habre::page::{
    BootInfoFrameAllocator, PageTableEntryFlags, PhysFrame, active_level_4_table, map_page,
    translate_addr,
};
use habre::println;
use habre::userspace::{exec_fn_in_userspace, init_syscalls, jmp_to_usermode, user_fn};
use habre::{halt, init};

#[cfg(test)]
use habre::test_runner;

use limine::BaseRevision;
use limine::request::{FramebufferRequest, MemoryMapRequest};

#[used]
#[unsafe(link_section = ".requests")]
static FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest::new();

#[used]
#[unsafe(link_section = ".requests")]
static BASE_REVISION: BaseRevision = BaseRevision::new();

#[used]
#[unsafe(link_section = ".requests")]
static MEMORY_MAP_REQUEST: MemoryMapRequest = MemoryMapRequest::new();

use limine::request::HhdmRequest;

#[used]
#[unsafe(link_section = ".requests")]
static HHDM_REQUEST: HhdmRequest = HhdmRequest::new();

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
unsafe extern "C" fn kmain() -> ! {
    init();
    init_syscalls();
    let fb_response = FRAMEBUFFER_REQUEST
        .get_response()
        .expect("no framebuffer from limine");

    habre::framebuffer::init(fb_response);
    let memory_map = MEMORY_MAP_REQUEST
        .get_response()
        .expect("no memory map from limine");
    println!("Welcome to habre");
    #[cfg(test)]
    test_main();

    let hhdm = HHDM_REQUEST.get_response().expect("no HHDM response");

    let phys_mem_offset = hhdm.offset();

    let mut boot_info_frame_allocator = unsafe { BootInfoFrameAllocator::init(memory_map) };

    init_heap(&mut boot_info_frame_allocator, phys_mem_offset);
    ALLOCATOR.lock().init();

    exec_fn_in_userspace(
        user_fn as u64,
        &mut boot_info_frame_allocator,
        phys_mem_offset,
    );

    halt()
}
