#![no_std]
#![no_main]
#![feature(custom_test_frameworks)]
#![test_runner(test_runner)]
#![reexport_test_harness_main = "test_main"]

extern crate alloc;
use core::ops::DerefMut;
use core::panic::PanicInfo;
use habre::allocator::{ALLOCATOR, init_heap};
use habre::interrupt::without_interrupts;
use habre::page::{BITMAP_MEMORY_MANAGER, PHYS_MEM_OFFSET, fresh_page_table_copy};
use habre::pci::{DISK_MANAGER, DiskRequest, check_all_buses, init_prdt};
use habre::registers::cr3;
use habre::userspace::{Pid, init_syscalls, start_userspace};
use habre::{halt, init};
use habre::{interrupt, println};

#[cfg(test)]
use habre::test_runner;

use limine::BaseRevision;
use limine::request::MemoryMapRequest;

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
    #[cfg(test)]
    test_main();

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
    // init_prdt();
    check_all_buses();

    DISK_MANAGER
        .lock()
        .as_mut()
        .unwrap()
        .enqueue(DiskRequest {
            lba: 0,
            sector_count: 1,
            slave: false,
            pid: Pid(0),
        })
        .unwrap();

    DISK_MANAGER
        .lock()
        .as_mut()
        .unwrap()
        .enqueue(DiskRequest {
            lba: 0,
            sector_count: 1,
            slave: false,
            pid: Pid(0),
        })
        .unwrap();
    //
    // DISK_MANAGER
    //     .lock()
    //     .as_mut()
    //     .unwrap()
    //     .enqueue(DiskRequest {
    //         lba: 0,
    //         sector_count: 1,
    //         slave: false,
    //         pid: Pid(0),
    //     })
    //     .unwrap();
    start_userspace();
    interrupt::enable();
    halt();
    // println!("hi");
    // let mut a = 0;
    // loop {
    //     println!("{}", a);
    //     a += 1;
    //     TASK_QUEUE.lock().run_next();
    // }
    // exec_fn_in_userspace(userspace_prog_2 as *const () as u64);
    // println!("done");
    // halt()
}
