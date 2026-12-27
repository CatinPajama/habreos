use core::{
    arch::asm,
    ops::{Deref, DerefMut},
};

use alloc::{collections::VecDeque, vec::Vec};
use bitflags::bitflags;
use bitpiece::{B3, B5, B7, bitpiece};
use lazy_static::lazy_static;

use crate::{
    block::{BlockDevice, BlockError},
    interrupt::without_interrupts,
    irq_mutex::IrqMutex,
    page::{BITMAP_MEMORY_MANAGER, FrameAllocator as _, PHYS_MEM_OFFSET, PageSize4KB, PhysFrame},
    port,
    userspace::{Pid, TASK_QUEUE},
};

use crate::page::PhysAddr;
use port::PortIO;

const PRDT_LIMIT: usize = 8;
const DEFAULT_SECTOR_SIZE: usize = 512;

pub struct DiskManager<const N: usize> {
    current_request: Option<DiskRequest>,
    queue: VecDeque<DiskRequest>,
    buffers: Vec<Option<BufferSlot>>,
    header: PciConfigHeader,
    sector_sizes: [Option<usize>; 2],
}

struct BufferSlot {
    buffer: KernelBuffer,
    completed: bool,
}

impl<const N: usize> DiskManager<N> {
    fn new(header: PciConfigHeader, sector_sizes: [Option<usize>; 2]) -> Self {
        Self {
            header,
            sector_sizes,
            queue: VecDeque::new(),
            current_request: None,
            buffers: Vec::new(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DiskError {
    #[error("Disk is currently busy")]
    DiskQueueFull,

    #[error("Kernel buffer is too small for the requested transfer")]
    BufferTooSmall,

    #[error("Disk manager has not been initialized")]
    NotInitialized,

    #[error("No usable ATA disk is attached at this position")]
    NoDevice,
}

impl<const N: usize> DiskManager<N> {
    pub fn insert_buffer(&mut self, buffer: KernelBuffer) -> usize {
        let slot = BufferSlot {
            buffer,
            completed: false,
        };
        match self.buffers.iter().position(|s| s.is_none()) {
            Some(index) => {
                self.buffers[index] = Some(slot);
                index
            }
            None => {
                self.buffers.push(Some(slot));
                self.buffers.len() - 1
            }
        }
    }

    pub fn is_completed(&self, index: usize) -> bool {
        self.buffers
            .get(index)
            .and_then(|slot| slot.as_ref())
            .map(|slot| slot.completed)
            .unwrap_or(false)
    }

    fn mark_completed(&mut self, index: usize) {
        if let Some(slot) = self.buffers.get_mut(index).and_then(|slot| slot.as_mut()) {
            slot.completed = true;
        }
    }

    pub fn take_buffer(&mut self, index: usize) -> Option<KernelBuffer> {
        self.buffers
            .get_mut(index)
            .and_then(|slot| slot.take())
            .map(|slot| slot.buffer)
    }

    pub fn buffer(&self, index: usize) -> Option<&KernelBuffer> {
        self.buffers
            .get(index)
            .and_then(|slot| slot.as_ref())
            .map(|slot| &slot.buffer)
    }

    pub fn sector_size(&self, slave: bool) -> Result<usize, DiskError> {
        self.sector_sizes[usize::from(slave)].ok_or(DiskError::NoDevice)
    }

    pub fn enqueue(&mut self, request: DiskRequest) -> Result<(), DiskError> {
        let sector_size = self.sector_size(request.slave)?;
        let buffer_len = self
            .buffer(request.buffer_index)
            .ok_or(DiskError::NotInitialized)?
            .len();

        if buffer_len < request.sector_count as usize * sector_size {
            return Err(DiskError::BufferTooSmall);
        }
        if self.queue.len() >= N {
            return Err(DiskError::DiskQueueFull);
        }

        if self.current_request.is_none() {
            self.current_request = Some(request);
            self.start_dma()?;
        } else {
            self.queue.push_back(request);
        }
        Ok(())
    }

    pub fn complete_current(&mut self) -> Option<DiskRequest> {
        let disk_request = self.current_request.take()?;
        self.mark_completed(disk_request.buffer_index);
        self.current_request = self.queue.pop_front();
        Some(disk_request)
    }

    pub fn reset(&mut self) {
        let reg = (self.header.bar4 & 0xFFFC) as u16;
        unsafe {
            port::PortIO::write(reg, ATACommand::empty().bits());
            port::PortIO::write(reg + 2, 0x6_u8);
            let _: u8 = port::PortIO::read(reg + 2);
        }
    }

    pub fn start_dma(&mut self) -> Result<(), DiskError> {
        if self.current_request.is_none() {
            return Ok(());
        }

        let buffer_index = self.current_request.as_ref().unwrap().buffer_index;
        let prdt_phys: u32 = self
            .buffer(buffer_index)
            .expect("DMA started on a request without a kernel buffer")
            .prdt_phys();
        // mask it since
        // bar can be of two types, I/O or Memory BAR, which is recognized by
        // last bits
        let reg = (self.header.bar4 & 0xFFFC) as u16;

        unsafe {
            // 2. Prepare a PRDT in system memory
            port::PortIO::write(reg + 0x4, prdt_phys);

            // 3. Set the direction of the data transfer by setting the Read/Write bit in the Bus Master Command Register.
            port::PortIO::write(reg, ATACommand::RW.bits());

            // 4. Clear the Error and Interrupt bit in the Bus Master Status Register.
            port::PortIO::write(reg + 0x2, (ATAStatus::OTHER_IRQ | ATAStatus::ERROR).bits());

            ata_read_dma_ext(
                self.current_request
                    .as_mut()
                    .expect("Dma started on a non existing request"),
            );

            port::PortIO::write(reg, (ATACommand::RW | ATACommand::START).bits());
        }

        Ok(())
    }
}

pub fn read_sectors(
    pid: Pid,
    lba: usize,
    sector_count: u16,
    disk: &AtaDisk,
) -> Result<KernelBuffer, DiskError> {
    let buffer = KernelBuffer::new(sector_count as usize * disk.sector_size);

    let index = without_interrupts(|| -> Result<usize, DiskError> {
        let index = {
            let mut guard = DISK_MANAGER.lock();
            let disk_manager = guard.as_mut().ok_or(DiskError::NotInitialized)?;
            let index = disk_manager.insert_buffer(buffer);
            let request = DiskRequest {
                lba,
                sector_count,
                slave: disk.slave,
                pid,
                buffer_index: index,
            };
            if let Err(err) = disk_manager.enqueue(request) {
                let _ = disk_manager.take_buffer(index);
                return Err(err);
            }
            index
        };

        if pid != Pid(0) {
            TASK_QUEUE.lock().mark_idle_if_possible();
        }
        Ok(index)
    })?;

    loop {
        let completed = without_interrupts(|| {
            DISK_MANAGER
                .lock()
                .as_ref()
                .map(|disk_manager| disk_manager.is_completed(index))
                .unwrap_or(false)
        });
        if completed {
            break;
        }
        unsafe {
            asm!("hlt");
        }
    }

    without_interrupts(|| {
        DISK_MANAGER
            .lock()
            .as_mut()
            .and_then(|disk_manager| disk_manager.take_buffer(index))
    })
    .ok_or(DiskError::NotInitialized)
}

pub struct AtaDisk {
    slave: bool,
    sector_size: usize,
}

impl AtaDisk {
    pub fn new(slave: bool) -> Result<Self, DiskError> {
        let sector_size = without_interrupts(|| {
            DISK_MANAGER
                .lock()
                .as_ref()
                .ok_or(DiskError::NotInitialized)?
                .sector_size(slave)
        })?;
        Ok(Self { slave, sector_size })
    }
}

impl BlockDevice for AtaDisk {
    type Buffer = KernelBuffer;

    fn block_size(&self) -> usize {
        self.sector_size
    }

    fn read_sectors(&self, lba: usize, sector_count: u16) -> Result<Self::Buffer, BlockError> {
        // a single request can't transfer more than what the PRDT describes
        let max_sectors = PRDT_LIMIT * 4096 / self.sector_size;

        if !(1..=max_sectors).contains(&(sector_count as usize)) {
            return Err(BlockError::InvalidSectorCount);
        }
        let pid = without_interrupts(|| TASK_QUEUE.lock().current());
        Ok(read_sectors(pid, lba, sector_count, self)?)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DiskRequest {
    pub lba: usize,
    pub sector_count: u16,
    pub slave: bool,
    pub pid: Pid,
    pub buffer_index: usize,
}

// this is for continously mapped regions
pub struct KernelBuffer {
    // physical base of the contiguous data region the disk writes into
    data: PhysAddr,
    // physical address of the frame holding the PRDT
    prdt: PhysAddr,
    len: usize,
    frame_count: usize,
}

impl Deref for KernelBuffer {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        let ptr = self.data.as_ptr::<u8>();
        unsafe { core::slice::from_raw_parts(ptr, self.len) }
    }
}
impl DerefMut for KernelBuffer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        let ptr = self.data.as_mut_ptr::<u8>();
        unsafe { core::slice::from_raw_parts_mut(ptr, self.len) }
    }
}

impl KernelBuffer {
    pub fn new(len: usize) -> Self {
        assert!(
            len != 0 && len <= PRDT_LIMIT * 4096,
            "KernelBuffer length must be in 1..={}",
            PRDT_LIMIT * 4096
        );
        let frame_count = len.div_ceil(4096);
        let data_frame = BITMAP_MEMORY_MANAGER
            .lock()
            .allocate_continuous_region(frame_count)
            .expect("Unable to allocate contiguous region for KernelBuffer");

        let prdt_frame = BITMAP_MEMORY_MANAGER
            .lock()
            .allocate()
            .expect("Unable to allocate frame for KernelBuffer PRDT");

        let data_end = data_frame.start_address.0 + (frame_count as u64) * 4096;
        assert!(
            data_end <= u32::MAX as u64 + 1,
            "KernelBuffer data region is not DMA addressable (above 4 GiB)"
        );
        assert!(
            prdt_frame.start_address.0 + core::mem::size_of::<[Prd; PRDT_LIMIT]>() as u64
                <= u32::MAX as u64 + 1,
            "KernelBuffer PRDT is not DMA addressable (above 4 GiB)"
        );

        let prds: [Prd; PRDT_LIMIT] = core::array::from_fn(|i| {
            if i < frame_count {
                Prd {
                    phy_addr: u32::try_from(data_frame.start_address.0 + (i as u64) * 4096)
                        .expect("KernelBuffer data region is not DMA addressable"),
                    byte_count: u16::try_from((len - i * 4096).min(4096))
                        .expect("KernelBuffer PRD byte count does not fit in u16"),
                    flags: if i == frame_count - 1 { 1 << 15 } else { 0 }, // EOT
                }
            } else {
                Prd {
                    phy_addr: 0,
                    byte_count: 0,
                    flags: 0,
                }
            }
        });

        unsafe {
            prdt_frame
                .start_address
                .as_mut_ptr::<[Prd; PRDT_LIMIT]>()
                .write(prds);
        }

        Self {
            data: data_frame.start_address,
            prdt: prdt_frame.start_address,
            len,
            frame_count,
        }
    }

    pub fn phys_addr(&self) -> PhysAddr {
        self.data
    }

    pub fn prdt_phys(&self) -> u32 {
        u32::try_from(self.prdt.0).expect("KernelBuffer PRDT is not DMA addressable")
    }
}

impl Drop for KernelBuffer {
    fn drop(&mut self) {
        let mut guard = BITMAP_MEMORY_MANAGER.lock();
        guard.deallocate_continuos_region(PhysFrame::new(self.data), self.frame_count);
        guard.deallocate(&PhysFrame::<PageSize4KB>::new(self.prdt));
    }
}

#[repr(C, align(32))]
pub struct Prdt {
    // preallocate them since im bored
    // to make them resizable
    pub prds: [Prd; PRDT_LIMIT],
    pub len: usize,
    // physical frame address of this table itself (DMA-visible copy).
    // written into the frame-backed instance by `init_prdt`.
    pub frame_addr: u32,
}

lazy_static! {
    pub static ref DISK_MANAGER: IrqMutex<Option<DiskManager<8>>> = IrqMutex::new(None);
}

pub fn init_prdt() -> &'static mut Prdt {
    assert!(
        core::mem::size_of::<Prdt>() <= 4096,
        "Prdt must fit in a single frame"
    );
    let frame = BITMAP_MEMORY_MANAGER
        .lock()
        .allocate()
        .expect("Unable to allocate frame for PRDT");

    assert!(frame.start_address.0 <= u32::MAX as u64);

    let virt = (frame.start_address.0 + unsafe { PHYS_MEM_OFFSET.get_unchecked() }) as *mut Prdt;
    unsafe {
        // placement-new onto the frame itself
        virt.write(Prdt::new(frame.start_address.0 as u32));
        &mut *virt
    }
}

bitflags! {
    struct ATACommand : u8 {
        const START = 1 << 0;
        const RW = 1 << 3;
    }
}

bitflags! {
    struct ATAStatus : u8 {
        const DMA_MODE = 1 << 0;
        const ERROR = 1 << 1;

        // if it is not set after receiving interrupt, then someone else
        // generated the IRQ not the disk - osdevwiki
        const OTHER_IRQ = 1 << 2;
        // rest bits are kinda useless
    }
}

impl Prdt {
    fn new(frame_addr: u32) -> Self {
        let prds = core::array::from_fn(|_| {
            let frame = BITMAP_MEMORY_MANAGER
                .lock()
                .allocate()
                .expect("Unable to create frame for the Prd Setup");

            assert!(frame.start_address.0 <= u32::MAX as u64);

            Prd {
                phy_addr: frame.start_address.0 as u32,
                byte_count: 4096,
                flags: 0,
            }
        });
        Self {
            len: 0,
            prds,
            frame_addr,
        }
    }

    fn allocate(&mut self, byte_len: usize) {
        assert!(byte_len != 0 && byte_len <= PRDT_LIMIT * 4096);
        let n = byte_len.div_ceil(4096);
        for (i, prd) in self.prds[..n].iter_mut().enumerate() {
            prd.byte_count = (byte_len - i * 4096).min(4096) as u16;
            prd.flags = 0;
        }
        self.prds[n - 1].flags = 1 << 15; // EOT on the last used entry only
        self.len = n; // number of entries in use
    }
}

// For simplicity ill just asssume each one is equal to 4KB
#[repr(C, align(4))]
pub struct Prd {
    // cannot cross 64KB boundary
    pub phy_addr: u32,
    // must match no. of sectors transferred by the disk else error
    byte_count: u16,
    // if msb is set, means its the last entry
    flags: u16,
}

const ATA_DATA: u16 = 0x1F0;
const ATA_SECCOUNT: u16 = 0x1F2;
const ATA_LBA_LOW: u16 = 0x1F3;
const ATA_LBA_MID: u16 = 0x1F4;
const ATA_LBA_HIGH: u16 = 0x1F5;
const ATA_DRIVE_HEAD: u16 = 0x1F6;
const ATA_COMMAND: u16 = 0x1F7;
const ATA_STATUS: u16 = ATA_COMMAND;
const ATA_CONTROL: u16 = 0x3F6;

const ATA_CONTROL_DISABLE_IRQ: u8 = 1 << 1;

const ATA_STATUS_ERR: u8 = 1 << 0;
const ATA_STATUS_DRQ: u8 = 1 << 3;
const ATA_STATUS_DF: u8 = 1 << 5;
const ATA_STATUS_BSY: u8 = 1 << 7;

const ATA_POLL_LIMIT: usize = 1_000_000;

fn ata_delay() {
    for _ in 0..15 {
        let _: u8 = unsafe { PortIO::read(ATA_CONTROL) };
    }
}

fn ata_wait_not_busy() -> Option<u8> {
    (0..ATA_POLL_LIMIT)
        .map(|_| unsafe { <u8 as PortIO>::read(ATA_CONTROL) })
        .find(|status| status & ATA_STATUS_BSY == 0)
}

fn ata_identify(slave: bool) -> Option<[u16; 256]> {
    unsafe {
        if <u8 as PortIO>::read(ATA_CONTROL) == 0xFF {
            return None;
        }

        PortIO::write(ATA_CONTROL, ATA_CONTROL_DISABLE_IRQ);
        let data = ata_identify_polled(slave);
        let _: u8 = PortIO::read(ATA_STATUS);
        PortIO::write(ATA_CONTROL, 0_u8);
        data
    }
}

unsafe fn ata_identify_polled(slave: bool) -> Option<[u16; 256]> {
    unsafe {
        ata_wait_not_busy()?;
        PortIO::write(ATA_DRIVE_HEAD, 0xA0_u8 | (u8::from(slave) << 4));
        ata_delay();
        ata_wait_not_busy()?;

        PortIO::write(ATA_SECCOUNT, 0_u8);
        PortIO::write(ATA_LBA_LOW, 0_u8);
        PortIO::write(ATA_LBA_MID, 0_u8);
        PortIO::write(ATA_LBA_HIGH, 0_u8);

        PortIO::write(ATA_COMMAND, 0xEC_u8);
        ata_delay();

        let status = ata_wait_not_busy()?;
        if status & (ATA_STATUS_ERR | ATA_STATUS_DF) != 0 || status & ATA_STATUS_DRQ == 0 {
            return None;
        }

        Some(core::array::from_fn(|_| PortIO::read(ATA_DATA)))
    }
}

fn logical_sector_size(identify: &[u16; 256]) -> Option<usize> {
    let word_106 = identify[106];
    let is_valid = word_106 >> 14 == 0b01;
    let is_larger_than_default = word_106 & (1 << 12) != 0;

    if !is_valid || !is_larger_than_default {
        return Some(DEFAULT_SECTOR_SIZE);
    }

    let size = (usize::from(identify[118]) << 16 | usize::from(identify[117])) * 2;
    (size > DEFAULT_SECTOR_SIZE && size.is_power_of_two()).then_some(size)
}

pub fn ata_read_dma_ext(disk_request: &DiskRequest) {
    let DiskRequest {
        slave,
        sector_count,
        lba,
        pid: _,
        buffer_index: _,
    } = disk_request;

    let slavebit: u8 = if *slave { 1 } else { 0 };

    unsafe {
        PortIO::write(ATA_DRIVE_HEAD, 0x40_u8 | (slavebit << 4));

        PortIO::write(ATA_SECCOUNT, (sector_count >> 8) as u8);
        PortIO::write(ATA_LBA_LOW, (lba >> 24) as u8);
        PortIO::write(ATA_LBA_MID, (lba >> 32) as u8);
        PortIO::write(ATA_LBA_HIGH, (lba >> 40) as u8);

        PortIO::write(ATA_SECCOUNT, *sector_count as u8);
        PortIO::write(ATA_LBA_LOW, *lba as u8);
        PortIO::write(ATA_LBA_MID, (lba >> 8) as u8);
        PortIO::write(ATA_LBA_HIGH, (lba >> 16) as u8);

        // Command: READ DMA EXT
        // https://wiki.osdev.org/PCI_IDE_Controller
        PortIO::write(ATA_COMMAND, 0x25_u8);
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct PciConfigHeader {
    pub vendor_id: u16,
    pub device_id: u16,

    pub command: u16,
    pub status: u16,

    pub revision_id: u8,
    pub prog_if: u8,
    pub subclass: u8,
    pub class_code: u8,

    pub cache_line_size: u8,
    pub latency_timer: u8,
    pub header_type: u8,
    pub bist: u8,

    pub bar0: u32,
    pub bar1: u32,
    pub bar2: u32,
    pub bar3: u32,
    pub bar4: u32,
    pub bar5: u32,

    pub cardbus_cis_pointer: u32,

    pub subsystem_vendor_id: u16,
    pub subsystem_id: u16,

    pub expansion_rom_base_address: u32,

    pub capabilities_pointer: u8,
    pub reserved_35_37: [u8; 3],

    pub reserved_38_3b: u32,

    pub interrupt_line: u8,
    pub interrupt_pin: u8,
    pub min_grant: u8,
    pub max_latency: u8,
}

impl PciConfigHeader {
    pub fn read(bus: u8, slot: u8, func: u8) -> Self {
        let mut header_bytes = [0u8; core::mem::size_of::<Self>()];
        let ptr = header_bytes.as_mut_ptr().cast::<u32>();

        for (i, chunk) in (0..header_bytes.len()).step_by(4).enumerate() {
            let offset = chunk as u8;
            unsafe {
                *ptr.add(i) = pci_config_read_word(bus, slot, func, offset);
            }
        }
        unsafe { core::ptr::read(header_bytes.as_ptr().cast::<Self>()) }
    }
}

#[bitpiece(32, all)]
struct PciConfigAddress {
    register_offset: u8,
    function: B3,
    device: B5,
    bus: u8,
    reserved: B7,
    enable_bit: bool,
}

fn pci_config_read_word(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    let address = PciConfigAddress::from_bits(0)
        .with_bus(bus)
        .with_function(func.into())
        .with_device(slot.into())
        .with_register_offset(offset & 0xFC)
        .with_enable_bit(true);

    unsafe { port::PortIO::write(0xCF8, address.to_bits()) };

    unsafe { port::PortIO::read(0xCFC) }
}

fn pci_config_write_word(bus: u8, slot: u8, func: u8, offset: u8, value: u32) {
    let address = PciConfigAddress::from_bits(0)
        .with_bus(bus)
        .with_function(func.into())
        .with_device(slot.into())
        .with_register_offset(offset & 0xFC)
        .with_enable_bit(true);
    unsafe {
        port::PortIO::write(0xCF8, address.to_bits());
        port::PortIO::write(0xCFC, value);
    }
}

fn pci_check_vendor(bus: u8, slot: u8, func: u8) -> Option<u16> {
    let vendor = pci_config_read_word(bus, slot, func, 0) & 0xFFFF;
    if vendor == 0xFFFF {
        None
    } else {
        Some(vendor as u16)
    }
}

pub fn check_all_buses() {
    for bus in 0..=255 {
        for device in 0..32 {
            check_device(bus, device);
        }
    }
}

pub fn check_device(bus: u8, device: u8) {
    if pci_check_vendor(bus, device, 0).is_none() {
        return;
    }
    let header = PciConfigHeader::read(bus, device, 0);
    if (header.header_type & 0x80) != 0 {
        for f in 1..8 {
            if pci_check_vendor(bus, device, f).is_some() {
                check_function(bus, device, f);
            }
        }
    }
}

fn check_function(bus: u8, device: u8, f: u8) {
    let header = PciConfigHeader::read(bus, device, f);

    if header.class_code == 0x1 {
        let cmd = pci_config_read_word(bus, device, f, 0x04);
        pci_config_write_word(bus, device, f, 0x04, (cmd & 0xFFFF) | 0x4);

        without_interrupts(|| {
            let sector_sizes = [false, true]
                .map(|slave| ata_identify(slave).and_then(|data| logical_sector_size(&data)));
            *DISK_MANAGER.lock() = Some(DiskManager::new(header, sector_sizes));
        });
        // test_dma_shit(&header, bus, device, f);
    }
}

#[test_case]
fn sector_size_defaults_to_512() {
    assert_eq!(logical_sector_size(&[0; 256]), Some(512));

    let mut identify = [0; 256];
    identify[106] = 0x6003;
    assert_eq!(logical_sector_size(&identify), Some(512));
}

#[test_case]
fn sector_size_of_4k_native_drive() {
    let mut identify = [0; 256];
    identify[106] = 0x5000;
    identify[117] = 2048;
    assert_eq!(logical_sector_size(&identify), Some(4096));

    identify[117] = 0;
    assert_eq!(logical_sector_size(&identify), None);
}
