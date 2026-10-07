use alloc::boxed::Box;
use bitpiece::{B3, B5, B7, bitpiece};

use crate::{
    page::{BITMAP_MEMORY_MANAGER, FrameAllocator as _, PHYS_MEM_OFFSET},
    port, println, serial_println,
};

use crate::page::{VirtAddr, translate_virt_addr_to_phys};
use port::PortIO;

#[repr(C, align(4))]
struct Prdt {
    // cannot cross 64KB boundary
    phy_addr: u32,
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

pub fn ata_read_dma_ext(slave: bool, lba: u64, sector_count: u16, prdt_phys: u32) {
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

    let frame = BITMAP_MEMORY_MANAGER.lock().allocate().unwrap();
    let frame2 = BITMAP_MEMORY_MANAGER.lock().allocate().unwrap();

    let start_addr = (frame.start_address + PHYS_MEM_OFFSET.get()) as *mut Prdt;

    serial_println!("frame to be stored is {:x}", frame2.start_address);
    serial_println!(
        "virtual address of frame to be stored is {:x}",
        frame2.start_address + PHYS_MEM_OFFSET.get()
    );

    // Following osdevwiki process
    // because i keep forgetting

    // 1. Prepare a PRDT in system memory
    unsafe {
        *start_addr = Prdt {
            phy_addr: frame2.start_address as u32,
            byte_count: 512,
            flags: 0x8000,
        }
    }

    // mask it since
    // bar can be of two types, I/O or Memory BAR, which is recognized by
    // last bits
    let reg = (header.bar4 & 0xFFFC) as u16;

    unsafe {
        // 2. Prepare a PRDT in system memory
        port::PortIO::write(reg + 0x4, frame.start_address as u32);

        // 3. Set the direction of the data transfer by setting the Read/Write bit in the Bus Master Command Register.
        port::PortIO::write(reg, 0b1000_u8);

        // 4. Clear the Error and Interrupt bit in the Bus Master Status Register.
        port::PortIO::write(reg + 0x2, 6_u8);

        ata_read_dma_ext(false, 0, 1, frame.start_address as u32);

        port::PortIO::write(reg, 0b1001_u8);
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
        let ptr = header_bytes.as_mut_ptr() as *mut u32;

        for (i, chunk) in (0..header_bytes.len()).step_by(4).enumerate() {
            let offset = chunk as u8;
            unsafe {
                *ptr.add(i) = pci_config_read_word(bus, slot, func, offset);
            }
        }
        unsafe { core::ptr::read(header_bytes.as_ptr() as *const Self) }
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
