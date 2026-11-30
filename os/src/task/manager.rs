//!Implementation of [`TaskManager`]
//! 提供任务入队和选取入口，由 MLFQ 管理就绪队列。
use super::mlfq::{MlfqScheduler, QueuePosition};
use super::TaskControlBlock;
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use lazy_static::*;

/// 任务管理器。
pub struct TaskManager {
    mlfq: MlfqScheduler,
}

impl TaskManager {
    ///Creat an empty TaskManager
    pub fn new() -> Self {
        Self {
            mlfq: MlfqScheduler::new(),
        }
    }
    ///新任务加入队列，Q0队尾
    fn add(&mut self, task: Arc<TaskControlBlock>) {
        self.requeue(task, QueuePosition::Back);
    }
    /// 按任务层级和指定位置重新入队
    fn requeue(&mut self, task: Arc<TaskControlBlock>, position: QueuePosition) {
        self.mlfq.enqueue(task, position);
    }
    /// 从最高优先级的非空队列取出队首任务
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.mlfq.fetch()
    }
}

lazy_static! {
    /// TASK_MANAGER instance through lazy_static!
    pub static ref TASK_MANAGER: UPSafeCell<TaskManager> =
        unsafe { UPSafeCell::new(TaskManager::new()) };
}

/// Add process to ready queue
pub fn add_task(task: Arc<TaskControlBlock>) {
    //trace!("kernel: TaskManager::add_task");
    TASK_MANAGER.exclusive_access().add(task);
}

pub(super) fn requeue_task(task: Arc<TaskControlBlock>, position: QueuePosition) {
    TASK_MANAGER.exclusive_access().requeue(task, position);
}

pub(super) fn boost_ready_tasks(now: usize) -> bool {
    TASK_MANAGER.exclusive_access().mlfq.boost(now)
}

pub(super) fn has_higher_ready(level: usize) -> bool {
    TASK_MANAGER.exclusive_access().mlfq.has_higher_ready(level)
}

/// Take a process out of the ready queue
pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    //trace!("kernel: TaskManager::fetch_task");
    TASK_MANAGER.exclusive_access().fetch()
}
