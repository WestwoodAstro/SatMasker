//! The worker-thread pool for SatMasker's CPU work (tile preparation, tile
//! merging, banding removal, morphology). Its threads run at below-normal
//! priority (Windows) or the "utility" quality of service (macOS) so capture
//! software and other open programs always come first,
//! and it uses at most half the logical cores and never more than 6 (4 in
//! watch mode, where frames arrive minutes apart): beyond that the GPU is the
//! limit, so more threads barely help (26 MP frame on an i9-12900K + RTX 3080:
//! 2.8 s with 4 threads, 2.6 s with 12). Results don't depend on the number
//! of threads: every pixel is computed the same way, in the same order.

/// Threads for a run: half the logical cores, at most 6 (4 in watch mode).
pub fn default_threads(watch: bool) -> usize {
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let half = (cores / 2).max(1);
    half.min(if watch { 4 } else { 6 })
}

/// A pool of `threads` low-priority worker threads. Run work in it with
/// `pool.install(|| ...)`; parallel loops inside then stay in this pool.
pub fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("satmasker-cpu-{i}"))
        .start_handler(|_| lower_current_thread_priority())
        .build()
        .expect("creating the worker thread pool")
}

/// The process priority class from before `lower_process_priority`, or 0
/// when it hasn't been lowered.
#[cfg(windows)]
static SAVED_PRIORITY_CLASS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn GetPriorityClass(process: *mut c_void) -> u32;
        pub fn SetPriorityClass(process: *mut c_void, class: u32) -> i32;
        pub fn GetCurrentThread() -> *mut c_void;
        pub fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }
    pub const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    pub const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
}

#[cfg(target_os = "macos")]
mod mac {
    // libSystem, linked into every macOS program.
    unsafe extern "C" {
        pub fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        pub fn getpriority(which: i32, who: u32) -> i32;
        pub fn setpriority(which: i32, who: u32, prio: i32) -> i32;
    }
    /// <sys/qos.h> QOS_CLASS_UTILITY: work the user started but isn't
    /// waiting on interactively; runs behind interactive programs.
    pub const QOS_CLASS_UTILITY: u32 = 0x11;
    pub const PRIO_PROCESS: i32 = 0;
    /// Nice value for the CPU fallback (0 = normal, 20 = lowest).
    pub const CPU_FALLBACK_NICE: i32 = 10;
}

/// Lower the whole process's priority. Used when the network runs on the
/// CPU: ONNX Runtime's own threads then do the heaviest work, and this keeps
/// them behind other programs too. Returns true if it was lowered now.
///
/// Windows: below-normal priority class; `restore_process_priority` puts
/// the previous class back. macOS: nice value 10. A regular (non-admin)
/// program can't raise its priority again once lowered, so on macOS it stays
/// lowered until SatMasker quits. That should practically never happen
/// there: Apple Silicon always has CoreML.
pub fn lower_process_priority() -> bool {
    #[cfg(windows)]
    {
        use std::sync::atomic::Ordering;
        if SAVED_PRIORITY_CLASS.load(Ordering::SeqCst) != 0 {
            return false;
        }
        // SAFETY: GetCurrentProcess returns a pseudo-handle for this process,
        // valid for these calls.
        unsafe {
            let p = win::GetCurrentProcess();
            let previous = win::GetPriorityClass(p);
            if previous == 0 || previous == win::BELOW_NORMAL_PRIORITY_CLASS {
                return false;
            }
            if win::SetPriorityClass(p, win::BELOW_NORMAL_PRIORITY_CLASS) != 0 {
                SAVED_PRIORITY_CLASS.store(previous, Ordering::SeqCst);
                return true;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: plain libc calls on this process (who = 0).
        unsafe {
            if mac::getpriority(mac::PRIO_PROCESS, 0) >= mac::CPU_FALLBACK_NICE {
                return false; // already at least this low
            }
            return mac::setpriority(mac::PRIO_PROCESS, 0, mac::CPU_FALLBACK_NICE) == 0;
        }
    }
    #[allow(unreachable_code)]
    false
}

/// Put back the priority from before `lower_process_priority` (whatever it
/// was, so a priority the user set is kept). No-op if it wasn't lowered, and
/// on macOS (see `lower_process_priority`).
pub fn restore_process_priority() {
    #[cfg(windows)]
    {
        use std::sync::atomic::Ordering;
        let previous = SAVED_PRIORITY_CLASS.swap(0, Ordering::SeqCst);
        if previous != 0 {
            // SAFETY: as in lower_process_priority.
            unsafe {
                win::SetPriorityClass(win::GetCurrentProcess(), previous);
            }
        }
    }
}

/// Lower the calling thread's priority: below normal on Windows, the
/// "utility" quality of service on macOS. Elsewhere it is left as is.
pub fn lower_current_thread_priority() {
    #[cfg(windows)]
    {
        // SAFETY: GetCurrentThread returns a pseudo-handle for this thread,
        // valid for the call; SetThreadPriority only reads it.
        unsafe {
            win::SetThreadPriority(win::GetCurrentThread(), win::THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: changes only the calling thread's own QoS class.
        unsafe {
            mac::pthread_set_qos_class_self_np(mac::QOS_CLASS_UTILITY, 0);
        }
    }
}
