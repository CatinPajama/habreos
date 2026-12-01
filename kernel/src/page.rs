use bitvec::{order::Lsb0, slice::BitSlice};
use core::{
    arch::asm,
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

use crate::{println, registers::cr3};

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
    ) -> Result<&'a mut PageTable, PageMapError> {
        assert!(self.is_unused());
        let new_frame = frame_allocator
            .allocate()
            .ok_or(PageMapError::FrameAllocationFailed)?;
        self.set_addr(&new_frame.start_address, flags);

        let table = PageTable::from_phys_addr(PhysAddr(new_frame.start_address.0));
        table.zero();
        Ok(table)
    }
}

impl AsMut<PageTable> for PageTableEntry {
    fn as_mut(&mut self) -> &mut PageTable {
        let addr = self.addr().translate();
        unsafe { addr.as_mut() }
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
    pub fn from_phys_addr<'a>(addr: PhysAddr) -> &'a mut Self {
        unsafe { addr.translate().as_mut() }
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
    const LEVEL: u8;
    const OFFSET_MASK: u64;
}

#[derive(Copy, Clone)]
pub struct PageSize4KB;

impl PageSize for PageSize4KB {
    const LEVEL: u8 = 1;
    const OFFSET_MASK: u64 = 0xFFF;
}

pub struct PageSize2MB;

impl PageSize for PageSize2MB {
    const LEVEL: u8 = 2;
    const OFFSET_MASK: u64 = 0x001F_FFFF;
}

pub struct PageSize1GB;

impl PageSize for PageSize1GB {
    const LEVEL: u8 = 3;
    const OFFSET_MASK: u64 = 0x3FFF_FFFF;
}
#[derive(Clone, Copy, Debug)]
pub struct Page<Size = PageSize4KB> {
    addr: VirtAddr,
    _size: PhantomData<Size>,
}

impl<T: PageSize> Page<T> {
    pub fn new(addr: VirtAddr) -> Self {
        Self {
            addr,
            _size: PhantomData::<T>,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VirtAddr(pub u64);

impl VirtAddr {
    pub unsafe fn as_ref<T>(self) -> &'static T {
        unsafe { &*(self.0 as *const T) }
    }
    pub unsafe fn as_mut<T>(self) -> &'static mut T {
        unsafe { &mut *(self.0 as *mut T) }
    }
    pub fn as_ptr<T>(self) -> *const T {
        self.0 as *const T
    }
    pub fn as_mut_ptr<T>(self) -> *mut T {
        self.0 as *mut T
    }
}

impl fmt::LowerHex for VirtAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysAddr(pub u64);

impl PhysAddr {
    pub fn translate(self) -> VirtAddr {
        let phy_mem_offset = PHYS_MEM_OFFSET
            .get()
            .expect("Physical Memory Offset has not been set");
        VirtAddr(self.0 + phy_mem_offset)
    }
    pub unsafe fn as_ref<T>(self) -> &'static T {
        unsafe { self.translate().as_ref() }
    }
    pub unsafe fn as_mut<T>(self) -> &'static mut T {
        unsafe { self.translate().as_mut() }
    }

    pub fn as_ptr<T>(self) -> *const T {
        self.translate().as_ptr()
    }
    pub fn as_mut_ptr<T>(self) -> *mut T {
        self.translate().as_mut_ptr()
    }
}

impl fmt::LowerHex for PhysAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Add<u64> for PhysAddr {
    type Output = Self;
    fn add(self, rhs: u64) -> Self::Output {
        Self(self.0 + rhs)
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

pub static PHYS_MEM_OFFSET: spin::Once<u64> = spin::Once::new();

#[derive(Debug, Copy, Clone)]
pub struct PhysFrame<Size: PageSize = PageSize4KB> {
    pub start_address: PhysAddr,
    _size: PhantomData<Size>,
}

impl<T: PageSize> PhysFrame<T> {
    pub fn new(start_address: PhysAddr) -> Self {
        Self {
            start_address,
            _size: PhantomData,
        }
    }
}

pub fn active_level_4_table<'a>() -> &'a mut PageTable {
    let (addr, _) = cr3::read();
    unsafe { addr.translate().as_mut() }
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

#[derive(Debug, thiserror::Error)]
pub enum PageMapError {
    #[error("Present Flag was missing in the flags, while mapping page")]
    PresentFlagMissing,

    #[error("Huge Page Flag was missing in the flags, while mapping page")]
    HugePageFlagMissing,

    #[error("This Page had been mapped previously")]
    PreviouslyMapped,

    #[error("Mapping to a region, whose parent entry already has huge page flag")]
    ParentEntryHugePage,

    #[error("Frame allocation failed, while creating a page table")]
    FrameAllocationFailed,
}

#[derive(Debug, thiserror::Error)]
pub enum PageUnmapError {
    #[error("Page is not mapped")]
    NotMapped,

    #[error("Page lies inside a larger huge page mapping")]
    ParentEntryHugePage,

    #[error("Entry is a page table, not a huge page mapping of this size")]
    NotAHugePage,
}

fn unmap_leaf<T: PageSize>(
    entry: &mut PageTableEntry,
    addr: VirtAddr,
) -> Result<PhysFrame<T>, PageUnmapError> {
    if entry.is_unused() {
        return Err(PageUnmapError::NotMapped);
    }

    if T::LEVEL > 1 && !entry.flags().contains(PageTableEntryFlags::HUGE_PAGE) {
        return Err(PageUnmapError::NotAHugePage);
    }

    let frame = PhysFrame::new(entry.addr());
    entry.set_unused();

    unsafe {
        core::arch::asm!("invlpg [{}]", in(reg) addr.0, options(nostack, preserves_flags));
    }

    Ok(frame)
}

impl<T: PageSize> Page<T> {
    pub fn map_page<A: FrameAllocator>(
        self,
        t4: &mut PageTable,
        frame: PhysFrame<T>,
        frame_allocator: &mut A,
        flags: PageTableEntryFlags,
    ) -> Result<(), PageMapError> {
        flags
            .contains(PageTableEntryFlags::PRESENT)
            .ok_or(PageMapError::PresentFlagMissing)?;

        let [t4i, t3i, t2i, t1i] = get_page_table_indices(self.addr);

        let intermediate_flags = flags
            & (PageTableEntryFlags::WRITABLE
                | PageTableEntryFlags::PRESENT
                | PageTableEntryFlags::USER_ACCESSIBLE);

        let t3_table = walk_or_create(t4, frame_allocator, t4i, intermediate_flags)?;

        if T::LEVEL == 3 {
            flags
                .contains(PageTableEntryFlags::HUGE_PAGE)
                .ok_or(PageMapError::HugePageFlagMissing)?;

            let entry = &mut t3_table[t3i];

            (!entry.flags().contains(PageTableEntryFlags::PRESENT))
                .ok_or(PageMapError::PreviouslyMapped)?;

            entry.set_addr(&frame.start_address, flags);
            return Ok(());
        }

        let t2_table = walk_or_create(t3_table, frame_allocator, t3i, intermediate_flags)?;

        if T::LEVEL == 2 {
            flags
                .contains(PageTableEntryFlags::HUGE_PAGE)
                .ok_or(PageMapError::HugePageFlagMissing)?;

            let entry = &mut t2_table[t2i];

            (!entry.flags().contains(PageTableEntryFlags::PRESENT))
                .ok_or(PageMapError::PreviouslyMapped)?;

            entry.set_addr(&frame.start_address, flags);
            return Ok(());
        }

        let t1_table = walk_or_create(t2_table, frame_allocator, t2i, intermediate_flags)?;
        let entry = &mut t1_table[t1i];

        (!entry.flags().contains(PageTableEntryFlags::PRESENT))
            .ok_or(PageMapError::PreviouslyMapped)?;

        entry.set_addr(&frame.start_address, flags);

        Ok(())
    }

    pub fn unmap(&self, t4: &mut PageTable) -> Result<PhysFrame<T>, PageUnmapError> {
        let [t4i, t3i, t2i, t1i] = get_page_table_indices(self.addr);

        let t3 = walk_for_unmap(t4, t4i)?;
        if T::LEVEL == 3 {
            return unmap_leaf(&mut t3[t3i], self.addr);
        }

        let t2 = walk_for_unmap(t3, t3i)?;
        if T::LEVEL == 2 {
            return unmap_leaf(&mut t2[t2i], self.addr);
        }

        let t1 = walk_for_unmap(t2, t2i)?;
        unmap_leaf(&mut t1[t1i], self.addr)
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

fn walk_for_unmap(table: &mut PageTable, index: usize) -> Result<&mut PageTable, PageUnmapError> {
    walk(table, index).map_err(|e| match e {
        WalkError::MappedHugePage(_) => PageUnmapError::ParentEntryHugePage,
        WalkError::PageUnmapped => PageUnmapError::NotMapped,
    })
}

fn walk_or_create<'a, A: FrameAllocator>(
    page_table: &'a mut PageTable,
    frame_allocator: &mut A,
    index: usize,
    flags: PageTableEntryFlags,
) -> Result<&'a mut PageTable, PageMapError> {
    let entry = &mut page_table[index];
    if entry.is_unused() {
        return entry.create_new_table(frame_allocator, flags);
    }
    if entry.flags().contains(PageTableEntryFlags::HUGE_PAGE) {
        return Err(PageMapError::ParentEntryHugePage);
    }

    entry.update(flags);

    Ok(entry.as_mut())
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

impl BitmapMemoryManager {
    pub fn allocate_continuous_region(&mut self, frame_count: usize) -> Option<PhysFrame> {
        if let Some(ref mut inner) = self.inner {
            let start = inner.windows(3).position(|w| w.all());
            if let Some(index) = start {
                inner.set(index, false);
                inner[index..index + frame_count].fill(false);
                Some(PhysFrame::new(PhysAddr(index as u64 * 4096)))
            } else {
                None
            }
        } else {
            None
        }
    }
    pub fn deallocate_continuos_region(&mut self, start_frame: PhysFrame, frame_count: usize) {
        let index = start_frame.start_address.0 as usize / 4096;
        if let Some(ref mut inner) = self.inner {
            inner[index..index + frame_count].fill(true);
        } else {
            panic!("Bitmap not initialized");
        }
    }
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
    page_table: PhysFrame,
}

impl MappedPage {
    pub fn allocate(t4: &mut PageTable, virt_addr: VirtAddr, flags: PageTableEntryFlags) -> Self {
        let mut guard = BITMAP_MEMORY_MANAGER.lock();
        let frame = guard.allocate().unwrap();
        let page: Page<PageSize4KB> = Page::new(virt_addr);
        page.map_page(t4, frame, guard.deref_mut(), flags).unwrap();

        let t4_phy =
            translate_virt_addr_to_phys(VirtAddr(t4 as *const PageTable as u64), t4).unwrap();

        Self {
            frame,
            page,
            page_table: PhysFrame::new(t4_phy),
        }
    }

    pub fn leak(self) {
        core::mem::forget(self);
    }
}

pub fn flush_page(addr: u64) {
    unsafe {
        asm!("invlpg [{}]", in(reg) addr, options(nostack, preserves_flags));
    }
}

impl Drop for MappedPage {
    fn drop(&mut self) {
        let its_page_table = PageTable::from_phys_addr(self.page_table.start_address);
        self.page.unmap(its_page_table).unwrap();

        let (curr_page_table, _) = cr3::read();

        if curr_page_table == self.page_table.start_address {
            flush_page(self.page.addr.0);
        }

        BITMAP_MEMORY_MANAGER.lock().deallocate(&self.frame);
    }
}

impl BitmapMemoryManager {
    fn new() -> Self {
        Self { inner: None }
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
                PhysAddr(index.base).translate().as_mut_ptr(),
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

pub fn fresh_page_table_copy() -> PhysFrame {
    let mut allocator = BITMAP_MEMORY_MANAGER.lock();

    let l4_frame = allocator
        .allocate()
        .expect("cudnt get frame for the level 4 page table");

    let l4_virt_addr = l4_frame.start_address.translate();
    let l4: &mut PageTable = unsafe { l4_virt_addr.as_mut() };

    l4.zero();

    let (current_cr3_phys, _) = cr3::read();
    let current_pml4: &PageTable = unsafe { current_cr3_phys.translate().as_mut() };

    for i in 256..512 {
        l4[i] = current_pml4[i];
    }
    drop(allocator);
    l4_frame
}
