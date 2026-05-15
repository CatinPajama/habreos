use core::{alloc::GlobalAlloc, ptr::null_mut};

use spin::Mutex;

use crate::{
    page::{BootInfoFrameAllocator, map_page},
    println,
};
pub const HEAP_START: usize = 0x_4444_4444_0000;
pub const HEAP_SIZE: usize = 2 * 1024;

// #[global_allocator]
// static ALLOCATOR: Dummy = Dummy(Mutex::new(HEAP_START));

pub struct Dummy(Mutex<usize>);

pub struct Locked<A> {
    inner: spin::Mutex<A>,
}

impl<A> Locked<A> {
    pub const fn new(inner: A) -> Self {
        Locked {
            inner: spin::Mutex::new(inner),
        }
    }

    pub fn lock(&self) -> spin::MutexGuard<A> {
        self.inner.lock()
    }
}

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

pub struct LinkNode {
    start: usize,
    size: usize,
    is_free: bool,
    next: Option<&'static mut LinkNode>,
}

impl LinkNode {
    pub fn new() -> LinkNode {
        LinkNode {
            start: HEAP_START,
            size: HEAP_SIZE,
            is_free: false,
            next: None,
        }
    }
    fn combine_with_next(&mut self) {
        if !self.is_free {
            return;
        }
        if let Some(next) = self.next.as_mut()
            && next.is_free
        {
            self.size += next.size;
            self.next = next.next.take();
        }
    }
}

pub struct FreeList {
    pub head: Option<&'static mut LinkNode>,
}

#[global_allocator]
pub static ALLOCATOR: Locked<FreeList> = Locked::new(FreeList { head: None });

pub fn heap_allocator_init(heap_start: usize, heap_size: usize) -> &'static mut LinkNode {
    unsafe {
        let ptr = heap_start as *mut LinkNode;
        ptr.write(LinkNode {
            start: heap_start,
            size: heap_size,
            is_free: true,
            next: None,
        });
        &mut *ptr
    }
}

fn start_of_free_space(node: &&'static mut LinkNode, align: usize) -> usize {
    let mut start_ = node.start + size_of::<LinkNode>();
    start_ = start_.next_multiple_of(align);
    println!("start is {}", start_);
    start_
    // start + size - 1 < node.start + node.size
}

unsafe impl GlobalAlloc for Locked<FreeList> {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        let mut guard = self.lock();
        let mut node = guard.head.as_mut().unwrap();

        while start_of_free_space(node, layout.align()) + layout.size() > node.start + node.size
            || !node.is_free
        {
            println!("{} {} {}", node.start, node.size, layout.size());
            node = node.next.as_mut().unwrap();
        }
        let org_size = node.size;
        let start = start_of_free_space(node, layout.align());
        node.size = start - node.start + layout.size();
        node.is_free = false;

        let end = node.start + node.size;
        let end_ptr = end as *mut LinkNode;

        unsafe {
            end_ptr.write(LinkNode {
                start: end,
                size: org_size - node.size,
                is_free: true,
                next: node.next.take(),
            })
        }
        // println!("addr: {}", node.start + size_of::<LinkNode>());
        node.next = unsafe { Some(&mut *end_ptr) };
        println!("start i got is {}", start);
        start as *mut u8
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        let mut guard = self.lock();
        let mut node = guard.head.as_mut().unwrap();

        while node.start != ptr as usize - size_of::<LinkNode>() - layout.align() {
            node.combine_with_next();
            node = node.next.as_mut().unwrap();
        }
        node.is_free = true;
        node.combine_with_next();
    }
}
