//! Background work yields to the frame.

/// Run the calling thread below normal priority. Work that is not wanted this
/// frame (preparing a map, moving a town's ground) calls this first, so the
/// frame's own threads are not left waiting behind it when every core is busy.
/// It does nothing where the system gives no such control.
pub fn lower_thread_priority() {
    #[cfg(windows)]
    // SAFETY: both calls only read the calling thread's own pseudo-handle.
    unsafe {
        use winapi::um::{processthreadsapi, winbase};
        processthreadsapi::SetThreadPriority(
            processthreadsapi::GetCurrentThread(),
            winbase::THREAD_PRIORITY_BELOW_NORMAL as i32,
        );
    }
}
