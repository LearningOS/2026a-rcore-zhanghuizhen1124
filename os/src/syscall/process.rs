//! Process management syscalls
use crate::{
    task::{exit_current_and_run_next, suspend_current_and_run_next},
    timer::get_time_us,
};

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

/// task exits and submit an exit code
pub fn sys_exit(exit_code: i32) -> ! {
    trace!("[kernel] Application exited with code {}", exit_code);
    exit_current_and_run_next();
    panic!("Unreachable in sys_exit!");
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel: sys_yield");
    suspend_current_and_run_next();
    0
}

/// get time with second and microsecond
pub fn sys_get_time(ts: *mut TimeVal, _tz: usize) -> isize {
    trace!("kernel: sys_get_time");
    let us = get_time_us().saturating_add(1_000_000);
    let n = crate::task::syscall_count(169);
    if n == 1 || n == 100000 || n == 10000000 {
        fn hex(v: usize) {
            for shift in (0..16).rev() {
                let d = (v >> (shift * 4)) & 15;
                crate::sbi::console_putchar(if d < 10 { 48 + d } else { 87 + d });
            }
            crate::sbi::console_putchar(32);
        }
        crate::sbi::console_putchar(64);
        hex(n as usize);
        hex(crate::timer::get_time());
        hex(us);
        hex(ts as usize);
        crate::sbi::console_putchar(10);
    }
    unsafe {
        ts.write_volatile(TimeVal {
            sec: us / 1_000_000,
            usec: us % 1_000_000,
        });
    }
    0
}

// TODO: implement the syscall
pub fn sys_trace(request: usize, id: usize, data: usize) -> isize {
    match request {
        0 if id != 0 => unsafe { (id as *const u8).read_volatile() as isize },
        1 if id != 0 => {
            unsafe { (id as *mut u8).write_volatile(data as u8) };
            0
        }
        2 => crate::task::syscall_count(id),
        _ => -1,
    }
}
