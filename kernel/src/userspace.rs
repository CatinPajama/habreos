use core::{
    arch::{asm, naked_asm},
    ops::DerefMut,
};

use alloc::{collections::vec_deque::VecDeque, string::String};
use spin::Mutex;

use crate::{
    interrupt,
    page::{
        BITMAP_MEMORY_MANAGER, FrameAllocator, Page, PageSize4KB, PageTableEntryFlags, PhysFrame,
        VirtAddr, translate_virt_addr_to_phys,
    },
    println,
};

const MSR_STAR: usize = 0xc0000081;
const MSR_LSTAR: usize = 0xc0000082;
const MSR_FMASK: usize = 0xc0000084;

pub fn init_syscalls() {
    let handler_addr = handle_syscall as *const () as u64;
    unsafe {
        asm!("mov ecx, 0xC0000080", "rdmsr", "or eax, 1", "wrmsr",);
        asm!(
            "xor rdx, rdx",
            "mov rax, 0x200",
            "wrmsr",
            in("rcx") MSR_FMASK
        );
        asm!(
            "mov rdx, rax",
            "shr rdx, 32",
            "wrmsr",
            in("rax") handler_addr,
            in("rcx") MSR_LSTAR
        );
        asm!(
            "xor rax, rax",
            "mov rdx, 0x230008",
            "wrmsr",
            in("rcx") MSR_STAR
        );
    }
}

#[unsafe(naked)]
unsafe fn handle_syscall() {
    naked_asm!(
        "push rcx",
        "push r11",
        "push rbp",
        "push rbx",
        "push rdi",
        "push rsi",
        "push rdx",
        "push r8",
        "push r9",
        "push r10",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov rcx, r10",
        "push rax",
        "call {}",
        "pop rax",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rsi",
        "pop rdi",
        "pop rbx",
        "pop rbp",
        "pop r11",
        "pop rcx",
        "sysretq",
        sym syscall_inner
    );
}

#[unsafe(no_mangle)]
extern "C" fn syscall_inner(
    arg1: u64,
    arg2: u64,
    arg3: u64,
    _arg4: u64,
    _arg5: u64,
    _arg6: u64,
    syscall: u64,
) {
    println!(
        "{} {arg1} {arg2} {arg3} interrupt:{}",
        syscall,
        interrupt::are_interrupts_enabled()
    );
}

pub fn jmp_to_usermode(code: u64, stack_end: u64) {
    const USER_CS: u64 = 0x33;
    const USER_SS: u64 = 0x2B;
    println!("CODE IS {}", code);
    println!("interrupt is {}", interrupt::are_interrupts_enabled());
    unsafe {
        core::arch::asm!(
            "push {ss}",
            "push {rsp}",
            "push 0x200",
            "push {cs}",
            "push {rip}",
            "iretq",
            ss  = in(reg) USER_SS,
            rsp = in(reg) stack_end,
            cs  = in(reg) USER_CS,
            rip = in(reg) code,
        );
    }
}

pub fn exec_fn_in_userspace(fn_virt_addr: u64) {
    let fn_phys_addr = translate_virt_addr_to_phys(VirtAddr(fn_virt_addr)).unwrap();
    let page_phys_start = (fn_phys_addr.0 >> 12) << 12;
    let fn_page_offset = fn_phys_addr.0 - page_phys_start;
    let userspace_fn_virt_base: u64 = 0x400000;
    let userspace_fn_virt = userspace_fn_virt_base + fn_page_offset;

    let page = Page::<PageSize4KB>::new(VirtAddr(userspace_fn_virt_base));

    let mut guard = BITMAP_MEMORY_MANAGER.lock();
    page.map_page(
        PhysFrame::new(page_phys_start),
        guard.deref_mut(),
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    let stack_space = guard.allocate().unwrap();
    let stack_page = Page::<PageSize4KB>::new(VirtAddr(0x800000));
    stack_page.map_page(
        stack_space,
        guard.deref_mut(),
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    TASK_QUEUE.add_task(Task::new(
        VirtAddr(userspace_fn_virt),
        VirtAddr(0x800000 + 0x1000),
    ));
    drop(guard);
    jmp_to_usermode(userspace_fn_virt, 0x800000 + 0x1000);
}

pub fn userspace_prog_1() -> ! {
    unsafe {
        asm!(
            "
            2:
                xor rbx, rbx
                mov rsi, 1

            3:
                mov rax, rbx
                
                syscall

                mov rdx, rbx
                add rdx, rsi
                jc 2b

                mov rbx, rsi
                mov rsi, rdx
                jmp 3b
            ",
            options(noreturn)
        );
    }
}

pub fn userspace_prog_2() -> ! {
    unsafe {
        asm!(
            "
            mov rbx, 2

            2:
                mov rcx, 2

            3:
                mov rax, rcx
                imul rax, rcx
                cmp rax, rbx
                ja 4f

                mov rax, rbx
                xor rdx, rdx
                div rcx
                test rdx, rdx
                jz 5f

                inc rcx
                jmp 3b

            4:
                mov rax, rbx
                syscall

            5:
                inc rbx
                jmp 2b
            ",
            options(noreturn)
        );
    }
}

pub struct Task {
    pub state: TaskState,
    pub rsp: u64,
}

pub struct Scheduler {
    queue: Mutex<VecDeque<Task>>,
    curr: Mutex<Option<usize>>,
}
pub static TASK_QUEUE: Scheduler = Scheduler::new();

impl Task {
    pub fn new(rip: VirtAddr, stack_end: VirtAddr) -> Task {
        Task {
            state: TaskState::Pending {
                rip: rip.0,
                rsp: stack_end.0,
            },
            rsp: 0,
        }
    }
}

impl Scheduler {
    pub const fn new() -> Scheduler {
        Scheduler {
            queue: Mutex::new(VecDeque::new()),
            curr: Mutex::new(None),
        }
    }
    pub fn add_task(&self, task: Task) {
        self.queue.lock().push_back(task);
    }
    pub fn save_context(&self, ctx: &Context) {
        if let Some(curr) = *self.curr.lock() {
            self.queue.lock()[curr].rsp = ctx as *const Context as u64;
            self.queue.lock()[curr].state = TaskState::Running(ctx.clone());
        }
    }

    pub fn run_next(&self, ctx: &Context) -> Option<u64> {
        let mut guard = self.queue.lock();
        let len = guard.len();
        if len > 0 {
            let curr = self.curr.lock().clone();
            if let TaskState::Pending { rip, rsp } = guard[0].state
                && curr.is_none()
            {
                *self.curr.lock() = Some(0);
                drop(guard);
                jmp_to_usermode(rip, rsp);
                unreachable!();
            }
            let task_state = {
                let curr = curr.unwrap_or(0);
                guard[curr].rsp = ctx as *const Context as u64;
                guard[curr].state = TaskState::Running(ctx.clone());
                let next = (curr + 1) % guard.len();
                *self.curr.lock() = Some(next);
                &mut guard[next]
            };
            match task_state.state {
                TaskState::Pending { rip, rsp } => {
                    drop(guard);
                    jmp_to_usermode(rip, rsp);
                    unreachable!();
                }
                TaskState::Running(ref c) => {
                    return Some(c as *const Context as u64);
                }
            }
        }
        None
    }
}

pub enum TaskState {
    Running(Context),
    Pending { rip: u64, rsp: u64 },
}

#[derive(Debug, Clone, Default)]
pub struct Context {
    pub rbp: u64,
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

pub fn spawn_userspace_task(fn_virt_addr: u64, code_virt_base: u64, stack_virt_base: u64) {
    let fn_phys_addr = translate_virt_addr_to_phys(VirtAddr(fn_virt_addr)).unwrap();
    let page_phys_start = (fn_phys_addr.0 >> 12) << 12;
    let fn_page_offset = fn_phys_addr.0 - page_phys_start;
    let userspace_fn_virt = code_virt_base + fn_page_offset;

    let page = Page::<PageSize4KB>::new(VirtAddr(code_virt_base));

    let mut guard = BITMAP_MEMORY_MANAGER.lock();
    page.map_page(
        PhysFrame::new(page_phys_start),
        guard.deref_mut(),
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    let stack_space = guard.allocate().unwrap();
    let stack_page = Page::<PageSize4KB>::new(VirtAddr(stack_virt_base));
    stack_page.map_page(
        stack_space,
        guard.deref_mut(),
        PageTableEntryFlags::PRESENT
            | PageTableEntryFlags::WRITABLE
            | PageTableEntryFlags::USER_ACCESSIBLE,
    );

    drop(guard);

    let stack_top = stack_virt_base + 0x1000;

    TASK_QUEUE.add_task(Task::new(VirtAddr(userspace_fn_virt), VirtAddr(stack_top)));
}

pub fn start_userspace() {
    spawn_userspace_task(userspace_prog_1 as *const () as u64, 0x400000, 0x800000);
    spawn_userspace_task(userspace_prog_2 as *const () as u64, 0x401000, 0x801000);
}
