use core::num::NonZeroU64;

use crate::{
    block::{BlockDevice, BlockError},
    print, println,
};

const SIGNATURE: u64 = u64::from_le_bytes(*b"EFI PART");

#[derive(Debug, thiserror::Error)]
pub enum GptError {
    #[error("Disk has no GUID partition table")]
    InvalidSignature,

    #[error("Partition entry size is not supported")]
    UnsupportedEntrySize,

    #[error(transparent)]
    Block(#[from] BlockError),
}

#[repr(C)]
pub struct Header {
    signature: u64,
    revision: u32,
    header_size: u32,
    checksum: u32,
    reserved: u32,
    own_lba: u64,
    alternate_lba: u64,
    first_usable_block: u64,
    pub last_usable_block: u64,
    guid: [u8; 16],
    partition_entry_lba: u64,
    partition_entries_count: u32,
    partition_entry_size: u32,
    crc32_partition_entry_array: u32,
}

impl Header {
    pub fn new<B: BlockDevice>(block_device: &B) -> Result<Self, GptError> {
        let buffer = block_device.read_sectors(1, 2)?;
        let ptr = buffer.as_ptr();
        let header = unsafe { ptr.cast::<Self>().read_unaligned() };

        if header.signature != SIGNATURE {
            return Err(GptError::InvalidSignature);
        }
        // the cursor reads one block at a time, so an entry must not straddle two
        let entry_size = header.partition_entry_size as usize;
        if entry_size < size_of::<Entry>() || !block_device.block_size().is_multiple_of(entry_size)
        {
            return Err(GptError::UnsupportedEntrySize);
        }
        Ok(header)
    }
}

#[repr(C)]
pub struct Entry {
    partition_type_guid: [u8; 16],
    unique_partition_guid: [u8; 16],
    pub start_lba: u64,
    end_lba: u64,
    attributes: u64,
    partition_name: [u8; 72],
}

pub struct Cursor<'a, B: BlockDevice> {
    block_device: &'a B,

    partition_entry_lba: u64,
    partition_entries_count: u32,
    partition_entry_size: u32,

    index: usize,
    block: Option<B::Buffer>,
    block_index: usize,
}

impl<'a, B: BlockDevice> Cursor<'a, B> {
    pub fn new(block_device: &'a B, header: Header) -> Result<Self, BlockError> {
        // let (header,block)  = {
        //    let buffer =  block_device.read_sectors(1, 2)?;
        //    let ptr = buffer.as_ptr();
        //     let header = unsafe { ptr.cast::<Header>().read_unaligned() };
        //     let block = unsafe { ptr.add(block_device.block_size()).cast::<Entry>().read_unaligned()};
        //     (header, block)
        // };
        let Header {
            partition_entry_lba,
            partition_entries_count,
            partition_entry_size,
            ..
        } = header;
        Ok(Self {
            block_device,
            partition_entry_lba,
            partition_entries_count,
            partition_entry_size,
            index: 0,
            block: None,
            block_index: partition_entry_lba as usize,
        })
    }
}

impl<'a, B: BlockDevice> Iterator for Cursor<'a, B> {
    type Item = Entry;

    fn next(&mut self) -> Option<Self::Item> {
        let partition_entries_count = self.partition_entries_count as usize;
        while self.index < partition_entries_count {
            let byte_count: usize = self.index * self.partition_entry_size as usize;
            self.index += 1;

            let offset = byte_count % self.block_device.block_size();
            let block_lba =
                self.partition_entry_lba as usize + byte_count / self.block_device.block_size();

            if block_lba > self.block_index || self.block.is_none() {
                self.block = Some(self.block_device.read_sectors(block_lba, 1).unwrap());
                self.block_index = block_lba;
            }

            let entry = unsafe {
                self.block.as_ref().unwrap()[offset..]
                    .as_ptr()
                    .cast::<Entry>()
                    .read_unaligned()
            };

            if !entry.partition_type_guid.iter().all(|x| *x == 0) {
                return Some(entry);
            }
        }

        None
    }
}

/// The first three GUID groups are stored little-endian, so swap them.
fn guid(raw: &[u8; 16]) -> u128 {
    let mut b = *raw;
    b[0..4].reverse();
    b[4..6].reverse();
    b[6..8].reverse();
    u128::from_be_bytes(b)
}

fn type_name(raw: &[u8; 16]) -> &'static str {
    match guid(raw) {
        0xC12A7328_F81F_11D2_BA4B_00A0C93EC93B => "EFI System",
        0x21686148_6449_6E6F_744E_656564454649 => "BIOS boot",
        0x0FC63DAF_8483_4772_8E79_3D69D8477DE4 => "Linux filesystem",
        0x0657FD6D_A4AB_43C4_84E5_0933C84B4F4F => "Linux swap",
        0xEBD0A0A2_B9E5_4433_87C0_68B6B72699C7 => "Microsoft data",
        0xE3C9E316_0B5C_4DB8_817D_F92DF00215AE => "Microsoft MSR",
        _ => "Unknown",
    }
}

/// Returns (whole, tenths, unit), e.g. (357, 2, "GiB").
fn human_size(bytes: u64) -> (u64, u64, &'static str) {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let (mut div, mut unit) = (1u64, 0);
    while bytes / div >= 1024 && unit < UNITS.len() - 1 {
        div *= 1024;
        unit += 1;
    }
    (bytes / div, bytes % div * 10 / div, UNITS[unit])
}

const MAP_WIDTH: u64 = 20;

pub fn print_header() {
    println!(
        "{:>2}  {:>10}  {:>10}  {:>11}  {:<16}  {:<22} {}",
        "#", "Start", "End", "Size", "Type", "Disk map", "Name"
    );
}

impl Entry {
    pub fn print(&self, number: usize, total_blocks: u64, block_size: u64) {
        let blocks = self
            .end_lba
            .saturating_sub(self.start_lba)
            .saturating_add(1);
        let (whole, tenth, unit) = human_size(blocks.saturating_mul(block_size));

        print!(
            "{:>2}  {:>10}  {:>10}  {:>5}.{} {:<3}  {:<16}  [",
            number,
            self.start_lba,
            self.end_lba,
            whole,
            tenth,
            unit,
            type_name(&self.partition_type_guid)
        );

        let total = total_blocks.max(1);
        let first = self.start_lba.saturating_mul(MAP_WIDTH) / total;
        let last = self.end_lba.saturating_mul(MAP_WIDTH) / total;
        for col in 0..MAP_WIDTH {
            print!(
                "{}",
                if col >= first && col <= last {
                    '#'
                } else {
                    '.'
                }
            );
        }
        print!("] ");

        // The name is UTF-16LE and ends at the first 0
        let units = self
            .partition_name
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0);
        for c in char::decode_utf16(units) {
            print!("{}", c.unwrap_or('?'));
        }
        println!();
    }
}
