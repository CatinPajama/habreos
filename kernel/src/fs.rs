use alloc::{borrow::ToOwned, boxed::Box, string::String};

use crate::{
    block::{BlockDevice, BlockError},
    println,
};

pub const ROOT_INODE: u32 = 2;
const SUPERBLOCK_OFFSET: usize = 1024;

trait Filesystem {}

pub struct Partition<B> {
    offset: usize,
    block_device: B,
}

impl<B: BlockDevice> Partition<B> {
    pub fn new(offset: usize, block_device: B) -> Self {
        Self {
            offset,
            block_device,
        }
    }
}

impl<B: BlockDevice> BlockDevice for Partition<B> {
    type Buffer = B::Buffer;
    fn read_sectors(&self, lba: usize, sector_count: u16) -> Result<Self::Buffer, BlockError> {
        self.block_device
            .read_sectors(lba + self.offset, sector_count)
    }
    fn block_size(&self) -> usize {
        self.block_device.block_size()
    }
}

pub struct Ext2<D: BlockDevice> {
    device: D,
    block_size: usize,
    superblock_block: u32,
    inodes_per_group: u32,
    inode_size: u16,
}

impl<D: BlockDevice> Filesystem for Ext2<D> {}

impl<D: BlockDevice> Ext2<D> {
    pub fn new(device: D) -> Result<Self, BlockError> {
        let superblock: MajorVersion = unsafe { read_struct(&device, SUPERBLOCK_OFFSET)? };
        let base = &superblock.base_super_block;
        let block_size = 1024 << base.shift_cnt_for_block_size;

        if block_size % device.block_size() != 0 {
            return Err(BlockError::UnsupportedBlockSize);
        }

        Ok(Self {
            device,
            block_size,
            superblock_block: base.superblock_block,
            inodes_per_group: base.inode_cnt_per_block_group,
            inode_size: superblock.inode_size,
        })
    }

    pub fn block_size(&self) -> usize {
        self.block_size
    }

    pub fn read_block(&self, block: u32) -> Result<D::Buffer, BlockError> {
        let sectors_per_block = self.block_size / self.device.block_size();
        let lba = block as usize * sectors_per_block;
        self.device.read_sectors(lba, sectors_per_block as u16)
    }

    pub fn read_inode(&self, inode: u32) -> Result<Inode, BlockError> {
        let group = (inode - 1) / self.inodes_per_group;
        let index = (inode - 1) % self.inodes_per_group;

        let descriptor = self.read_block_group_descriptor(group)?;
        let offset = descriptor.inode_table_addr as usize * self.block_size
            + index as usize * self.inode_size as usize;
        unsafe { read_struct(&self.device, offset) }
    }

    fn read_block_group_descriptor(&self, group: u32) -> Result<BlockGroupDescriptor, BlockError> {
        let table_block = self.superblock_block as usize + 1;
        let offset =
            table_block * self.block_size + group as usize * size_of::<BlockGroupDescriptor>();
        unsafe { read_struct(&self.device, offset) }
    }
}

unsafe fn read_struct<T>(device: &impl BlockDevice, offset: usize) -> Result<T, BlockError> {
    let sector_size = device.block_size();
    let start = offset % sector_size;
    let sector_count = (start + size_of::<T>()).div_ceil(sector_size);
    let buf = device.read_sectors(offset / sector_size, sector_count as u16)?;
    let bytes = &buf[start..start + size_of::<T>()];
    Ok(unsafe { bytes.as_ptr().cast::<T>().read_unaligned() })
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct MajorVersion {
    pub base_super_block: BaseSuperBlock,

    first_non_reserved_inode: u32,
    pub inode_size: u16,
    block_group: u16,
    optional_features: u32,
    required_features: u32,
    features_else_rdonly: u32,
    fs_id: [u8; 16],
    volume_name: [u8; 16],

    /// ????
    path_volume: [u8; 64],

    compression_algorithm: u32,
    preallocte_blocks_for_files: u8,
    preallocte_blocks_for_dir: u8,

    _unused: u16,

    journal_id: [u8; 16],

    journal_inode: u32,
    journal_device: u32,
    head_of_orphan_inode_list: u32,

    _remaining_unused: [u8; 788],
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct BaseSuperBlock {
    inode_cnt: u32,
    block_cnt: u32,
    reserved: u32,
    unallocted_block_cnt: u32,
    unallocted_inode_cnt: u32,
    pub superblock_block: u32,
    pub shift_cnt_for_block_size: u32,
    shift_cnt_for_fragment_size: u32,
    block_cnt_per_block_group: u32,
    fragment_cnt_per_block_group: u32,
    pub inode_cnt_per_block_group: u32,
    last_mount_time: u32,
    last_written_time: u32,
    mount_cnt: u16,
    mount_cnt_before_consistency: u16,
    pub ext2_signature: u16,
    file_system_state: FileSystemState,
    error_handling: ErrorHandlingMethod,
    minor_portion_of_version: u16,
    time_since_lsat_consistency: u32,
    forced_consistency_interval: u32,
    os: u32,
    major_portion_of_version: u32,
    user_id: u16,
    group_id: u16,
}

#[derive(Debug, Clone)]
#[repr(u16)]
enum FileSystemState {
    Clean = 1,
    Error = 2,
}

#[derive(Debug, Clone)]
#[repr(u16)]
enum ErrorHandlingMethod {
    Ignore = 1,
    RemountAsReadOnly = 2,
    KernelPanic = 3,
}

#[repr(C)]
pub struct BlockGroupDescriptor {
    block_usage_bitmap_addr: u32,
    inode_usage_bitmap_addr: u32,
    pub inode_table_addr: u32,
    unallocated_block_cnt: u16,
    unallocated_inode_cnt: u16,
    directory_cnt: u16,
    _unused: [u8; 14],
}

#[repr(C)]
pub struct Inode {
    type_and_permission: InodeTypeAndPermissions,
    user_id: u16,
    lower_size: u32,
    last_access_time: u32,
    creation_time: u32,
    last_modification_time: u32,
    deletion_time: u32,
    group_id: u16,
    hard_link_count: u16,

    disk_sector_count: u32,
    flags: u32,
    os: u32,
    pub ptr: InodePtr,
    generation: u32,
    extended_attribute_block: u32,
    upper_size: u32,
    block_address_of_fragment: u32,
    os2: [u8; 12],
}

#[repr(u16)]
enum InodeTypeAndPermissions {
    Fifo = 0x1000,
    CharacterDevice = 0x2000,
    Directory = 0x4000,
    BlockDevice = 0x6000,
    RegularFile = 0x8000,
    SymbolicLink = 0xA000,
    UnixSocket = 0xC000,
}

#[repr(C)]
pub struct InodePtr {
    pub direct: [u32; 12],
    singly_indirect: u32,
    doubly_indirect: u32,
    triply_indirect: u32,
}

// struct BlockCursor<'a> {
//     pid: Pid,
//     level: u8,
//     index: usize,
//     inode_ptr: &'a InodePtr,
//     block: Option<KernelBuffer>,
//     spb: u16,
// }

// impl<'a> Iterator for BlockCursor<'a> {
//     type Item = u32;
//     fn next(&mut self) -> Option<u32> {
//         match self.level {
//             0 => {
//                 let block = self.inode_ptr.direct[self.index];
//                 self.index += 1;
//                 Some(block)
//             }
//             1 => {
//                 let offset = 4 * self.index;
//                 let block = self.block.get_or_insert_with(|| {
//                     read_sectors(
//                         self.pid,
//                         self.inode_ptr.singly_indirect as usize,
//                         self.spb,
//                         true,
//                     )
//                     .unwrap()
//                 });
//                 let bytes: [u8; 4] = block.get(offset..offset + 4)?.try_into().unwrap();
//                 Some(u32::from_le_bytes(bytes))
//             }
//             _ => None,
//         }
//     }
// }

#[repr(u8)]
enum DirectoryEntryType {
    Unknown = 0,
    RegularFile = 1,
    Directory = 2,
    CharacterDevice = 3,
    BlockDevice = 4,
    Fifo = 5,
    Socket = 6,
    SoftSymLink = 7,
}

#[repr(C, packed)]
struct DirectoryEntryHeader {
    inode: u32,
    total_size: u16,
    name_length_lsb: u8,
    entry_type: DirectoryEntryType,
}

pub struct DirectoryEntry {
    header: DirectoryEntryHeader,
    pub name: String,
}

pub struct DirectoryEntryIterator<'a> {
    pub buf: &'a [u8],
    pub offset: usize,
}

impl<'a> Iterator for DirectoryEntryIterator<'a> {
    type Item = DirectoryEntry;
    fn next(&mut self) -> Option<Self::Item> {
        if self.offset >= self.buf.len() {
            return None;
        }
        let directory_header = unsafe {
            core::ptr::read_unaligned(
                (self.buf.as_ptr().wrapping_add(self.offset)).cast::<DirectoryEntryHeader>(),
            )
        };
        let name_offset = self.offset + size_of::<DirectoryEntryHeader>();
        let name_slice =
            &self.buf[name_offset..(name_offset + directory_header.name_length_lsb as usize)];
        let name = str::from_utf8(name_slice).unwrap().to_owned();

        self.offset += directory_header.total_size as usize;
        Some(DirectoryEntry {
            header: directory_header,
            name,
        })
    }
}

pub fn test_iterator() {
    let head: Box<[u8]> = Box::new([
        // off 0: inode=2, rec_len=12, name_len=1, type=2, "."
        0x02, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x01, 0x02, 0x2E, 0x00, 0x00, 0x00,
        // off 12: inode=2, rec_len=12, name_len=2, type=2, ".."
        0x02, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x02, 0x02, 0x2E, 0x2E, 0x00, 0x00,
        // off 24: inode=12, rec_len=20, name_len=9, type=1, "hello.txt"
        0x0C, 0x00, 0x00, 0x00, 0x14, 0x00, 0x09, 0x01, 0x68, 0x65, 0x6C, 0x6C, 0x6F, 0x2E, 0x74,
        0x78, 0x74, 0x00, 0x00, 0x00,
        // off 44: DELETED inode=0, rec_len=12, name_len=3, type=0, "old"
        0x00, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x03, 0x00, 0x6F, 0x6C, 0x64, 0x00,
        // off 56: inode=13, rec_len=16, name_len=6, type=2, "subdir"
        0x0D, 0x00, 0x00, 0x00, 0x10, 0x00, 0x06, 0x02, 0x73, 0x75, 0x62, 0x64, 0x69, 0x72, 0x00,
        0x00,
        // off 72: inode=14, rec_len=952 (to end of block), name_len=9, type=1, "last_file"
        0x0E, 0x00, 0x00, 0x00, 0xB8, 0x03, 0x09, 0x01, 0x6C, 0x61, 0x73, 0x74, 0x5F, 0x66, 0x69,
        0x6C, 0x65, 0x00, 0x00, 0x00,
    ]);
    //
    let iter = DirectoryEntryIterator {
        buf: &head,
        offset: 0,
    };

    for entry in iter {
        println!("{}", entry.name);
    }
}
