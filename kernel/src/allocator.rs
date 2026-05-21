use core::{
    alloc::{GlobalAlloc, Layout},
    ptr::{NonNull, null_mut},
};

use spin::Mutex;

use crate::{
    page::{BootInfoFrameAllocator, PageTableEntryFlags, map_page},
    println,
};
pub const HEAP_START: usize = 0x_4444_4444_0000;
pub const HEAP_SIZE: usize = 50 * 4096;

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

pub fn init_heap(frame_allocator: &mut BootInfoFrameAllocator, phys_mem_offset: u64) {
    for page_start in (HEAP_START..(HEAP_START + HEAP_SIZE)).step_by(4096) {
        let frame = frame_allocator.allocate_frame().unwrap();
        map_page(
            page_start as u64,
            frame,
            frame_allocator,
            phys_mem_offset,
            PageTableEntryFlags::PRESENT
                | PageTableEntryFlags::WRITABLE
                | PageTableEntryFlags::USER_ACCESSIBLE,
        );
    }
}

pub struct LinkNode {
    size: usize,
    next: Option<NonNull<LinkNode>>,
}

impl LinkNode {
    pub fn new() -> LinkNode {
        LinkNode {
            size: HEAP_SIZE,
            next: None,
        }
    }

    fn start(&self) -> usize {
        self as *const LinkNode as usize
    }

    fn end(&self) -> usize {
        self.start() + self.size
    }
}

struct Cursor {
    prev: NonNull<LinkNode>,
    curr: NonNull<LinkNode>,
}

impl Cursor {
    fn is_end(&mut self) -> bool {
        unsafe { self.curr.as_mut().next.is_none() }
    }
    fn next(mut self) -> Option<Cursor> {
        unsafe {
            self.curr.as_mut().next.map(|next| Cursor {
                prev: self.curr,
                curr: next,
            })
        }
    }
    fn previous(&self) -> &LinkNode {
        unsafe { self.prev.as_ref() }
    }
    fn current(&self) -> &LinkNode {
        unsafe { self.curr.as_ref() }
    }

    fn try_split(self, layout: Layout) -> Result<usize, Cursor> {
        let start_addr = self.current().start();
        let (size, align) = aligned_layout(layout);

        let payload_start = start_addr;
        let aligned_payload_start = payload_start.next_multiple_of(align);

        println!(
            "alignment : {:x} {} {}",
            payload_start,
            size_of::<LinkNode>(),
            align
        );
        let payload_end = aligned_payload_start + size;

        if self.current().end() < payload_end {
            return Err(self);
        }

        let front_padding_size = aligned_payload_start - payload_start;

        let rem_size = self.current().end() - payload_end;
        let Cursor { mut prev, mut curr } = self;
        if rem_size < size_of::<LinkNode>() {
            if front_padding_size >= size_of::<LinkNode>() {
                let front = payload_start as *mut LinkNode;
                unsafe {
                    front.write(LinkNode {
                        size: front_padding_size,
                        next: curr.as_mut().next.take(),
                    });
                    prev.as_mut().next = Some(NonNull::new_unchecked(front));
                }
            } else {
                unsafe {
                    prev.as_mut().next = curr.as_mut().next.take();
                }
            }
        } else {
            let new_node_ptr = payload_end as *mut LinkNode;
            unsafe {
                new_node_ptr.write(LinkNode {
                    size: rem_size,
                    next: curr.as_mut().next.take(),
                });

                if front_padding_size >= size_of::<LinkNode>() {
                    let front = payload_start as *mut LinkNode;
                    front.write(LinkNode {
                        size: front_padding_size,
                        next: Some(NonNull::new_unchecked(new_node_ptr)),
                    });
                    prev.as_mut().next = Some(NonNull::new_unchecked(front));
                } else {
                    prev.as_mut().next = Some(NonNull::new_unchecked(new_node_ptr));
                }
            }
        }
        Ok(aligned_payload_start)
    }

    fn insert(self, node: &mut LinkNode) -> Option<Cursor> {
        let node_start = node.start();
        let curr_start = self.current().start();

        if node_start < curr_start {
            let Cursor { mut prev, curr } = self;
            unsafe {
                if node.end() == curr.as_ref().start() {
                    node.size += curr.as_ref().size;
                    node.next = curr.as_ref().next;
                } else {
                    node.next = Some(curr);
                }

                if prev.as_ref().size > 0 && prev.as_ref().end() == node.start() {
                    prev.as_mut().size += node.size;
                    prev.as_mut().next = node.next;
                } else {
                    prev.as_mut().next = Some(NonNull::from_mut(node));
                }
            }
            return None;
        }

        if self.current().next.is_none() {
            let mut curr = self.curr;
            unsafe {
                if curr.as_ref().size > 0 && curr.as_ref().end() == node.start() {
                    curr.as_mut().size += node.size;
                } else {
                    node.next = None;
                    curr.as_mut().next = Some(NonNull::from_mut(node));
                }
            }
            return None;
        }

        Some(self)
    }
}

fn aligned_layout(layout: Layout) -> (usize, usize) {
    let layout = layout
        .align_to(align_of::<LinkNode>())
        .expect("Unabled to align");

    let size = layout
        .size()
        .max(size_of::<LinkNode>())
        .next_multiple_of(size_of::<LinkNode>());

    (size, layout.align())
}

pub struct FreeList {
    pub head: LinkNode,
}

impl FreeList {
    const fn new() -> FreeList {
        FreeList {
            head: LinkNode {
                size: 0,
                next: None,
            },
        }
    }
    fn cursor(&mut self) -> Option<Cursor> {
        if let Some(curr) = self.head.next {
            Some(Cursor {
                curr,
                prev: NonNull::new(&mut self.head)?,
            })
        } else {
            None
        }
    }
    pub fn init(&mut self) {
        let heap = HEAP_START as *mut LinkNode;

        unsafe {
            heap.write(LinkNode {
                next: None,
                size: HEAP_SIZE,
            });
        }
        self.head.next = unsafe { Some(NonNull::new_unchecked(heap)) };
    }
}

#[global_allocator]
pub static ALLOCATOR: Locked<FreeList> = Locked::new(FreeList::new());

unsafe impl Sync for Locked<FreeList> {}

unsafe impl GlobalAlloc for Locked<FreeList> {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        let mut guard = self.lock();

        let mut cursor = guard.cursor().unwrap();
        loop {
            match cursor.try_split(layout) {
                Ok(addr) => {
                    println!("{:x}", addr);
                    return addr as *mut u8;
                }
                Err(cursor_) => {
                    cursor = cursor_.next().unwrap();
                }
            }
        }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        let mut guard = self.lock();
        let node = ptr as *mut LinkNode;

        let (size, _) = aligned_layout(layout);
        let mut cursor = guard.cursor().unwrap();
        unsafe {
            node.write(LinkNode {
                size: size,
                next: None,
            });
            loop {
                match cursor.insert(&mut *node) {
                    Some(cursor_) => {
                        cursor = cursor_.next().unwrap();
                    }
                    None => {
                        break;
                    }
                }
            }
        }
    }
}
