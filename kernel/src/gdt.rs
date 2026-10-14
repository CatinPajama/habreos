use bitflags::bitflags;
use core::arch::asm;
use core::mem::size_of;
use core::ops::Deref;
use lazy_static::lazy_static;
use spin::Mutex;

#[repr(C, packed)]
#[derive(Default)]
struct TaskStateSegment {
    _reserved_1: u32,
    privilege_stack_table: [u64; 3],
    _reserved_2: u64,
    interrupt_stack_table: [u64; 7],
    _reserved_3: u64,
    _reserved_4: u16,
    io_map_base_address: u16,
}
impl TaskStateSegment {
    pub fn set_kernel_stack(&mut self, stack_top: u64) {
        self.privilege_stack_table[0] = stack_top;
    }
}

pub fn update_rsp0(stack_top: u64) {
    let mut tss = TSS.lock();
    tss.set_kernel_stack(stack_top);
}
const DOUBLE_FAULT_IST_INDEX: u16 = 0;

bitflags! {
    #[derive(Clone, Copy, Debug)]
    pub struct GdtEntryFlags: u64 {
        const LIMIT_0_15      = 0xFFFF;
        const BASE_0_23       = 0xFF_FFFF << 16;
        const ACCESSED        = 1 << 40;
        const RW              = 1 << 41;
        const DIRECTION       = 1 << 42;
        const EXECUTABLE      = 1 << 43;
        const DESCRIPTOR_TYPE = 1 << 44;
        const DPL_RING_0      = 0;
        const DPL_RING_1      = 1 << 45;
        const DPL_RING_2      = 2 << 45;
        const DPL_RING_3      = 3 << 45;
        const PRESENT         = 1 << 47;
        const LIMIT_16_19     = 0xF << 48;
        const LONG_MODE       = 1 << 53;
        const DB              = 1 << 54;
        const GRANULARITY     = 1 << 55;
        const BASE_24_31      = 0xFF << 56;

        const COMMON =
            Self::DESCRIPTOR_TYPE.bits()
            | Self::PRESENT.bits()
            | Self::RW.bits()
            | Self::ACCESSED.bits()
            | Self::LIMIT_0_15.bits()
            | Self::LIMIT_16_19.bits()
            | Self::GRANULARITY.bits();

        const KERNEL_CODE = Self::COMMON.bits()
            | Self::EXECUTABLE.bits()
            | Self::LONG_MODE.bits();

        const KERNEL_DATA = Self::COMMON.bits();


        const USER_CODE_32 = Self::COMMON.bits()
            | Self::EXECUTABLE.bits()
            | Self::DPL_RING_3.bits()
            | Self::DB.bits();

        const USER_CODE_64 = Self::KERNEL_CODE.bits() | Self::DPL_RING_3.bits();

        const USER_DATA = Self::KERNEL_DATA.bits() | Self::DPL_RING_3.bits();
    }
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(transparent)]
pub struct GdtEntry(pub u64);

impl GdtEntry {
    pub const fn from_flags(flags: GdtEntryFlags) -> Self {
        GdtEntry(flags.bits())
    }

    pub fn tss_low(base: u64, limit: u32) -> Self {
        let mut raw: u64 = 0;
        raw |= (limit & 0xFFFF) as u64;
        raw |= (base & 0xFF_FFFF) << 16;
        raw |= 0x89_u64 << 40;
        raw |= (((limit >> 16) & 0x0F) as u64) << 48;
        raw |= ((base >> 24) & 0xFF) << 56;
        GdtEntry(raw)
    }

    pub fn tss_high(base: u64) -> Self {
        GdtEntry((base >> 32) & 0xFFFF_FFFF)
    }
}

#[repr(C, align(8))]
pub struct GlobalDescriptorTable(pub [GdtEntry; 7]);

#[repr(C, packed)]
pub struct Gdtr {
    pub limit: u16,
    pub base: u64,
}

lazy_static! {
    static ref TSS: Mutex<TaskStateSegment> = {
        let mut tss = TaskStateSegment::default();
        tss.interrupt_stack_table[DOUBLE_FAULT_IST_INDEX as usize] = {
            const STACK_SIZE: usize = 4096 * 5;
            static mut STACK: [u8; STACK_SIZE] = [0; STACK_SIZE];
            let stack_start = &raw const STACK as u64;
            stack_start + STACK_SIZE as u64
        };
        tss.privilege_stack_table[0] = { // ring 0 stack
            const STACK_SIZE: usize = 4096 * 5;
            static mut STACK: [u8; STACK_SIZE] = [0; STACK_SIZE];
            let stack_start = &raw const STACK as u64;
            stack_start + STACK_SIZE as u64
        };

        Mutex::new(tss)
    };
    pub static ref GDT: GlobalDescriptorTable = GlobalDescriptorTable::new();
}

impl GlobalDescriptorTable {
    fn new() -> GlobalDescriptorTable {
        let mut gdt = GlobalDescriptorTable([GdtEntry::default(); 7]);

        gdt.0[1] = GdtEntry::from_flags(GdtEntryFlags::KERNEL_CODE);
        gdt.0[2] = GdtEntry::from_flags(GdtEntryFlags::KERNEL_DATA);

        let tss_base = (&raw const *TSS.lock().deref()) as u64;
        let tss_limit = (size_of::<TaskStateSegment>() - 1) as u32;
        gdt.0[3] = GdtEntry::tss_low(tss_base, tss_limit);
        gdt.0[4] = GdtEntry::tss_high(tss_base);

        // gdt.0[5] = GdtEntry::from_flags(GdtEntryFlags::USER_CODE_32);
        gdt.0[5] = GdtEntry::from_flags(GdtEntryFlags::USER_DATA);
        gdt.0[6] = GdtEntry::from_flags(GdtEntryFlags::USER_CODE_64);

        gdt
    }

    pub fn init(&self) {
        let gdtr = Gdtr {
            limit: size_of::<Self>() as u16 - 1,
            base: &raw const *self as u64,
        };

        unsafe {
            asm!(
                "lgdt [{}]",
                in(reg) &gdtr,
            );
            asm!(
                "push 0x08",
                "lea {tmp}, [2f]",
                "push {tmp}",
                "retfq",
                "2:",
                tmp = out(reg) _,
            );

            asm!(
                "mov ax, 0x00",
                "mov ds, ax",
                "mov es, ax",
                "mov fs, ax",
                "mov gs, ax",
                "mov ss, ax",
                out("ax") _,
                options(nostack, preserves_flags),
            );
            asm!(
                "ltr {0:x}",
                in(reg) 0x18
            );
        }
    }
}
