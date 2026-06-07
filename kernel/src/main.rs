#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;
use core::ops::DerefMut;
use core::panic::PanicInfo;
use habre::allocator::{ALLOCATOR, init_heap};
use habre::page::{BITMAP_MEMORY_MANAGER, PHYS_MEM_OFFSET};
use habre::println;
use habre::userspace::{Context, TASK_QUEUE, exec_fn_in_userspace, init_syscalls, start_userspace, userspace_prog_2};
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

    PHYS_MEM_OFFSET
        .set(hhdm.offset())
        .expect("PHYS MEM OFFSET HAS ALREADY BEEN SET!");

    BITMAP_MEMORY_MANAGER.lock().init(memory_map);
    init_heap(BITMAP_MEMORY_MANAGER.lock().deref_mut());
    ALLOCATOR.lock().init();

    start_userspace();
    loop {
        TASK_QUEUE.run_next(&Context::default());
    }
    // exec_fn_in_userspace(userspace_prog_2 as *const () as u64);
    // println!("done");
    halt()
}
