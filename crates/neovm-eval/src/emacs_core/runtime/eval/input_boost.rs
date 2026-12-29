//! A fast CPU while the user interacts.
//!
//! The scheduler starts a thread that has been asleep on a slow core at a low
//! clock and speeds it up only as it keeps running. Input is answered in bursts
//! of a few milliseconds, so after every pause the first commands would run
//! several times slower than the ones that follow.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// Long enough to stay fast between one key or wheel turn and the next.
const HOLD: Duration = Duration::from_secs(2);

thread_local! {
    /// When input last arrived, while the calling thread asks the scheduler
    /// for full speed.
    static LAST_INPUT: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub(super) fn input_arrived() {
    if LAST_INPUT.replace(Some(Instant::now())).is_none() {
        request_full_speed(true);
    }
}

/// Give the speed back once the user has paused, so timers and process output
/// are handled at whatever clock saves power.
pub(super) fn settle() {
    if LAST_INPUT.get().is_some_and(|at| at.elapsed() > HOLD) {
        LAST_INPUT.set(None);
        request_full_speed(false);
    }
}

/// `libc::sched_attr` ends where the kernel's block added utilization clamps.
#[cfg(target_os = "linux")]
#[repr(C)]
struct ClampedSchedAttr {
    base: libc::sched_attr,
    util_min: u32,
    util_max: u32,
}

/// Kernels without utilization clamping refuse the request, which changes
/// nothing for them.
#[cfg(target_os = "linux")]
fn request_full_speed(on: bool) {
    const FULL: u32 = 1024;
    // SAFETY: `sched_getscheduler` and `sched_setattr` on the calling thread,
    // with an initialized attribute block of the size it declares.
    unsafe {
        let mut attr: ClampedSchedAttr = std::mem::zeroed();
        attr.base.size = std::mem::size_of::<ClampedSchedAttr>() as u32;
        let policy = libc::sched_getscheduler(0);
        if policy < 0 {
            return;
        }
        // The kernel ignores RESET_ON_FORK next to KEEP_POLICY; without it every
        // program started during a boost would keep the boost for life.
        attr.base.sched_policy = (policy & !libc::SCHED_RESET_ON_FORK) as u32;
        attr.base.sched_flags = (libc::SCHED_FLAG_RESET_ON_FORK
            | libc::SCHED_FLAG_KEEP_PARAMS
            | libc::SCHED_FLAG_UTIL_CLAMP_MIN) as u64;
        attr.util_min = if on { FULL } else { 0 };
        libc::syscall(libc::SYS_sched_setattr, 0, &raw const attr, 0);
    }
}

#[cfg(not(target_os = "linux"))]
fn request_full_speed(_on: bool) {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn requested_speed() -> u32 {
        // SAFETY: `sched_getattr` on the calling thread into a block of the
        // size it is given.
        unsafe {
            let mut attr: ClampedSchedAttr = std::mem::zeroed();
            let size = std::mem::size_of::<ClampedSchedAttr>() as u32;
            let rc = libc::syscall(libc::SYS_sched_getattr, 0, &raw mut attr, size, 0);
            assert_eq!(rc, 0);
            attr.util_min
        }
    }

    #[test]
    fn input_raises_the_speed_until_the_user_pauses() {
        std::thread::spawn(|| {
            settle();
            assert_eq!(requested_speed(), 0);
            input_arrived();
            if requested_speed() == 0 {
                eprintln!("skipped: this kernel has no utilization clamping");
                return;
            }
            settle();
            assert_eq!(requested_speed(), 1024);
            let inherited = std::thread::spawn(requested_speed).join().unwrap();
            assert_eq!(inherited, 0, "programs started meanwhile stay unboosted");

            LAST_INPUT.set(Instant::now().checked_sub(HOLD * 2));
            settle();
            assert_eq!(requested_speed(), 0);
        })
        .join()
        .unwrap();
    }
}
