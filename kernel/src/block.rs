use core::ops::Deref;

use crate::pci::DiskError;

pub const SECTOR_SIZE: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum BlockError {
    #[error("Sector count is not supported by the device")]
    InvalidSectorCount,

    #[error("Read past the end of the device")]
    OutOfBounds,

    #[error(transparent)]
    Disk(#[from] DiskError),
}

pub trait BlockDevice {
    type Buffer: Deref<Target = [u8]>;

    fn read_sectors(&self, lba: usize, sector_count: u16) -> Result<Self::Buffer, BlockError>;
}

pub struct RamDisk<'a> {
    data: &'a [u8],
}

impl<'a> RamDisk<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data }
    }
}

impl<'a> BlockDevice for RamDisk<'a> {
    type Buffer = &'a [u8];

    fn read_sectors(&self, lba: usize, sector_count: u16) -> Result<Self::Buffer, BlockError> {
        let start = lba
            .checked_mul(SECTOR_SIZE)
            .ok_or(BlockError::OutOfBounds)?;
        let end = start
            .checked_add(sector_count as usize * SECTOR_SIZE)
            .ok_or(BlockError::OutOfBounds)?;
        self.data.get(start..end).ok_or(BlockError::OutOfBounds)
    }
}
