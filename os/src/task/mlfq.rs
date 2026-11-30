//! 管理三级就绪队列、优先级检查和全局提升。

use super::TaskControlBlock;
use crate::timer::get_time_us;
use alloc::{collections::VecDeque, sync::Arc};

/// Q0、Q1、Q2 的时间片和配额，单位为微秒。
pub(super) const TIME_SLICE_US: [usize; 3] = [10_000, 20_000, 40_000];
const BOOST_INTERVAL_US: usize = 200_000;

/// 任务在同层队列中的插入位置。
pub(super) enum QueuePosition {
    Front,
    Back,
}

/// MLFQ 调度器。
pub(super) struct MlfqScheduler {
    // 下标越小，优先级越高。
    ready_queue: [VecDeque<Arc<TaskControlBlock>>; TIME_SLICE_US.len()],
    last_boost_us: usize,
}

impl MlfqScheduler {
    pub(super) fn new() -> Self {
        Self {
            ready_queue: core::array::from_fn(|_| VecDeque::new()),
            last_boost_us: get_time_us(),
        }
    }

    //任务插入队列（选择队列和插入位置）
    pub(super) fn enqueue(&mut self, task: Arc<TaskControlBlock>, position: QueuePosition) {
        let level = task.inner_exclusive_access().level;
        let queue = &mut self.ready_queue[level];
        match position {
            QueuePosition::Front => queue.push_front(task),
            QueuePosition::Back => queue.push_back(task),
        }
    }

    //取最高优先级的非空队列队首任务
    pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.ready_queue.iter_mut().find_map(VecDeque::pop_front)
    }

    /// 检查比当前层优先级更高的队列。
    pub(super) fn has_higher_ready(&self, level: usize) -> bool {
        self.ready_queue[..level].iter().any(|queue| !queue.is_empty())
    }

    /// 按系统经过时间提升就绪任务，返回本轮是否执行了提升。
    pub(super) fn boost(&mut self, now: usize) -> bool {
        if now.saturating_sub(self.last_boost_us) < BOOST_INTERVAL_US {
            return false;
        }

        // Q0 原有任务保持顺序和余额，低层任务按 Q2、Q1 的顺序追加。
        for level in (1..self.ready_queue.len()).rev() {
            while let Some(task) = self.ready_queue[level].pop_front() {
                task.inner_exclusive_access().reset_mlfq_level(0);
                debug!("[mlfq] boost pid={} from={}", task.getpid(), level);
                self.ready_queue[0].push_back(task);
            }
        }
        self.last_boost_us = now;
        true
    }
}
