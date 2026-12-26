//! Process management syscalls
use crate::task::{change_program_brk, exit_current_and_run_next, suspend_current_and_run_next};

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

/// task exits and submit an exit code
pub fn sys_exit(_exit_code: i32) -> ! {
    trace!("kernel: sys_exit");
    exit_current_and_run_next();
    panic!("Unreachable in sys_exit!");
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel: sys_yield");
    suspend_current_and_run_next();
    0
}

/// Write the current time to user memory, including when it crosses a page.
pub fn sys_get_time(ts: *mut TimeVal, _tz: usize) -> isize {
    let token = crate::task::current_user_token();
    let us = crate::timer::get_time_us();
    let values = [us / 1_000_000, us % 1_000_000];
    let bytes = unsafe { core::slice::from_raw_parts(values.as_ptr() as *const u8, core::mem::size_of_val(&values)) };
    let mut targets = alloc::vec::Vec::new();
    for i in 0..bytes.len() {
        let addr = match (ts as usize).checked_add(i) { Some(a) => a, None => return -1 };
        match crate::mm::user_byte_ptr(token, addr, true) {
            Some(ptr) => targets.push(ptr),
            None => return -1,
        }
    }
    for (ptr, byte) in targets.into_iter().zip(bytes.iter()) {
        unsafe { ptr.write(*byte); }
    }
    0
}

pub fn sys_trace(request: usize, id: usize, data: usize) -> isize {
    if request == 2 { return crate::task::syscall_count(id); }
    if request > 1 { return -1; }
    let token = crate::task::current_user_token();
    match crate::mm::user_byte_ptr(token, id, request == 1) {
        Some(ptr) if request == 0 => unsafe { ptr.read() as isize },
        Some(ptr) => { unsafe { ptr.write(data as u8); } 0 },
        None => -1,
    }
}

pub fn sys_mmap(start: usize, len: usize, prot: usize) -> isize {
    if crate::task::with_current_memory(|m| m.map_user_range(start, len, prot)) { 0 } else { -1 }
}

pub fn sys_munmap(start: usize, len: usize) -> isize {
    if crate::task::with_current_memory(|m| m.unmap_user_range(start, len)) { 0 } else { -1 }
}

/// change data segment size
pub fn sys_sbrk(size: i32) -> isize {
    trace!("kernel: sys_sbrk");
    if let Some(old_brk) = change_program_brk(size) {
        old_brk as isize
    } else {
        -1
    }
}
