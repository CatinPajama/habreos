pub mod rflag {
    use bitflags::bitflags;
    use core::arch::asm;
    pub struct Rflag(pub u64);
    impl Rflag {
        pub fn read() -> Self {
            let flags: u64;
            unsafe {
                asm!("pushfq; pop {}", out(reg) flags, options(nomem, preserves_flags));
            }
            Self(flags)
        }
        pub fn flags(&self) -> RflagFlags {
            RflagFlags::from_bits_truncate(self.0)
        }
    }

    bitflags! {
        pub struct RflagFlags : u64 {
            const CarryFlag = 1 << 0;
            const ParityFlag = 1 << 2;
            const AuxiliaryCarryFlag = 1 << 4;
            const ZeroFlag = 1 << 6;
            const SignFlag = 1 << 7;
            const TrapFlag = 1 << 8;
            const InterruptEnableFlag = 1 << 9;
            const DirectionFlag = 1 << 10;
            const OverflowFlag = 1 << 11;
            const IOPL = (1 << 12) | (1 << 13);
            const NestedTask = 1 << 14;
            const ResumeFlag = 1 << 16;
            const Virtual8086Mode = 1 << 17;
            const AlignmentCheck = 1 << 18;
            const VirtualInterruptFlag = 1 << 19;
            const VirtualInterruptPending = 1 << 20;
            const IDFlag = 1 << 21;
        }
    }
}

pub mod cr2 {
    use core::arch::asm;
    pub fn read() -> u64 {
        let val;
        unsafe { asm!("mov {0}, cr2", out(reg) val) };
        val
    }
    #[derive(Debug)]
    pub enum ErrorCode {
        Present,
        Write,
        User,
        ReservedWrite,
        InstructionFetch,
        ProtectionKey,
        ShadowStack,
        SoftwareGuardExt,
    }
}

pub mod cr3 {
    use bitflags::bitflags;
    use core::arch::asm;

    use crate::page::PhysAddr;
    pub fn read() -> (PhysAddr, Cr3Flags) {
        let mut val;
        unsafe { asm!("mov {0}, cr3", out(reg) val) };
        let phys_addr = val & 0x000F_FFFF_FFFF_F000;
        let flags = Cr3Flags::from_bits_truncate(val);

        (PhysAddr(phys_addr), flags)
    }
    pub fn write(phys_addr: u64, flags: Cr3Flags) {
        let val = (phys_addr & 0x000F_FFFF_FFFF_F000) | flags.bits();

        unsafe {
            asm!("mov cr3, {0}", in(reg) val);
        }
    }
    bitflags! {
        pub struct Cr3Flags : u64 {
            const WRITE_THROUGH = 1 << 3;
            const CACHE_DISABLE = 1 << 4;
        }
    }
}
