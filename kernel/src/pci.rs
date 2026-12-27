use bitflags::bitflags;
use bitpiece::{B3, B5, B7, bitpiece};
use lazy_static::lazy_static;
use spin::Mutex;

use crate::{
    interrupt::without_interrupts,
    page::{BITMAP_MEMORY_MANAGER, FrameAllocator as _, PHYS_MEM_OFFSET},
    port, println, serial_println,
};

use port::PortIO;

const PRDT_LIMIT: usize = 8;

struct DiskRequest {
    lba: usize,
    sector_count: u16,
    slave: bool,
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
    pub static ref PRDT: Mutex<Option<&'static mut Prdt>> = Mutex::new(None);
}

pub fn init_prdt() {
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
        *PRDT.lock() = Some(&mut *virt);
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

const ATA_SECCOUNT: u16 = 0x1F2;
const ATA_LBA_LOW: u16 = 0x1F3;
const ATA_LBA_MID: u16 = 0x1F4;
const ATA_LBA_HIGH: u16 = 0x1F5;
const ATA_DRIVE_HEAD: u16 = 0x1F6;
const ATA_COMMAND: u16 = 0x1F7;

pub fn ata_read_dma_ext(disk_request: DiskRequest) {
    let DiskRequest {
        slave,
        sector_count,
        lba,
    } = disk_request;

    let slavebit: u8 = if slave { 1 } else { 0 };

    unsafe {
        PortIO::write(ATA_DRIVE_HEAD, 0x40_u8 | (slavebit << 4));

        PortIO::write(ATA_SECCOUNT, (sector_count >> 8) as u8);
        PortIO::write(ATA_LBA_LOW, (lba >> 24) as u8);
        PortIO::write(ATA_LBA_MID, (lba >> 32) as u8);
        PortIO::write(ATA_LBA_HIGH, (lba >> 40) as u8);

        PortIO::write(ATA_SECCOUNT, sector_count as u8);
        PortIO::write(ATA_LBA_LOW, lba as u8);
        PortIO::write(ATA_LBA_MID, (lba >> 8) as u8);
        PortIO::write(ATA_LBA_HIGH, (lba >> 16) as u8);

        // Command: READ DMA EXT
        // https://wiki.osdev.org/PCI_IDE_Controller
        PortIO::write(ATA_COMMAND, 0x25_u8);
    }
}
pub fn test_dma_shit(header: &PciConfigHeader, bus: u8, slot: u8, f: u8) {
    let cmd = pci_config_read_word(bus, slot, f, 0x04);
    pci_config_write_word(bus, slot, f, 0x04, (cmd & 0xFFFF) | 0x4);

    without_interrupts(|| {
        PRDT.lock()
            .as_mut()
            .expect("PRDT not initialized, call init_prdt() first")
            .allocate(512);
    });

    // let frame = BITMAP_MEMORY_MANAGER.lock().allocate().unwrap();
    // let frame2 = BITMAP_MEMORY_MANAGER.lock().allocate().unwrap();

    // let start_addr = (frame.start_address + PHYS_MEM_OFFSET.get()) as *mut Prd;

    // serial_println!("frame to be stored is {:x}", frame2.start_address);
    // serial_println!(
    // "virtual address of frame to be stored is {:x}",
    // frame2.start_address + PHYS_MEM_OFFSET.get()
    // );

    // PRDT.lock().

    // Following osdevwiki process
    // because i keep forgetting

    // 1. Prepare a PRDT in system memory
    // unsafe {
    //     *start_addr = Prd {
    //         phy_addr: frame2.start_address as u32,
    //         byte_count: 512,
    //         flags: 0x8000,
    //     }
    // }

    // mask it since
    // bar can be of two types, I/O or Memory BAR, which is recognized by
    // last bits
    let reg = (header.bar4 & 0xFFFC) as u16;
    let mut prdt_phys: u32 = 0;
    without_interrupts(|| {
        let guard = PRDT.lock();
        prdt_phys = guard
            .as_ref()
            .expect("PRDT not initialized, call init_prdt() first")
            .frame_addr;
    });
    unsafe {
        // 2. Prepare a PRDT in system memory
        port::PortIO::write(reg + 0x4, prdt_phys);

        // 3. Set the direction of the data transfer by setting the Read/Write bit in the Bus Master Command Register.
        port::PortIO::write(reg, ATACommand::RW.bits());

        // 4. Clear the Error and Interrupt bit in the Bus Master Status Register.
        port::PortIO::write(reg + 0x2, (ATAStatus::OTHER_IRQ | ATAStatus::ERROR).bits());

        ata_read_dma_ext(DiskRequest {
            slave: false,
            lba: 0,
            sector_count: 1,
        });

        port::PortIO::write(reg, (ATACommand::RW | ATACommand::START).bits());
    }
    serial_println!("Reg: {:x} {}", header.bar4, reg);
    serial_println!("Reg: {} {}", header.interrupt_line, reg);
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
        println!("ATA device : {:?}", header);
        test_dma_shit(&header, bus, device, f);
    }
}
