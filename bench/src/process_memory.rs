//! OS process-memory counters behind the two memory budgets of DESIGN.md 3
//! ("空闲内存 RSS < 150MB" and "挂起仓库成本 ≤ 10MB per non-active repo").
//!
//! DESIGN.md D37 fixes the counter for each supported platform, because "空闲
//! 内存" is only comparable across runs when it names one quantity:
//! - Windows: `K32GetProcessMemoryInfo`'s `PROCESS_MEMORY_COUNTERS_EX`
//!   `PrivateUsage` — pages committed to the process and not shareable
//!   (private RAM plus pagefile), the memory the process cannot hand back
//!   without freeing memory. Working-set readings would shrink whenever the OS
//!   trims idle pages, turning the same code into a passing or failing run at
//!   random.
//! - Linux: field 2 (`resident`, in pages) of `/proc/<pid>/statm`, scaled by
//!   the OS page size from `sysconf(_SC_PAGESIZE)` — the CI gate runs there,
//!   where there is no PrivateUsage and resident pages are the closest procfs
//!   reading (procfs(5) documents statm's fields in page units).
//! - Anywhere else (macOS included) there is no counter and the function
//!   returns `None`; the caller must print an `unsupported` row and exit 1.
//!   An honest failure is the only acceptable outcome on an unmeasurable
//!   platform — a silently-passing measurement is the worst one.

/// Private memory of the current process, in bytes; `None` where the OS does
/// not expose the D37 counter through this module.
pub fn self_private_usage() -> Option<u64> {
    process_private_usage(SelfProcess)
}

/// Private memory of another live process (the `rss` child), in bytes.
pub fn child_private_usage(pid: u32) -> Option<u64> {
    process_private_usage(Other(pid))
}

/// Ask the OS to return this process's freed-but-retained memory before the
/// next sample, so a baseline starts from a comparable floor. The call means
/// something different per platform and the measurement direction depends on
/// which counter each platform reads:
/// - Windows (`K32EmptyWorkingSet`): trims the working set, but the D37
///   counter is `PrivateUsage` (commit charge), which the trim does not shrink
///   — the baseline stays at the committed floor and any residual error in the
///   peak-minus-baseline delta errs conservative (upward).
/// - glibc Linux (`malloc_trim(0)`): the D37 counter is the resident set, so
///   this is the one trim that actually lowers the number — it hands the warm
///   pass's freed heap pages back to the OS instead of letting them inflate
///   the baseline. Without it the resident baseline keeps every page glibc
///   retained after free and the delta is biased DOWNWARD, hiding true
///   per-repo growth toward a fake pass; this call is what makes the Linux CI
///   gate honest rather than optimistic.
/// - Anywhere else (macOS, musl): no-op. On a resident-set platform a no-op
///   leaves the downward bias described above in place, so there the delta is
///   only a lower bound; the call site says so. This is a stabilization hint
///   around the D37 counters, not the quantity the budgets are written
///   against.
pub fn trim_working_set() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // Best-effort by contract: the API either trims the pages or leaves
        // the process untouched; neither outcome invalidates the measurement.
        // The pseudo-handle is always valid for the current process.
        unsafe {
            K32EmptyWorkingSet(GetCurrentProcess());
        }
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // glibc's malloc_trim(0) walks the heap and madvises free tails back
        // (malloc(3)); best-effort by the same contract as the Windows call —
        // the return value counts freed bytes, and zero freed changes no
        // conclusion. Not available on musl, hence the target_env gate.
        unsafe {
            libc::malloc_trim(0);
        }
    }
}

/// Marker selecting "this process" versus "the process with this pid".
enum Source {
    SelfProcess,
    Other(u32),
}
use Source::{Other, SelfProcess};

fn process_private_usage(source: Source) -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
        };
        // The `cb` field is the API's version check: the kernel only fills the
        // structure when the caller declares its exact size (MSDN,
        // PROCESS_MEMORY_COUNTERS). Only the EX variant carries PrivateUsage.
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let handle = match source {
            // Pseudo-handle owned by the OS, must never be closed. windows-sys
            // 0.61 marks the intrinsic unsafe; the documented value is an
            // always-valid pseudo-handle, so no UB is possible here.
            SelfProcess => unsafe { GetCurrentProcess() },
            // GetProcessMemoryInfo documents PROCESS_QUERY_INFORMATION +
            // PROCESS_VM_READ as the required access; the target is always our
            // own spawned child, so OpenProcess succeeds without elevation.
            Other(pid) => unsafe {
                OpenProcess(
                    PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
                    0,
                    // std hands u32 pids around on Windows; u32 is the OS type.
                    pid,
                )
            },
        };
        if handle.is_null() {
            return None;
        }
        let ok = unsafe {
            // The EX variant is a strict superset of the base structure; the
            // cb field tells the kernel which layout to write.
            K32GetProcessMemoryInfo(
                handle,
                &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX
                    as *mut windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS,
                counters.cb,
            )
        };
        if !matches!(source, SelfProcess) {
            unsafe {
                CloseHandle(handle);
            }
        }
        // Zero-return means the handle died between open and query (the child
        // exited) or the access check failed; either way there is no number.
        if ok == 0 {
            None
        } else {
            Some(counters.PrivateUsage as u64)
        }
    }
    #[cfg(target_os = "linux")]
    {
        let pid = match source {
            SelfProcess => std::process::id(),
            Other(pid) => pid,
        };
        // statm's second whitespace-separated field is the resident set in
        // pages (procfs(5)); reading it is a single small file read, no
        // process handle or privileges needed — it works for a child by pid.
        let text = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        let resident_pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
        // The page size is an OS property, never a constant here: sysconf is
        // the portable source of truth (-1 on failure — no honest number).
        let page_bytes = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
            .ok()
            .filter(|n| *n > 0)?;
        resident_pages.checked_mul(page_bytes)
    }
    // Everything else (macOS included): D37 fixes the counter for Windows
    // (PrivateUsage) and Linux (statm resident pages) only; no counter is
    // implemented for any other target, so the caller prints the row
    // `unsupported` and exits 1. Per D37 an explicit non-passing is the only
    // acceptable shape when the platform cannot measure the budget — a silent
    // pass is the worst outcome. (An earlier note here claimed the macOS
    // `proc_pidinfo` had been removed from `libc` in 0.2.144; that was false
    // — the symbol is present in the Apple module of the locked libc — and a
    // false technical claim is no rationale. A macOS counter, if it is ever
    // added, must be a quantity D37 registers for that platform first.)
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = source;
        None
    }
}
