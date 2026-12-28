//! What Proton holds of the machine's memory: Studio stays open for days.

/// Have the memory many records took go back to the system: glibc keeps
/// what is freed.
pub(crate) fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it takes no pointer, and may be called at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Have threads share the heaps they take memory from. glibc gives nearly each
/// its own, and keeps in all of them what a proof or a page once took: half of
/// what Studio held after some use. For before the threads start.
pub fn share_heaps() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it takes no pointer, and may be called at any time.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}
