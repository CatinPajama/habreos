#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;
use core::ops::DerefMut;
use core::panic::PanicInfo;
use habre::allocator::{ALLOCATOR, init_heap};
use habre::block::BlockDevice;
use habre::fs::test_iterator;
use habre::page::{BITMAP_MEMORY_MANAGER, PHYS_MEM_OFFSET, fresh_page_table_copy};
use habre::pci::{AtaDisk, check_all_buses};
use habre::registers::cr3;
use habre::userspace::{init_syscalls, start_userspace};
use habre::{gpt, halt, init};
use habre::{interrupt, println};

#[cfg(test)]
use habre::test_runner;

use limine::BaseRevision;
use limine::request::{ExecutableCmdlineRequest, MemoryMapRequest};

#[used]
#[unsafe(link_section = ".requests")]
static CMD: ExecutableCmdlineRequest = ExecutableCmdlineRequest::new();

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

    let memory_map = MEMORY_MAP_REQUEST
        .get_response()
        .expect("no memory map from limine");
    println!("Welcome to habre");

    let hhdm = HHDM_REQUEST.get_response().expect("no HHDM response");

    PHYS_MEM_OFFSET.call_once(|| hhdm.offset());

    BITMAP_MEMORY_MANAGER.lock().init(memory_map);

    let custom_page_table_frame = fresh_page_table_copy();

    {
        cr3::write(
            custom_page_table_frame.start_address.0,
            cr3::Cr3Flags::empty(),
        );
    }

    init_heap(BITMAP_MEMORY_MANAGER.lock().deref_mut());
    ALLOCATOR.lock().init();
    check_all_buses();

    test_iterator();
    start_userspace();
    interrupt::enable();
    halt();
}
