use core::{alloc::GlobalAlloc, ptr::null_mut};

use spin::Mutex;

use crate::{
    page::{BootInfoFrameAllocator, map_page},
    println,
};
pub const HEAP_START: usize = 0x_4444_4444_0000;
pub const HEAP_SIZE: usize = 2 * 1024;

#[global_allocator]
static ALLOCATOR: Dummy = Dummy(Mutex::new(HEAP_START));

pub struct Dummy(Mutex<usize>);

unsafe impl GlobalAlloc for Dummy {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        let mut guard = self.0.lock();
        let next = *guard;
        let start = next.next_multiple_of(layout.align());
        let end = start + layout.size();
        *guard = end;
        start as *mut u8
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        panic!("dealloc should never be called");
    }
}

pub fn init_heap(frame_allocator: &mut BootInfoFrameAllocator, phy_mem_offset: u64) {
    for page_start in (HEAP_START..(HEAP_START + HEAP_SIZE)).step_by(4096) {
        let frame = frame_allocator.allocate_frame().unwrap();
        println!("{} {:?}", page_start, frame);
        map_page(page_start as u64, frame, frame_allocator, phy_mem_offset);
    }
}
