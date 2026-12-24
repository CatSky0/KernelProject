//!Implementation of [`TaskControlBlock`]
use super::TaskContext;
use super::{KernelStack, PidHandle, pid_alloc};
use crate::config::TRAP_CONTEXT;
use crate::fs::{File, Stdin, Stdout};
use crate::mm::{KERNEL_SPACE, MemorySet, PhysPageNum, VirtAddr};
use crate::sync::UPSafeCell;
use crate::trap::{TrapContext, trap_handler};
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefMut;

pub struct TaskControlBlock {
    // immutable
    pub pid: PidHandle,
    #[cfg(feature = "benchmark")]
    pub(crate) bench_worker: usize,
    #[cfg(feature = "benchmark")]
    pub(crate) bench_id: usize,
    #[cfg(feature = "trace")]
    pub(crate) trace: crate::trace::TaskTrace,
    pub kernel_stack: KernelStack,
    // mutable
    inner: UPSafeCell<TaskControlBlockInner>,
}

pub struct TaskControlBlockInner {
    pub(super) name: String,
    pub(super) usage: super::monitor::Usage,
    pub trap_cx_ppn: PhysPageNum,
    #[allow(unused)]
    pub base_size: usize,
    pub task_cx: TaskContext,
    pub task_status: TaskStatus,
    pub(super) child_wait: Option<super::ChildWait>,
    pub(super) timer_wait: Option<super::TimerWait>,
    pub(super) pipe_wait: Option<super::PipeWait>,
    memory_set: Option<MemorySet>,
    pub parent: Option<Weak<TaskControlBlock>>,
    pub children: Vec<Arc<TaskControlBlock>>,
    pub exit_code: i32,
    pub fd_table: Vec<Option<Arc<dyn File + Send + Sync>>>,
}

impl TaskControlBlockInner {
    pub fn get_trap_cx(&self) -> &'static mut TrapContext {
        self.trap_cx_ppn.get_mut()
    }
    pub fn get_user_token(&self) -> usize {
        self.memory_set.as_ref().expect("zombie has no address space").token()
    }
    fn get_status(&self) -> TaskStatus {
        self.task_status
    }
    pub fn is_zombie(&self) -> bool {
        self.get_status() == TaskStatus::Zombie
    }
    pub fn alloc_fd(&mut self) -> usize {
        if let Some(fd) = (0..self.fd_table.len()).find(|fd| self.fd_table[*fd].is_none()) {
            fd
        } else {
            self.fd_table.push(None);
            self.fd_table.len() - 1
        }
    }

    pub(super) fn take_address_space(&mut self) -> Option<MemorySet> {
        self.memory_set.take()
    }
}

impl TaskControlBlock {
    pub fn inner_exclusive_access(&self) -> RefMut<'_, TaskControlBlockInner> {
        self.inner.exclusive_access()
    }
    pub fn new(inode: &easy_fs::Inode) -> Self {
        // memory_set with elf program headers/trampoline/trap context/user stack
        let (memory_set, user_sp, entry_point) = MemorySet::from_elf(inode).expect("load initproc");
        let trap_cx_ppn = memory_set
            .translate(VirtAddr::from(TRAP_CONTEXT).into())
            .unwrap()
            .ppn();
        // alloc a pid and a kernel stack in kernel space
        let pid_handle = pid_alloc().expect("allocate initproc PID");
        let kernel_stack = KernelStack::try_new(&pid_handle).expect("allocate initproc stack");
        let kernel_stack_top = kernel_stack.get_top();
        let task_control_block = Self {
            pid: pid_handle,
            #[cfg(feature = "benchmark")]
            bench_worker: 0,
            #[cfg(feature = "benchmark")]
            bench_id: crate::benchmark::next_identity(),
            #[cfg(feature = "trace")]
            trace: crate::trace::TaskTrace::new(None),
            kernel_stack,
            inner: unsafe {
                UPSafeCell::new(TaskControlBlockInner {
                    name: String::from("initproc"),
                    usage: Default::default(),
                    trap_cx_ppn,
                    base_size: user_sp,
                    task_cx: TaskContext::goto_trap_return(kernel_stack_top),
                    task_status: TaskStatus::Ready,
                    child_wait: None,
                    timer_wait: None,
                    pipe_wait: None,
                    memory_set: Some(memory_set),
                    parent: None,
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: vec![
                        // 0 -> stdin
                        Some(Arc::new(Stdin)),
                        // 1 -> stdout
                        Some(Arc::new(Stdout)),
                        // 2 -> stderr
                        Some(Arc::new(Stdout)),
                    ],
                })
            },
        };
        // prepare TrapContext in user space
        let trap_cx = task_control_block.inner_exclusive_access().get_trap_cx();
        *trap_cx = TrapContext::app_init_context(
            entry_point,
            user_sp,
            KERNEL_SPACE.exclusive_access().token(),
            kernel_stack_top,
            linker_symbol_addr!(trap_handler),
        );
        #[cfg(feature = "trace")]
        task_control_block
            .trace
            .identity(task_control_block.getpid())
            .lifecycle(crate::trace::Kind::Create, 0);
        task_control_block
    }
    pub fn exec(&self, inode: &easy_fs::Inode, name: String) -> Option<()> {
        // memory_set with elf program headers/trampoline/trap context/user stack
        // 先构造新的用户地址空间，加载失败时调用者仍能返回原程序。
        let (memory_set, user_sp, entry_point) = MemorySet::from_elf(inode)?;
        let trap_cx_ppn = memory_set
            .translate(VirtAddr::from(TRAP_CONTEXT).into())
            .unwrap()
            .ppn();

        // **** access current TCB exclusively
        let mut inner = self.inner_exclusive_access();
        // substitute memory_set
        inner.name = name;
        inner.memory_set = Some(memory_set);
        // update trap_cx ppn
        inner.trap_cx_ppn = trap_cx_ppn;
        // initialize trap_cx
        let trap_cx = TrapContext::app_init_context(
            entry_point,
            user_sp,
            KERNEL_SPACE.exclusive_access().token(),
            self.kernel_stack.get_top(),
            linker_symbol_addr!(trap_handler),
        );
        *inner.get_trap_cx() = trap_cx;
        Some(())
    }
    pub fn fork(self: &Arc<TaskControlBlock>) -> Option<Arc<TaskControlBlock>> {
        // 提前为新任务预留队列容量，避免之后唤醒或接管子进程时临时扩容。
        super::reserve_task_slots(super::pid::live_count() + 1)?;
        let mut parent_inner = self.inner_exclusive_access();
        parent_inner.children.try_reserve(1).ok()?;
        let mut name = String::new();
        name.try_reserve_exact(parent_inner.name.len()).ok()?;
        name.push_str(&parent_inner.name);
        let mut new_fd_table = Vec::new();
        new_fd_table.try_reserve_exact(parent_inner.fd_table.len()).ok()?;
        // 父子进程各有一份描述符表，但表项共享文件对象。继承的写端也会影响读者何时收到 EOF。
        new_fd_table.extend(parent_inner.fd_table.iter().cloned());
        let mut task_storage = Arc::try_new_uninit().ok()?;
        // copy user space(include trap context)
        let memory_set = MemorySet::from_existed_user(
            parent_inner.memory_set.as_ref().expect("fork from a zombie"),
        )?;
        let trap_cx_ppn = memory_set
            .translate(VirtAddr::from(TRAP_CONTEXT).into())
            .unwrap()
            .ppn();
        // alloc a pid and a kernel stack in kernel space
        let pid_handle = pid_alloc()?;
        let kernel_stack = KernelStack::try_new(&pid_handle)?;
        let kernel_stack_top = kernel_stack.get_top();
        Arc::get_mut(&mut task_storage).unwrap().write(TaskControlBlock {
            pid: pid_handle,
            #[cfg(feature = "benchmark")]
            bench_worker: crate::benchmark::child(self.getpid()),
            #[cfg(feature = "benchmark")]
            bench_id: crate::benchmark::next_identity(),
            #[cfg(feature = "trace")]
            trace: crate::trace::TaskTrace::new(Some(&self.trace)),
            kernel_stack,
            inner: unsafe {
                UPSafeCell::new(TaskControlBlockInner {
                    name,
                    usage: Default::default(),
                    trap_cx_ppn,
                    base_size: parent_inner.base_size,
                    task_cx: TaskContext::goto_trap_return(kernel_stack_top),
                    task_status: TaskStatus::Ready,
                    child_wait: None,
                    timer_wait: None,
                    pipe_wait: None,
                    memory_set: Some(memory_set),
                    parent: Some(Arc::downgrade(self)),
                    children: Vec::new(),
                    exit_code: 0,
                    fd_table: new_fd_table,
                })
            },
        });
        let task_control_block = unsafe { task_storage.assume_init() };
        // add child
        parent_inner.children.push(task_control_block.clone());
        // modify kernel_sp in trap_cx
        // **** access child PCB exclusively
        let trap_cx = task_control_block.inner_exclusive_access().get_trap_cx();
        trap_cx.kernel_sp = kernel_stack_top;
        // return
        #[cfg(feature = "trace")]
        task_control_block
            .trace
            .identity(task_control_block.getpid())
            .lifecycle(crate::trace::Kind::Create, self.trace.id as i64);
        Some(task_control_block)
    }
    pub fn getpid(&self) -> usize {
        self.pid.0
    }
}

#[derive(Copy, Clone, PartialEq)]
pub enum TaskStatus {
    Ready,
    Running,
    Blocked,
    Zombie,
}
