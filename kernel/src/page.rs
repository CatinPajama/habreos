use bitvec::{order::Lsb0, slice::BitSlice};
use core::{
    cell::UnsafeCell,
    fmt,
    marker::PhantomData,
    ops::{Add, DerefMut, Index, IndexMut},
};
use lazy_static::lazy_static;
use spin::Mutex;

use bitflags::bitflags;
use limine::{
    memory_map::{self, EntryType},
    response::MemoryMapResponse,
};

use crate::{allocator::ALLOCATOR, println, registers::cr3};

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
    fn set_addr(&mut self, addr: &PhysAddr, flag: PageTableEntryFlags) {
        self.0 = addr.0 | flag.bits()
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
    fn create_new_table<'a, A: FrameAllocator>(
        &mut self,
        frame_allocator: &mut A,
        flags: PageTableEntryFlags,
    ) -> &'a mut PageTable {
        assert!(self.is_unused());
        let new_frame = frame_allocator.allocate().unwrap();
        self.set_addr(&new_frame.start_address, flags);

        let table = PageTable::from_phys_addr(PhysAddr(new_frame.start_address.0));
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
    const fn new() -> Self {
        Self {
            entries: [PageTableEntry(0); 512],
        }
    }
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

#[derive(Copy, Clone)]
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
#[derive(Clone, Copy, Debug)]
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
    pub const fn new() -> SafeOnceCell<T> {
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

#[derive(Debug, Clone, Copy)]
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

#[derive(Debug, Copy, Clone)]
pub struct PhysFrame<Size: PageSize = PageSize4KB> {
    pub start_address: PhysAddr,
    _size: PhantomData<Size>,
}

impl<T: PageSize> PhysFrame<T> {
    pub fn new(start_address: PhysAddr) -> Self {
        PhysFrame {
            start_address,
            _size: PhantomData,
        }
    }
}

pub fn active_level_4_table<'a>() -> &'a mut PageTable {
    let (mut addr, _) = cr3::read();
    addr += PHYS_MEM_OFFSET.get();
    unsafe { &mut *(addr as *mut PageTable) }
}

pub fn translate_virt_addr_to_phys(virt_addr: VirtAddr, t4: &mut PageTable) -> Option<PhysAddr> {
    let [t4i, t3i, t2i, t1i] = get_page_table_indices(virt_addr);

    // let t4 = active_level_4_table();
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
    fn map_page<A: FrameAllocator>(
        self,
        t4: &mut PageTable,
        frame: PhysFrame<PageSize1GB>,
        frame_allocator: &mut A,
        mut flags: PageTableEntryFlags,
    ) -> bool {
        flags |= PageTableEntryFlags::HUGE_PAGE;

        let [t4i, t3i, _, _] = get_page_table_indices(self.addr);

        // let t4 = active_level_4_table();
        let t3 = walk_or_create(t4, frame_allocator, t4i, flags);

        let entry = &mut t3[t3i];

        if entry.is_unused() {
            entry.set_addr(&frame.start_address, flags);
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
    fn map_page<A: FrameAllocator>(
        self,
        t4: &mut PageTable,
        frame: PhysFrame<PageSize2MB>,
        frame_allocator: &mut A,
        mut flags: PageTableEntryFlags,
    ) -> bool {
        flags |= PageTableEntryFlags::HUGE_PAGE;
        let [t4i, t3i, t2i, _t1i] = get_page_table_indices(self.addr);

        // let t4 = active_level_4_table();

        let t3 = walk_or_create(t4, frame_allocator, t4i, flags);
        let t2 = walk_or_create(t3, frame_allocator, t3i, flags);
        let entry = &mut t2[t2i];
        if entry.is_unused() {
            entry.set_addr(&frame.start_address, flags);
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
    pub fn map_page<A: FrameAllocator>(
        self,
        t4: &mut PageTable,
        frame: PhysFrame<PageSize4KB>,
        frame_allocator: &mut A,
        flags: PageTableEntryFlags,
    ) -> bool {
        let [t4i, t3i, t2i, t1i] = get_page_table_indices(self.addr);
        // let t4 = active_level_4_table();
        let t3 = walk_or_create(t4, frame_allocator, t4i, flags);
        let t2 = walk_or_create(t3, frame_allocator, t3i, flags);
        let t1 = walk_or_create(t2, frame_allocator, t2i, flags);
        let entry = &mut t1[t1i];
        if entry.is_unused() {
            entry.set_addr(&frame.start_address, flags);
            unsafe {
                core::arch::asm!("invlpg [{}]", in(reg) self.addr.0);
            }
            true
        } else {
            false
        }
    }
    pub fn unmap(&mut self, t4: &mut PageTable) -> Option<PhysFrame<PageSize4KB>> {
        let [t4i, t3i, t2i, t1i] = get_page_table_indices(self.addr);
        // let t4 = active_level_4_table();

        let t3 = walk(t4, t4i).unwrap();
        let t2 = walk(t3, t3i).unwrap();
        let t1 = walk(t2, t2i).unwrap();

        let entry = &mut t1[t1i];

        if entry.is_unused() {
            return None;
        }

        let frame_addr = entry.addr();
        let frame = PhysFrame::new(frame_addr);

        entry.set_unused();

        unsafe {
            core::arch::asm!("invlpg [{}]", in(reg) self.addr.0);
        }

        Some(frame)
    }
}
#[derive(Debug)]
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

fn walk_or_create<'a, A: FrameAllocator>(
    page_table: &'a mut PageTable,
    frame_allocator: &mut A,
    index: usize,
    flags: PageTableEntryFlags,
) -> &'a mut PageTable {
    if page_table[index].is_unused() {
        page_table[index].create_new_table(frame_allocator, flags)
    } else {
        page_table[index].as_mut()
    }
}

pub trait FrameAllocator {
    fn allocate(&mut self) -> Option<PhysFrame>;
    fn deallocate(&mut self, frame: &PhysFrame);
}

pub struct BitmapMemoryManager {
    inner: Option<&'static mut BitSlice>,
}

lazy_static! {
    pub static ref BITMAP_MEMORY_MANAGER: Mutex<BitmapMemoryManager> =
        Mutex::new(BitmapMemoryManager::new());
}

impl FrameAllocator for BitmapMemoryManager {
    fn allocate(&mut self) -> Option<PhysFrame> {
        if let Some(ref mut inner) = self.inner {
            if let Some(index) = inner.first_one() {
                inner.set(index, false);
                Some(PhysFrame::new(PhysAddr(index as u64 * 4096)))
            } else {
                None
            }
        } else {
            None
        }
    }

    fn deallocate(&mut self, frame: &PhysFrame) {
        let index = frame.start_address.0 / 4096;
        if let Some(ref mut inner) = self.inner {
            inner.set(index as usize, true);
        } else {
            panic!("Bitmap not initialized");
        }
    }
}

pub struct MappedPage {
    frame: PhysFrame,
    page: Page,
}

impl MappedPage {
    pub fn allocate(t4: &mut PageTable, virt_addr: VirtAddr, flags: PageTableEntryFlags) -> Self {
        let mut guard = BITMAP_MEMORY_MANAGER.lock();
        let frame = guard.allocate().unwrap();
        let page: Page<PageSize4KB> = Page::new(virt_addr);
        page.map_page(t4, frame, guard.deref_mut(), flags);

        Self { frame, page }
    }

    pub fn leak(self) {
        core::mem::forget(self);
    }
}

impl Drop for MappedPage {
    fn drop(&mut self) {
        BITMAP_MEMORY_MANAGER.lock().deallocate(&self.frame);
        self.page.unmap(active_level_4_table());
    }
}

impl BitmapMemoryManager {
    fn new() -> BitmapMemoryManager {
        BitmapMemoryManager { inner: None }
    }
    pub fn init(&mut self, memory_map: &'static MemoryMapResponse) {
        let max_addr = memory_map
            .entries()
            .iter()
            .filter(|r| r.entry_type == EntryType::USABLE)
            .map(|r| r.base + r.length)
            .max()
            .unwrap_or(0);

        let num_frames: usize = max_addr as usize / 4096;

        let index = memory_map
            .entries()
            .iter()
            .filter(|r| r.entry_type == EntryType::USABLE)
            .find(|f| f.length as usize >= num_frames.div_ceil(8))
            .expect("Unable To Create Bitmap");

        println!(
            "index is {} {}",
            index.base,
            index.base % align_of::<usize>() as u64
        );
        let slice = unsafe {
            core::slice::from_raw_parts_mut(
                (index.base + PHYS_MEM_OFFSET.get()) as *mut usize,
                num_frames.div_ceil(64),
            )
        };

        let bit_slice = BitSlice::<_, Lsb0>::from_slice_mut(slice);
        bit_slice.fill(false);

        memory_map
            .entries()
            .iter()
            .filter(|r| r.entry_type == memory_map::EntryType::USABLE)
            .flat_map(|r| (r.base..r.base + r.length).step_by(4096))
            .for_each(|f| bit_slice.set(f as usize / 4096, true));

        for i in (index.base..index.base + index.length).step_by(4096) {
            bit_slice.set(i as usize / 4096, false);
        }
        self.inner = Some(bit_slice);
    }
}

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __data_end: u8;
    static __bss_start: u8;
    static __bss_end: u8;
}

fn addr(sym: &u8) -> u64 {
    sym as *const u8 as u64
}

fn map_region(t4: &mut PageTable, start_addr: u64, end_addr: u64, flags: PageTableEntryFlags) {
    let start_addr_page_aligned = start_addr & !0xFFF;
    let end_addr_page_aligned = end_addr.next_multiple_of(4096);

    for page_addr in (start_addr_page_aligned..end_addr_page_aligned).step_by(4096) {
        let page: Page<PageSize4KB> = Page::new(VirtAddr(page_addr));
        let frame = PhysFrame::new(PhysAddr(page_addr - PHYS_MEM_OFFSET.get()));
        let mut guard = BITMAP_MEMORY_MANAGER.lock();
        page.map_page(t4, frame, guard.deref_mut(), flags);
    }
}

pub fn setup_custom_page_table(memory_map: &'static MemoryMapResponse) -> PhysFrame {
    let l4_frame = fresh_page_table_copy();
    let regions = unsafe {
        [
            (
                addr(&__text_start),
                addr(&__text_end),
                PageTableEntryFlags::PRESENT,
            ),
            (
                addr(&__rodata_start),
                addr(&__rodata_end),
                PageTableEntryFlags::PRESENT | PageTableEntryFlags::NO_EXECUTE,
            ),
            (
                addr(&__data_start),
                addr(&__data_end),
                PageTableEntryFlags::PRESENT
                    | PageTableEntryFlags::WRITABLE
                    | PageTableEntryFlags::NO_EXECUTE,
            ),
            (
                addr(&__bss_start),
                addr(&__bss_end),
                PageTableEntryFlags::PRESENT
                    | PageTableEntryFlags::WRITABLE
                    | PageTableEntryFlags::NO_EXECUTE,
            ),
        ]
    };
    let l4_virt_addr = l4_frame.start_address.0 + PHYS_MEM_OFFSET.get();

    let l4 = unsafe { &mut *(l4_virt_addr as *mut u8 as *mut PageTable) };
    for (start, end, flags) in regions {
        map_region(l4, start, end, flags);
    }

    let mut max_ram_bytes: u64 = 0;

    for entry in memory_map.entries() {
        if entry.entry_type == limine::memory_map::EntryType::USABLE {
            let entry_end = entry.base + entry.length;
            if entry_end > max_ram_bytes {
                max_ram_bytes = entry_end;
            }
        }
    }
    l4_frame
}

pub fn fresh_page_table_copy() -> PhysFrame {
    let mut allocator = BITMAP_MEMORY_MANAGER.lock();

    let l4_frame = allocator
        .allocate()
        .expect("cudnt get frame for the level 4 page table");

    let l4_virt_addr = l4_frame.start_address.0 + PHYS_MEM_OFFSET.get();
    let l4 = unsafe { &mut *(l4_virt_addr as *mut PageTable) };

    l4.zero();

    let (current_cr3_phys, _) = cr3::read();
    let current_cr3_virt = current_cr3_phys + PHYS_MEM_OFFSET.get();
    let current_pml4 = unsafe { &*(current_cr3_virt as *const PageTable) };

    for i in 256..512 {
        l4[i] = current_pml4[i];
    }
    drop(allocator);
    l4_frame
}
