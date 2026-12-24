#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    Create,
    Ready,
    Dispatch,
    Preempt,
    Yield,
    Block,
    Wakeup,
    Sleep,
    SleepWake,
    SleepReturn,
    PipeCreate,
    PipeReadBlock,
    PipeWriteBlock,
    PipeWake,
    PipeClose,
    PipeIo,
    PipeFree,
    #[cfg(feature = "mlfq-aging")]
    WaitWake,
    Mark,
    #[cfg(feature = "mlfq")]
    Demote,
    #[cfg(feature = "mlfq-aging")]
    Promote,
    Exit,
    Reap,
}

// 导出使用显式事件名称，解析不依赖受编译特性影响的枚举序号。
impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Create => "CREATE",
            Self::Ready => "READY",
            Self::Dispatch => "DISPATCH",
            Self::Preempt => "PREEMPT",
            Self::Yield => "YIELD",
            Self::Block => "BLOCK",
            Self::Wakeup => "WAKEUP",
            Self::Sleep => "SLEEP",
            Self::SleepWake => "SLEEP_WAKE",
            Self::SleepReturn => "SLEEP_RETURN",
            Self::PipeCreate => "PIPE_CREATE",
            Self::PipeReadBlock => "PIPE_READ_BLOCK",
            Self::PipeWriteBlock => "PIPE_WRITE_BLOCK",
            Self::PipeWake => "PIPE_WAKE",
            Self::PipeClose => "PIPE_CLOSE",
            Self::PipeIo => "PIPE_IO",
            Self::PipeFree => "PIPE_FREE",
            #[cfg(feature = "mlfq-aging")]
            Self::WaitWake => "WAIT_WAKE",
            Self::Mark => "MARK",
            #[cfg(feature = "mlfq")]
            Self::Demote => "DEMOTE",
            #[cfg(feature = "mlfq-aging")]
            Self::Promote => "PROMOTE",
            Self::Exit => "EXIT",
            Self::Reap => "REAP",
        }
    }
}

#[derive(Clone, Copy)]
#[repr(i64)]
pub(crate) enum Cause {
    #[cfg(not(feature = "mlfq"))]
    RoundRobinTick = 1,
    #[cfg(feature = "mlfq")]
    BudgetExhausted = 2,
    #[cfg(feature = "mlfq")]
    HigherPriority = 3,
}

#[derive(Clone, Copy)]
pub(crate) enum QueueEvent {
    Ready(usize),
    #[cfg(feature = "mlfq-aging")]
    WaitWake {
        outcome: WaitWakeDecision,
        remaining: usize,
    },
    #[cfg(feature = "mlfq")]
    Demote {
        from: usize,
        to: usize,
    },
    #[cfg(feature = "mlfq-aging")]
    Promote {
        from: usize,
    },
}

#[cfg(feature = "mlfq-aging")]
#[derive(Clone, Copy)]
#[repr(i64)]
pub(crate) enum WaitWakeDecision {
    Granted = 1,
    FairnessSkip = 2,
    Consumed = 3,
    Cancelled = 4,
}

// time 使用硬件时钟计数，结合导出头的 hz 换算时间。
// task 是独立递增的任务标识，用于区分 PID 回收后的不同任务。
#[derive(Clone, Copy)]
pub(super) struct Event {
    pub(super) seq: usize,
    pub(super) time: usize,
    pub(super) pid: usize,
    pub(super) task: usize,
    pub(super) kind: Kind,
    pub(super) level: usize,
    // 附加参数由事件种类解释，例如抢占原因、队列变化或应用标记。
    pub(super) arg0: i64,
    pub(super) arg1: usize,
}

impl Event {
    #[cfg(feature = "trace-wide")]
    pub(super) const EMPTY: Self = Self {
        seq: 0,
        time: 0,
        pid: 0,
        task: 0,
        kind: Kind::Create,
        level: 0,
        arg0: 0,
        arg1: 0,
    };
}
