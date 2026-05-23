use core::{
    cell::UnsafeCell,
    fmt,
    marker::PhantomData,
    ops::{Add, Index, IndexMut},
};

use bitflags::bitflags;
use limine::{memory_map, response::MemoryMapResponse};

use crate::registers::cr3;

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct PageTableEntry(u64);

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

impl PageTableEntry {
    fn flags(&self) -> PageTableEntryFlags {
        PageTableEntryFlags::from_bits_truncate(self.0)
    }
    fn set_addr(&mut self, addr: u64, flag: PageTableEntryFlags) {
        self.0 = addr | flag.bits()
    }

    fn addr(&self) -> PhysAddr {
        PhysAddr(self.0 & 0x000F_FFFF_FFFF_F000)
    }
    fn update(&mut self, flags: PageTableEntryFlags) {
        self.0 = self.addr().0 | flags.bits();
    }
    pub fn is_unused(&self) -> bool {
        !self.flags().contains(PageTableEntryFlags::PRESENT)
    }
    fn set_unused(&mut self) {
        self.0 = 0;
    }
    fn create_new_table<'a>(
        &mut self,
        boot_info_frame_allocator: &mut BootInfoFrameAllocator,
    ) -> &'a mut PageTable {
        assert!(self.is_unused());
        let new_frame = boot_info_frame_allocator.allocate_frame().unwrap();
        self.set_addr(
            new_frame.start_address,
            PageTableEntryFlags::PRESENT
                | PageTableEntryFlags::WRITABLE
                | PageTableEntryFlags::USER_ACCESSIBLE,
        );

        let table = PageTable::from_phys_addr(PhysAddr(new_frame.start_address));
        table.zero();
        table
    }
}

impl AsMut<PageTable> for PageTableEntry {
    fn as_mut(&mut self) -> &mut PageTable {
        let addr = self.addr().0 + PHYS_MEM_OFFSET.get();
        unsafe { &mut *(addr as *mut PageTable) }
    }
}

pub struct PageTable {
    entries: [PageTableEntry; 512],
}

impl PageTable {
    pub fn from_phys_addr<'a>(addr: PhysAddr) -> &'a mut PageTable {
        let virt_addr = PHYS_MEM_OFFSET.get() + addr.0;
        unsafe { &mut *(virt_addr as *mut PageTable) as &mut PageTable }
    }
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

impl fmt::Debug for PageTableEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_struct("PageTableEntry");
        f.field("flags", &self.flags());
        f.field("addr", &format_args!("{:#x}", &self.addr()));
        f.finish()
    }
}

pub trait PageSize {
    const SIZE: usize;
    const OFFSET_MASK: u64;
}

pub struct PageSize4KB;

impl PageSize for PageSize4KB {
    const SIZE: usize = 4096;
    const OFFSET_MASK: u64 = 0xFFF;
}

pub struct PageSize2MB;

impl PageSize for PageSize2MB {
    const SIZE: usize = 1024 * 1024 * 2;
    const OFFSET_MASK: u64 = 0x001F_FFFF;
}

pub struct PageSize1GB;

impl PageSize for PageSize1GB {
    const SIZE: usize = 1024 * 1024 * 1024;
    const OFFSET_MASK: u64 = 0x3FFF_FFFF;
}

pub struct Page<Size = PageSize4KB> {
    addr: VirtAddr,
    _size: PhantomData<Size>,
}

impl<T: PageSize> Page<T> {
    pub fn new(addr: VirtAddr) -> Page<T> {
        Page {
            addr,
            _size: PhantomData::<T>,
        }
    }
}

pub struct SafeOnceCell<T>(UnsafeCell<Option<T>>);

unsafe impl<T> Sync for SafeOnceCell<T> {}

impl<T> SafeOnceCell<T> {
    const fn new() -> SafeOnceCell<T> {
        SafeOnceCell(UnsafeCell::new(None))
    }
    pub fn set(&self, value: T) -> Result<(), &T> {
        if let Some(old) = self.try_get() {
            return Err(old);
        }
        let slot = unsafe { &mut *self.0.get() };
        let _ = slot.insert(value);
        Ok(())
    }

    pub fn try_get(&self) -> Option<&T> {
        unsafe { &*self.0.get() }.as_ref()
    }

    pub fn get(&self) -> &T {
        self.try_get().expect("Cannot Read Uninitialized Data")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VirtAddr(pub u64);

impl fmt::LowerHex for VirtAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug)]
pub struct PhysAddr(pub u64);

impl fmt::LowerHex for PhysAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Add<u64> for PhysAddr {
    type Output = PhysAddr;
    fn add(self, rhs: u64) -> Self::Output {
        PhysAddr(self.0 + rhs)
    }
}

pub fn get_page_table_indices(addr: VirtAddr) -> [usize; 4] {
    let v = addr.0;
    [
        ((v >> 39) & 0x1FF) as usize, // L4
        ((v >> 30) & 0x1FF) as usize, // L3
        ((v >> 21) & 0x1FF) as usize, // L2
        ((v >> 12) & 0x1FF) as usize, // L1
    ]
}

pub static PHYS_MEM_OFFSET: SafeOnceCell<u64> = SafeOnceCell::new();

pub struct BootInfoFrameAllocator {
    memory_map: &'static MemoryMapResponse,
    next: usize,
}

#[derive(Debug)]
pub struct PhysFrame<Size: PageSize = PageSize4KB> {
    start_address: u64,
    _size: PhantomData<Size>,
}

impl<T: PageSize> PhysFrame<T> {
    pub fn new(start_address: u64) -> Self {
        PhysFrame {
            start_address,
            _size: PhantomData,
        }
    }
}

fn active_level_4_table<'a>() -> &'a mut PageTable {
    let (mut addr, _) = cr3::read();
    addr += PHYS_MEM_OFFSET.get();
    unsafe { &mut *(addr as *mut PageTable) }
}

pub fn translate_virt_addr_to_phys(virt_addr: VirtAddr) -> Option<PhysAddr> {
    let [t4i, t3i, t2i, t1i] = get_page_table_indices(virt_addr);

    let t4 = active_level_4_table();
    let t3 = match walk(t4, t4i) {
        Ok(t) => t,
        Err(e) => match e {
            WalkError::MappedHugePage(_) => {
                unreachable!();
            }
            WalkError::PageUnmapped => return None,
        },
    };

    let t2 = match walk(t3, t3i) {
        Ok(t) => t,
        Err(e) => match e {
            WalkError::MappedHugePage(phy_addr) => {
                let offset = virt_addr.0 & PageSize1GB::OFFSET_MASK;
                return Some(phy_addr + offset);
            }
            WalkError::PageUnmapped => return None,
        },
    };
    let t1 = match walk(t2, t2i) {
        Ok(t) => t,
        Err(e) => match e {
            WalkError::MappedHugePage(phy_addr) => {
                let offset = virt_addr.0 & PageSize2MB::OFFSET_MASK;
                return Some(phy_addr + offset);
            }
            WalkError::PageUnmapped => return None,
        },
    };

    let offset = virt_addr.0 & PageSize4KB::OFFSET_MASK;
    Some(t1[t1i].addr() + offset)
}

impl Page<PageSize1GB> {
    pub fn map_page(
        self,
        frame: PhysFrame<PageSize1GB>,
        boot_info_frame_allocator: &mut BootInfoFrameAllocator,
        mut flags: PageTableEntryFlags,
    ) -> bool {
        flags |= PageTableEntryFlags::HUGE_PAGE;

        let [t4i, t3i, _, _] = get_page_table_indices(self.addr);

        let t4 = active_level_4_table();
        let t3 = walk_or_create(t4, boot_info_frame_allocator, t4i);

        let entry = &mut t3[t3i];

        if entry.is_unused() {
            entry.set_addr(frame.start_address, flags);
            unsafe {
                core::arch::asm!("invlpg [{}]", in(reg) self.addr.0);
            }
            true
        } else {
            false
        }
    }
}

impl Page<PageSize2MB> {
    pub fn map_page(
        self,
        frame: PhysFrame<PageSize2MB>,
        boot_info_frame_allocator: &mut BootInfoFrameAllocator,
        mut flags: PageTableEntryFlags,
    ) -> bool {
        flags |= PageTableEntryFlags::HUGE_PAGE;
        let [t4i, t3i, t2i, _t1i] = get_page_table_indices(self.addr);

        let t4 = active_level_4_table();

        let t3 = walk_or_create(t4, boot_info_frame_allocator, t4i);
        let t2 = walk_or_create(t3, boot_info_frame_allocator, t3i);
        let entry = &mut t2[t2i];
        if entry.is_unused() {
            entry.set_addr(frame.start_address, flags);
            unsafe {
                core::arch::asm!("invlpg [{}]", in(reg) self.addr.0);
            }
            true
        } else {
            false
        }
    }
}

impl Page<PageSize4KB> {
    pub fn map_page(
        self,
        frame: PhysFrame<PageSize4KB>,
        boot_info_frame_allocator: &mut BootInfoFrameAllocator,
        flags: PageTableEntryFlags,
    ) -> bool {
        let [t4i, t3i, t2i, t1i] = get_page_table_indices(self.addr);
        let t4 = active_level_4_table();
        let t3 = walk_or_create(t4, boot_info_frame_allocator, t4i);
        let t2 = walk_or_create(t3, boot_info_frame_allocator, t3i);
        let t1 = walk_or_create(t2, boot_info_frame_allocator, t2i);
        let entry = &mut t1[t1i];
        if entry.is_unused() {
            entry.set_addr(frame.start_address, flags);
            unsafe {
                core::arch::asm!("invlpg [{}]", in(reg) self.addr.0);
            }
            true
        } else {
            false
        }
    }
}

enum WalkError {
    MappedHugePage(PhysAddr),
    PageUnmapped,
}

fn walk(page_table: &mut PageTable, index: usize) -> Result<&mut PageTable, WalkError> {
    let entry = &mut page_table.entries[index];
    if !entry.is_unused() {
        if entry.flags().contains(PageTableEntryFlags::HUGE_PAGE) {
            Err(WalkError::MappedHugePage(entry.addr()))
        } else {
            Ok(entry.as_mut())
        }
    } else {
        Err(WalkError::PageUnmapped)
    }
}

fn walk_or_create<'a>(
    page_table: &'a mut PageTable,
    boot_info_frame_allocator: &mut BootInfoFrameAllocator,
    index: usize,
) -> &'a mut PageTable {
    if page_table[index].is_unused() {
        page_table[index].create_new_table(boot_info_frame_allocator);
    }
    page_table[index].as_mut()
}

impl BootInfoFrameAllocator {
    pub fn init(memory_map: &'static MemoryMapResponse) -> Self {
        BootInfoFrameAllocator {
            memory_map,
            next: 0,
        }
    }

    fn usable_frames(&self) -> impl Iterator<Item = PhysFrame<PageSize4KB>> {
        self.memory_map
            .entries()
            .iter()
            .filter(|r| r.entry_type == memory_map::EntryType::USABLE)
            .flat_map(|r| (r.base..r.base + r.length).step_by(4096))
            .map(PhysFrame::<PageSize4KB>::new)
    }
    pub fn allocate_frame(&mut self) -> Option<PhysFrame> {
        let frame = self.usable_frames().nth(self.next);
        self.next += 1;
        frame
    }
}
