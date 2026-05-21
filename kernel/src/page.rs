use core::{
    fmt,
    marker::PhantomData,
    ops::{Index, IndexMut},
};

use bitflags::bitflags;
use limine::{memory_map, response::MemoryMapResponse};

use crate::{println, registers::cr3};
#[repr(align(4096))]
pub struct PageTable {
    entries: [PageTableEntry; 512],
}

impl PageTable {
    pub fn iter(&self) -> impl Iterator<Item = &PageTableEntry> {
        self.entries.iter()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut PageTableEntry> {
        self.entries.iter_mut()
    }
    pub fn zero(&mut self) {
        for entry in self.iter_mut() {
            entry.set_unused();
        }
    }
}
impl Index<usize> for PageTable {
    type Output = PageTableEntry;
    fn index(&self, index: usize) -> &Self::Output {
        self.entries.index(index)
    }
}

impl IndexMut<usize> for PageTable {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        self.entries.index_mut(index)
    }
}

#[repr(transparent)]
pub struct PageTableEntry(u64);

impl PageTableEntry {
    fn flags(&self) -> PageTableEntryFlags {
        PageTableEntryFlags::from_bits_truncate(self.0)
    }
    fn set_addr(&mut self, addr: u64, flag: PageTableEntryFlags) {
        self.0 = addr | flag.bits()
    }

    fn addr(&self) -> u64 {
        self.0 & 0x000F_FFFF_FFFF_F000
    }
    fn update(&mut self, flags: PageTableEntryFlags) {
        self.0 = self.addr() | flags.bits();
    }
    pub fn is_unused(&self) -> bool {
        !self.flags().contains(PageTableEntryFlags::PRESENT)
    }
    fn set_unused(&mut self) {
        self.0 = 0;
    }
}

impl fmt::Debug for PageTableEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_struct("PageTableEntry");
        f.field("flags", &self.flags());
        f.field("addr", &format_args!("{:#x}", &self.addr()));
        f.finish()
    }
}

bitflags! {
    #[derive(Debug,Clone, Copy)]
    pub struct PageTableEntryFlags: u64 {
        const PRESENT =         1;
        const WRITABLE =        1 << 1;
        const USER_ACCESSIBLE = 1 << 2;
        const WRITE_THROUGH =   1 << 3;
        const NO_CACHE =        1 << 4;
        const ACCESSED =        1 << 5;
        const DIRTY =           1 << 6;
        const HUGE_PAGE =       1 << 7;
        const GLOBAL =          1 << 8;
        const NO_EXECUTE =      1 << 63;
    }
}

pub unsafe fn active_level_4_table(phys_mem_offset: u64) -> &'static mut PageTable {
    let (page_table_addr, _) = cr3::read();
    unsafe { addr_to_page_table(page_table_addr, phys_mem_offset) }
}

unsafe fn addr_to_page_table(phys_addr: u64, phys_mem_offset: u64) -> &'static mut PageTable {
    let virt_addr = phys_mem_offset + phys_addr;
    unsafe { &mut *(virt_addr as *mut PageTable) as &mut PageTable }
}

fn get_page_indices(virt_addr: u64) -> impl Iterator<Item = u64> {
    const MASK: u64 = 0x1ff;

    (0..4)
        .rev()
        .map(move |i| (virt_addr >> (12 + i * 9)) & MASK)
}

pub fn translate_addr(virt_addr: u64, phys_mem_offset: u64) -> Option<u64> {
    let offset = virt_addr & 0xFFF;

    let (mut addr, _) = cr3::read();

    for (level, idx) in get_page_indices(virt_addr).enumerate() {
        let page_table = unsafe { addr_to_page_table(addr, phys_mem_offset) };
        let entry = &page_table[idx as usize];
        if entry.is_unused() {
            return None;
        }
        if entry.flags().contains(PageTableEntryFlags::HUGE_PAGE) {
            return match level {
                1 => {
                    let huge_offset = virt_addr & 0x3FFF_FFFF;
                    Some(entry.addr() + huge_offset)
                }
                2 => {
                    let huge_offset = virt_addr & 0x001F_FFFF;
                    Some(entry.addr() + huge_offset)
                }
                _ => None,
            };
        }

        addr = entry.addr()
    }

    Some(addr + offset)
}

pub struct BootInfoFrameAllocator {
    memory_map: &'static MemoryMapResponse,
    next: usize,
}

enum PageSize {
    Size4KiB,
}

#[repr(C)]
#[derive(Debug)]
pub struct PhysFrame {
    start_address: u64,
}

impl PhysFrame {
    pub fn new(start_address: u64) -> PhysFrame {
        PhysFrame { start_address }
    }
}

impl BootInfoFrameAllocator {
    pub unsafe fn init(memory_map: &'static MemoryMapResponse) -> Self {
        BootInfoFrameAllocator {
            memory_map,
            next: 0,
        }
    }

    fn usable_frames(&self) -> impl Iterator<Item = PhysFrame> {
        self.memory_map
            .entries()
            .iter()
            .filter(|r| r.entry_type == memory_map::EntryType::USABLE)
            .flat_map(|r| (r.base..r.base + r.length).step_by(4096))
            .map(|f| PhysFrame { start_address: f })
    }
    pub fn allocate_frame(&mut self) -> Option<PhysFrame> {
        let frame = self.usable_frames().nth(self.next);
        self.next += 1;
        frame
    }
}

pub fn map_page(
    page: u64,
    frame: PhysFrame,
    boot_info_frame_allocator: &mut BootInfoFrameAllocator,
    phys_mem_offset: u64,
    flags: PageTableEntryFlags,
) {
    let mut page_table = unsafe { active_level_4_table(phys_mem_offset) };
    let indices = get_page_indices(page);
    for (i, page_idx) in indices.enumerate() {
        let entry = &mut page_table[page_idx as usize];
        if i == 3 {
            if !entry.is_unused() {
                panic!("Cannot map to used frame");
            }
            entry.set_addr(frame.start_address, flags);
        } else {
            if entry.is_unused() {
                let new_frame = boot_info_frame_allocator.allocate_frame().unwrap();
                entry.set_addr(
                    new_frame.start_address,
                    PageTableEntryFlags::PRESENT
                        | PageTableEntryFlags::WRITABLE
                        | PageTableEntryFlags::USER_ACCESSIBLE,
                );
                let virt_addr_frame = new_frame.start_address + phys_mem_offset;
                let table = unsafe { &mut *(virt_addr_frame as *mut PageTable) as &mut PageTable };
                table.zero();
            } else if entry.flags().contains(PageTableEntryFlags::HUGE_PAGE) {
                panic!("Doesn't support huge page");
            }

            page_table = unsafe { addr_to_page_table(entry.addr(), phys_mem_offset) };
        }
    }
    unsafe {
        core::arch::asm!("invlpg [{}]", in(reg) page);
    }
}
