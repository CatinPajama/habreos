use core::ops::Deref;

use crate::pci::DiskError;

#[derive(Debug, thiserror::Error)]
pub enum BlockError {
    #[error("Sector count is not supported by the device")]
    InvalidSectorCount,

    #[error("Read past the end of the device")]
    OutOfBounds,

    #[error("Filesystem block size is not a multiple of the device block size")]
    UnsupportedBlockSize,

    #[error(transparent)]
    Disk(#[from] DiskError),
}

pub trait BlockDevice {
    type Buffer: Deref<Target = [u8]>;

    fn block_size(&self) -> usize;

    fn read_sectors(&self, lba: usize, sector_count: u16) -> Result<Self::Buffer, BlockError>;
}

pub struct RamDisk<'a> {
    data: &'a [u8],
    block_size: usize,
}

impl<'a> RamDisk<'a> {
    pub const fn new(data: &'a [u8], block_size: usize) -> Self {
        assert!(
            block_size.is_power_of_two(),
            "RamDisk block size must be a power of two"
        );
        Self { data, block_size }
    }
}

impl<'a> BlockDevice for RamDisk<'a> {
    type Buffer = &'a [u8];

    fn block_size(&self) -> usize {
        self.block_size
    }

    fn read_sectors(&self, lba: usize, sector_count: u16) -> Result<Self::Buffer, BlockError> {
        let start = lba
            .checked_mul(self.block_size)
            .ok_or(BlockError::OutOfBounds)?;
        let end = start
            .checked_add(sector_count as usize * self.block_size)
            .ok_or(BlockError::OutOfBounds)?;
        self.data.get(start..end).ok_or(BlockError::OutOfBounds)
    }
}
