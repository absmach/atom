//! What Proton holds of the machine's memory: Studio stays open for days.

/// Have the memory many records took go back to the system: glibc keeps
/// what is freed.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it takes no pointer, and may be called at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}
