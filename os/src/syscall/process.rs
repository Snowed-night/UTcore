//! Process management syscalls
//! 提供进程、匿名内存映射和调度优先级的系统调用。
use alloc::sync::Arc;

use crate::{
    loader::get_app_data_by_name,
    mm::{read_user_cstr, translated_refmut},
    task::{
        add_task, current_task, current_user_token, exit_current_and_run_next,
        suspend_current_and_run_next, TaskControlBlock,
    },
};

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

/// Maximum bytes to scan for a program name, including the NUL terminator.
const MAX_PATH_LEN: usize = 256;

/// task exits and submit an exit code
pub fn sys_exit(exit_code: i32) -> ! {
    trace!("kernel:pid[{}] sys_exit", current_task().unwrap().pid.0);
    exit_current_and_run_next(exit_code);
    panic!("Unreachable in sys_exit!");
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel:pid[{}] sys_yield", current_task().unwrap().pid.0);
    suspend_current_and_run_next();
    0
}

pub fn sys_getpid() -> isize {
    trace!("kernel: sys_getpid pid:{}", current_task().unwrap().pid.0);
    current_task().unwrap().pid.0 as isize
}

pub fn sys_fork() -> isize {
    trace!("kernel:pid[{}] sys_fork", current_task().unwrap().pid.0);
    let current_task = current_task().unwrap();
    let new_task = current_task.fork();
    let new_pid = new_task.pid.0;
    // modify trap context of new_task, because it returns immediately after switching
    let trap_cx = new_task.inner_exclusive_access().get_trap_cx();
    // we do not have to move to next instruction since we have done it before
    // for child process, fork returns 0
    trap_cx.x[10] = 0;
    // add new task to scheduler
    add_task(new_task);
    new_pid as isize
}

pub fn sys_exec(path: *const u8) -> isize {
    trace!("kernel:pid[{}] sys_exec", current_task().unwrap().pid.0);
    let Some(path) = read_user_cstr(current_user_token(), path, MAX_PATH_LEN) else {
        return -1;
    };
    if let Some(data) = get_app_data_by_name(path.as_str()) {
        let task = current_task().unwrap();
        task.exec(data);
        0
    } else {
        -1
    }
}

/// If there is not a child process whose pid is same as given, return -1.
/// Else if there is a child process but it is still running, return -2.
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32) -> isize {
    trace!("kernel::pid[{}] sys_waitpid [{}]", current_task().unwrap().pid.0, pid);
    let task = current_task().unwrap();
    // find a child process

    // ---- access current PCB exclusively
    let mut inner = task.inner_exclusive_access();
    if !inner
        .children
        .iter()
        .any(|p| pid == -1 || pid as usize == p.getpid())
    {
        return -1;
        // ---- release current PCB
    }
    let pair = inner.children.iter().enumerate().find(|(_, p)| {
        // ++++ temporarily access child PCB exclusively
        p.inner_exclusive_access().is_zombie() && (pid == -1 || pid as usize == p.getpid())
        // ++++ release child PCB
    });
    if let Some((idx, _)) = pair {
        let child = inner.children.remove(idx);
        // confirm that child will be deallocated after being removed from children list
        assert_eq!(Arc::strong_count(&child), 1);
        let found_pid = child.getpid();
        // ++++ temporarily access child PCB exclusively
        let exit_code = child.inner_exclusive_access().exit_code;
        // ++++ release child PCB
        *translated_refmut(inner.memory_set.token(), exit_code_ptr) = exit_code;
        found_pid as isize
    } else {
        -2
    }
    // ---- release current PCB automatically
}

/// Write seconds and microseconds to user memory.
pub fn sys_get_time(ts: *mut TimeVal, _tz: usize) -> isize {
    let micros = crate::timer::get_time_us();
    let mut bytes = [0; core::mem::size_of::<TimeVal>()];
    let word = core::mem::size_of::<usize>();
    bytes[..word].copy_from_slice(&(micros / 1_000_000).to_ne_bytes());
    bytes[word..].copy_from_slice(&(micros % 1_000_000).to_ne_bytes());

    if crate::mm::copy_to_user(current_user_token(), ts as usize, &bytes) {
        0
    } else {
        -1
    }
}

/// Map anonymous user pages.
/// 在指定的空闲虚拟地址范围建立映射，并指定读、写、执行权限。
pub fn sys_mmap(start: usize, len: usize, prot: usize) -> isize {
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    if inner.memory_set.mmap(start, len, prot) {
        0
    } else {
        -1
    }
}

/// Unmap anonymous user pages.
pub fn sys_munmap(start: usize, len: usize) -> isize {
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    if inner.memory_set.munmap(start, len) {
        0
    } else {
        -1
    }
}

/// change data segment size
pub fn sys_sbrk(size: i32) -> isize {
    trace!("kernel:pid[{}] sys_sbrk", current_task().unwrap().pid.0);
    if let Some(old_brk) = current_task().unwrap().change_program_brk(size) {
        old_brk as isize
    } else {
        -1
    }
}

/// Create a child process from an embedded executable.
/// 从内置 ELF 创建子进程并加入进程运行就绪队列。
pub fn sys_spawn(path: *const u8) -> isize {
    let Some(name) = read_user_cstr(current_user_token(), path, MAX_PATH_LEN) else {
        return -1;
    };
    let Some(elf) = get_app_data_by_name(&name) else {
        return -1;
    };

    let parent = current_task().unwrap();
    let child = Arc::new(TaskControlBlock::new(elf));
    let pid = child.getpid();
    child.inner_exclusive_access().parent = Some(Arc::downgrade(&parent));
    parent
        .inner_exclusive_access()
        .children
        .push(Arc::clone(&child));
    add_task(child);
    pid as isize
}

/// 写入当前进程的原 Stride 权重，保留系统调用接口。
/// MLFQ 按队列层级和剩余配额调度。
pub fn sys_set_priority(priority: isize) -> isize {
    if priority < 2 {
        return -1;
    }
    current_task().unwrap().inner_exclusive_access().priority = priority as u64;
    priority
}
