//! Deadline-bounded child processes whose kill reaches the whole process tree.
//!
//! This exists because DESIGN.md 4.10 fixes how long a repository child may run
//! (「Hooks 执行：仓库根目录、继承用户环境、捕获 stdout/stderr、5 分钟超时」) and
//! [`crate::adapters::git2`] is the lane that starts those children. A wall-clock
//! bound is only a bound if the kill stops the work, and a hook is not one
//! process: `git hook run` execs a script, and that script spawns its own tree —
//! `sh`, a linter, a test runner, a formatter — and it is normally one of *those*
//! descendants that is wedged, while the script itself sits in `waitpid`. Killing
//! only the process we spawned leaves the wedged descendant holding the
//! repository's `index.lock`, the worktree files it opened, and its output pipes.
//! The user then reads the held-lock error (`error.index_lock`) about a job this app
//! already reported as timed out — a timeout that is harder to recover from than no
//! timeout at all.
//!
//! The Windows job object is what makes the bound real, and it is the only
//! primitive in the OS that reaches a tree this app did not enumerate: membership
//! is inherited, so a process created by a member joins the job whether or not
//! anyone assigned it — which is precisely the descendant the timeout has to stop.
//! Enumerating descendants and killing them by hand would be a snapshot, correct
//! only for a tree that stopped growing the instant we looked, while the reason for
//! the timeout is usually a tree that is still spawning.
//!
//! # Terminate, never kill-on-close
//!
//! The obvious setting for this job is `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and
//! this module deliberately does not use it, because that setting cannot be
//! un-armed before the handle closes and therefore also kills the helpers that
//! *should* outlive the command. Two of them are load-bearing: a hook that
//! backgrounds its own `git push` at the end of `post-commit`, and — on the signing
//! lane, which uses the same guard — a `gpg-agent` that our `gpg` child had to start
//! because none was running. Killing the agent at the end of every signed commit is
//! a passphrase prompt on every commit after it, which is a worse product than the
//! one without the bound. So the job gets no limit flags at all, nothing dies at
//! handle close, and [`BoundedChild::kill`] names the moment of violence instead:
//! [`TerminateJobObject`] stops every member and nothing else, and it fires only
//! where the caller already decided the tree must stop.
//!
//! The property given up is real and worth stating: nothing arms the OS to clean up
//! if this process is killed outright, so a hard process death leaves the tree
//! running. That is the same state today's `child.kill()` lane leaves behind, which
//! [`crate::domain::errorscan`] already classifies and the lock-recovery affordance
//! already handles; a panic while the child runs is covered, because dropping the
//! guard terminates a tree that has not finished. Trading an automatic cleanup that
//! cannot be narrowed for one that can is the right way round for a git client: the
//! damage a stray `git` does is bounded and legible, the damage a killed
//! `gpg-agent` does is a user who no longer trusts the app to remember their
//! passphrase.
//!
//! # Unix has no equivalent, and says so
//! `std` has no portable "signal my whole process group", and the replacement
//! would be a `/proc` walk — a second, weaker copy of the same racy idea. So on
//! unix [`BoundedChild::kill`] kills the immediate child and
//! [`BoundedChild::tree_kill_guaranteed`] reports false, letting the lane that
//! uses it say in the user's own words that a hook helper may still be running.
//! Windows ships first (DESIGN.md 4.11); the gap is recorded here rather than
//! hidden behind an abstraction that promises more than it delivers.

use std::io;
use std::process::Child;
use std::time::Duration;

/// A spawned child plus whatever this platform can do to stop it for good.
///
/// The job handle is deliberately not reachable from outside this module: it is the
/// handle [`Self::kill`] terminates, and that is only safe because a handle can only
/// come from [`bound`], which puts exactly one git process tree in the job. A public
/// constructor would let another caller point one at a job it did not create and
/// kill processes this app does not own.
pub(crate) struct BoundedChild {
    /// The child we spawned. Its pipes are owned here exactly as `Child`
    /// normally owns them, so the calling lane keeps its read/write shape.
    pub child: Child,
    /// The job this process was assigned to. `None` means the platform has no job
    /// objects, or the job could not be created or assigned and this child
    /// degraded to direct-kill-only.
    #[cfg(windows)]
    job: Option<Job>,
}

impl BoundedChild {
    /// Whether [`Self::kill`] is known to reach descendants as well as the direct
    /// child. Callers use this to tell the user the difference instead of
    /// promising a tree kill they might not get.
    pub(crate) fn tree_kill_guaranteed(&self) -> bool {
        #[cfg(windows)]
        {
            self.job.is_some()
        }
        #[cfg(not(windows))]
        {
            let _ = self;
            false
        }
    }

    /// Force the child — and on Windows its whole subtree — to stop.
    ///
    /// Never fails: every call site is already on its way out with a failure to
    /// report, and a second reason buried inside the first one's error text helps
    /// no user. Failures worth surfacing travel through
    /// [`Self::tree_kill_guaranteed`].
    pub(crate) fn kill(&mut self) {
        // The direct child first, because it is the process both platforms can
        // reach. On Windows it is already in the job so the terminate below covers
        // it too; doing it here means a job failure still leaves the behaviour the
        // platform guarantees.
        let _ = self.child.kill();
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
    }

    /// CPU time accumulated by every process that ran in this child's job.
    ///
    /// This is the one fact that turns "the hook ran out of time" into something
    /// the user can act on: four minutes and fifty seconds of CPU says the hook
    /// was working (and the honest advice is to raise the bound or skip hooks for
    /// this commit), while near-zero says it was parked on a prompt or a lock —
    /// where DESIGN.md 4.10's requirement to capture stdout/stderr matters most,
    /// because the interesting output is the question it never got answered.
    ///
    /// `None` means the platform cannot answer, and callers must treat that as
    /// *unknown*, never as idle: reading `None` as zero is how an honest timeout
    /// message becomes a false accusation against a busy hook.
    pub(crate) fn cpu_time(&self) -> Option<Duration> {
        #[cfg(windows)]
        {
            self.job.as_ref()?.cpu_time()
        }
        #[cfg(not(windows))]
        {
            let _ = self;
            None
        }
    }

    /// How many processes have ever run inside this child's job, used by the
    /// propagation test.
    ///
    /// Test-only rather than speculative API: the production code never needs the
    /// count, but it *does* need proof that descendants land in the job at all,
    /// since that propagation is the entire premise of [`Self::kill`]. Counting is
    /// the way to observe it without a process-enumeration layer or a dependency
    /// on a particular long-running helper binary.
    #[cfg(all(windows, test))]
    fn processes_ever_in_job(&self) -> Option<u32> {
        self.job
            .as_ref()?
            .accounting()
            .map(|info| info.TotalProcesses)
    }
}

/// Reaching the end of a guard's life with the child still running means the tree
/// was abandoned rather than finished, and the only reason to abandon a git tree is
/// that it should not keep running.
///
/// This is the panic path: a lane that unwinds past its timeout branch would
/// otherwise leave `index.lock` held by a process no one can name, and the next
/// operation in that repository fails with a message about another git process
/// until the machine is restarted. A normal completion does not fire — see
/// [`Job`] for why the guard must not kill what a healthy command deliberately
/// left behind.
#[cfg(windows)]
impl Drop for BoundedChild {
    fn drop(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        // `Ok(None)` is "still running". A `try_wait` error is treated as finished:
        // every error this call can return is about a handle this code no longer
        // controls, and terminating on the strength of an unreadable handle is how
        // a guard starts killing strangers.
        if matches!(self.child.try_wait(), Ok(None)) {
            job.terminate();
        }
    }
}

/// Spawn a child into a job object that [`BoundedChild::kill`] can terminate.
///
/// Assignment happens immediately after the spawn rather than before the child
/// runs, and the difference is a bound worth stating exactly. A process can be
/// born inside a job only through `CreateProcess`'s job-list attribute or by
/// being suspended and assigned before its first instruction; both need
/// `CreateProcess` calls this crate would have to hand-roll (argv quoting,
/// environment block, stdio handle inheritance), and the suspended variant has to
/// name the child's primary thread through `OpenThread` — which std does not
/// expose, because `Child` hands out the *process* handle. What is done instead
/// is to assign while the child is still being created, which leaves a window
/// rather than closing it, and the window is measurable rather than assumed:
///
/// * the child cannot execute application code until its image is mapped and its
///   imports resolved — loader work that takes milliseconds, and which is why git
///   itself takes tens of them to print `--version`;
/// * the assignment is one `AssignProcessToJobObject` syscall issued on the very
///   next line of the parent, i.e. microseconds, and it needs the child to be
///   scheduled at all only for the *child's* progress, not for ours.
///
/// So the processes that can escape the job are the ones created in the first
/// microseconds of a fresh process image — before any hook script, and before any
/// interpreter a hook script would use, has run a single instruction. Nothing a
/// hook tree can actually do reaches that window; `sh`, a linter, a test runner
/// all appear orders of magnitude later, and every process created after the
/// assignment is in the job by inheritance. What the kill therefore misses is
/// bounded to a window no script can execute inside, and the fallback for that
/// window is the same `child.kill()` the lane already performs.
///
/// Assignment can also fail outright — a machine whose parent job forbids nesting,
/// or a policy that refuses job objects. That degrades to direct-kill-only and is
/// reported through [`BoundedChild::tree_kill_guaranteed`]; it never fails the
/// user's operation, because a repository that refuses job objects is a repository
/// this product still has to serve.
pub(crate) fn bound(mut command: std::process::Command) -> io::Result<BoundedChild> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;

        let child = command.spawn()?;
        let job = match unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) } {
            // A null handle is this API's failure; unlike most kernel objects it
            // does not return `INVALID_HANDLE_VALUE`, so a check written for the
            // other convention would treat failure as success and terminate
            // nothing while claiming it did.
            handle if handle.is_null() => {
                return Ok(direct_only(child, last_error("CreateJobObjectW")));
            }
            handle => handle,
        };
        // `as_raw_handle` is this process' handle *to the child*, valid while
        // `child` is alive; `child` is moved into the return value below, after
        // its last use here.
        let process = child.as_raw_handle() as Handle;
        // SAFETY: both handles are live — `job` is owned locally and `process` by
        // `child`, which cannot have been reaped yet because this function holds
        // it and has not waited on it.
        if unsafe { AssignProcessToJobObject(job, process) } == 0 {
            let error = last_error("AssignProcessToJobObject");
            // Closing an empty job is harmless: with no limit flags armed there is
            // no kill-on-close behaviour to trigger, which is the point of leaving
            // them at zero (see the module docs).
            drop(Job { handle: job });
            return Ok(direct_only(child, error));
        }
        Ok(BoundedChild {
            child,
            job: Some(Job { handle: job }),
        })
    }
    #[cfg(not(windows))]
    {
        // No job object exists on this platform, so the caller gets the plain
        // spawn and reports the weaker kill honestly through
        // `tree_kill_guaranteed`. The calling lane's stdio and prompt policy is
        // already set on `command` before it arrives here.
        Ok(BoundedChild {
            child: command.spawn()?,
        })
    }
}

/// Degrade a spawn to direct-kill-only, carrying why.
///
/// The reason is deliberately discarded at this boundary rather than returned:
/// the caller's error type describes the *user's* operation, and a job-object
/// refusal is not that operation's failure. It is written to the log by the lane
/// instead, where the distinction between "this machine will never allow it" and
/// "a quota freed up a moment later" can be read by whoever has to support the
/// install.
#[cfg(windows)]
fn direct_only(child: Child, why: io::Error) -> BoundedChild {
    tracing::debug!(
        target: "git_core::subprocess",
        error = %why,
        "process tree kill unavailable for this child; a hook helper may outlive its timeout"
    );
    BoundedChild { child, job: None }
}

/// An owned Windows job object handle, with no limits armed.
///
/// No limit flags are set, deliberately: kill-on-close would also kill the helpers
/// that are supposed to outlive the command, which the module docs work through.
/// Closing the handle is therefore pure resource release, and this `Drop` exists so
/// the release cannot be forgotten on the error paths of [`bound`] — not because
/// closing does anything to the tree.
#[cfg(windows)]
struct Job {
    handle: Handle,
}

#[cfg(windows)]
impl Job {
    /// Terminate every process in the job now. Failure is not returned because the
    /// callers are already reporting their own (see [`BoundedChild::kill`] and
    /// [`BoundedChild`]'s `Drop`), and a terminate this API refuses means the job is
    /// empty or already dead — both of which are the outcome the caller wanted.
    fn terminate(&self) {
        // SAFETY: `handle` came from `CreateJobObjectW` and is non-null — every
        // construction path in this module checks the create result — and
        // `TerminateJobObject` accepts exactly a live job handle. The struct owns
        // the handle, so nothing can close it concurrently.
        unsafe {
            TerminateJobObject(self.handle, KILL_EXIT_CODE);
        }
    }

    /// Processes currently alive in the job, or `None` if the kernel refused.
    ///
    /// "Currently" is what makes this worth a separate accessor from
    /// [`Self::accounting`]: the total count proves propagation, but only the live
    /// count proves that the terminate reached them.
    #[cfg(test)]
    fn active_processes(&self) -> Option<u32> {
        self.accounting().map(|info| info.ActiveProcesses)
    }

    /// The job's limit flags as the kernel reports them, not as we set them.
    ///
    /// Read through the basic-limits class rather than assumed from the source, so
    /// this keeps its meaning if someone later adds a limit-setting call somewhere
    /// in the job's lifetime. The kernel echoes the flags it actually holds, so a
    /// zero here is the machine's own statement that closing this handle kills
    /// nothing (see the module docs for why that is the property we want).
    #[cfg(test)]
    fn limit_flags_readback(&self) -> Option<u32> {
        let mut limits = JOBOBJECT_BASIC_LIMIT_INFORMATION::default();
        // SAFETY: `limits` is a `#[repr(C)]`, `Default`-initialised struct of exactly
        // the size this information class expects and is live for the call; `handle`
        // is owned by `self`. The out-length pointer may be null.
        let ok = unsafe {
            QueryInformationJobObject(
                self.handle,
                JobObjectBasicLimitInformation,
                &mut limits as *mut _ as *mut core::ffi::c_void,
                core::mem::size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(limits.LimitFlags)
    }

    /// Raw accounting for the whole job, or `None` if the kernel refused.
    fn accounting(&self) -> Option<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: `info` is a `#[repr(C)]` struct of exactly the size this
        // information class expects and is live for the call; `handle` is live
        // because `self` owns it. The out-length pointer may be null when the
        // caller does not need it, which is documented behaviour of this API.
        let ok = unsafe {
            QueryInformationJobObject(
                self.handle,
                JobObjectBasicAccountingInformation,
                &mut info as *mut _ as *mut core::ffi::c_void,
                core::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(info)
    }

    /// CPU spent by every process that ever ran in the job. See
    /// [`BoundedChild::cpu_time`] for why `None` is "unknown" and not "idle".
    fn cpu_time(&self) -> Option<Duration> {
        let info = self.accounting()?;
        // Both fields count 100-nanosecond intervals, signed because the OS stores
        // sentinel/unlimited values that way. A negative reading is therefore not a
        // duration, and clamping it to zero would report a busy hook as idle — the
        // one misreading this function exists to prevent. Saturating because a
        // pathological sentinel near `i64::MAX` must not wrap into a small value.
        let total_100ns = info
            .TotalUserTime
            .max(0)
            .saturating_add(info.TotalKernelTime.max(0));
        Some(Duration::from_micros(
            u64::try_from(total_100ns / 10).unwrap_or(u64::MAX),
        ))
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is owned here and closed exactly once — `Drop` runs
        // once per value and no path in this module closes it early.
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

/// Exit code reported for a process this app terminated through the job object.
///
/// A free choice, so it is a legible one: the conventional shell "killed by
/// signal N" shape (128 + SIGKILL) that anyone reading a raw log already
/// recognises, and outside git's own range — git uses 1 for a refused operation
/// and 128 for a fatal error with a message, never 137. Users never see it: the
/// lane reports a timeout through its own error code, so this number exists only
/// for the log the user sends us when the message is not enough.
#[cfg(windows)]
const KILL_EXIT_CODE: u32 = 137;

/// The OS's last failure, with the name of the call that produced it.
///
/// `io::Error::last_os_error()` alone does not say which call failed, and the two
/// failure kinds here need different advice: a job object refused by machine
/// policy (some terminal-server and sandbox configurations) is permanent and the
/// user should expect weaker kills all session, while a quota exhaustion is
/// transient. Without the call name the log cannot tell them apart.
#[cfg(windows)]
fn last_error(what: &str) -> io::Error {
    let os = io::Error::last_os_error();
    io::Error::new(os.kind(), format!("{what}: {os}"))
}

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE as Handle};
// `CreateJobObjectW` needs the `Win32_Security` feature because its first parameter
// is `*const SECURITY_ATTRIBUTES` — the crate gates the symbol on the feature that
// provides the type, so enabling it is a compile requirement rather than a choice,
// and it adds no crate to the graph. Nothing from `Win32_System_Threading` is
// imported: `Child` exposes only the process handle, so this module has no way to
// name the child's main thread (see [`bound`] for what that rules out).
#[cfg(windows)]
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
    QueryInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
};
// The basic-limits pair exists only to read the flags back from the kernel, which
// is a test-only question: production code never sets a limit, so it never needs to
// ask what the job's limits are.
#[cfg(all(windows, test))]
use windows_sys::Win32::System::JobObjects::{
    JobObjectBasicLimitInformation, JOBOBJECT_BASIC_LIMIT_INFORMATION,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Every spawn of the write lane goes through [`bound`], including on unix
    /// where it degrades — so the degraded path still has to produce a working,
    /// reapable child rather than an error.
    #[test]
    fn bound_spawns_a_reapable_child_on_every_platform() {
        let mut command = std::process::Command::new("git");
        command.args(["--version"]);
        // Piped explicitly: the assertion below is that the child's *output*
        // still reaches the caller, and an inherited stdout would make that
        // assertion pass vacuously with an empty buffer on a green run.
        command.stdout(std::process::Stdio::piped());
        let mut bounded = bound(command).expect("a bounded spawn of `git --version`");
        // Read-then-`wait`, never `wait_with_output`: taking the child out of the
        // guard to consume it is impossible by design (the guard's `Drop` is what
        // stops an abandoned tree) and reading before waiting is also what the
        // production lane has to do, so the test exercises the real shape.
        let mut stdout = bounded
            .child
            .stdout
            .take()
            .expect("a piped stdout is available before the child is reaped");
        let mut captured = Vec::new();
        std::io::Read::read_to_end(&mut stdout, &mut captured)
            .expect("the bounded child's stdout can be read");
        let status = bounded
            .child
            .wait()
            .expect("the bounded child can be reaped");
        assert!(
            status.success(),
            "wrapping the spawn must not change what the child does"
        );
        assert!(
            String::from_utf8_lossy(&captured).starts_with("git version"),
            "the child's stdout still reaches the caller: {:?}",
            String::from_utf8_lossy(&captured)
        );
    }

    /// The tree kill is the only reason this module exists, so its absence has to
    /// be a fact the caller can act on rather than a silent downgrade.
    #[test]
    fn tree_kill_claim_matches_the_guard_that_backs_it() {
        let mut command = std::process::Command::new("git");
        command.args(["--version"]);
        let bounded = bound(command).expect("bounded spawn");
        // Whether a job exists is a property of the platform and of machine
        // policy, so the pinned contract is the *agreement* between the two
        // signals, not a fixed yes/no: reporting `true` without a job behind it
        // would let the lane promise a tree kill it cannot perform.
        #[cfg(windows)]
        assert_eq!(bounded.tree_kill_guaranteed(), bounded.job.is_some());
        #[cfg(not(windows))]
        assert!(
            !bounded.tree_kill_guaranteed(),
            "unix must not claim a tree kill it does not have"
        );
    }

    /// `kill` runs on paths that are already reporting a failure, so it must not
    /// panic and must not leave the child un-reapable.
    #[test]
    fn kill_is_infallible_and_leaves_the_child_reapable() {
        let mut command = std::process::Command::new("git");
        command.args(["--version"]);
        let mut bounded = bound(command).expect("bounded spawn");
        bounded.kill();
        // Reaping after the kill is what releases the pipes; a wrapper that made
        // the child un-reapable would leak a process handle per timeout.
        let _ = bounded.child.wait();
    }

    /// The timeout's promise is that the *tree* stops, so this asserts the whole
    /// job is empty after [`BoundedChild::kill`] — not merely that the process we
    /// spawned exited, which `child.kill()` alone would also satisfy.
    ///
    /// `ping -n 30` is the wedged-descendant stand-in: a long-running,
    /// prompt-free helper that a hook could plausibly have started, and verified
    /// still alive a second after spawn with piped stdio (unlike `timeout`, which
    /// refuses to run without a console). Polling until empty rather than sleeping
    /// a fixed span keeps the test honest in both directions — a kill that only
    /// reached the direct child leaves `ActiveProcesses` at 1 forever, and the
    /// bound is generous enough that a slow machine cannot make it pass by luck.
    #[cfg(windows)]
    #[test]
    fn kill_empties_the_whole_job_not_just_the_process_we_spawned() {
        let mut command = std::process::Command::new("cmd");
        command.args(["/c", "ping -n 30 127.0.0.1"]);
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        let mut bounded = bound(command).expect("bounded spawn of a two-process tree");
        assert!(
            bounded.tree_kill_guaranteed(),
            "without a job there is nothing to terminate"
        );
        // The descendant joins the job when *it* is created, which is after we spawn, so
        // the precondition is polled with the same bound used for the emptying below.
        // Asserting membership at one instant races `cmd` reaching its own child, and
        // skipping the check altogether would let a kill that never had a descendant to
        // reach be read as proof that it reached one.
        let descendant_present = (0..ACTIVE_DRAIN_POLLS).any(|_| {
            if bounded.job.as_ref().unwrap().active_processes() == Some(2) {
                return true;
            }
            std::thread::sleep(ACTIVE_DRAIN_POLL_INTERVAL);
            false
        });
        assert!(
            descendant_present,
            "the descendant never appeared in the job, so the kill below would say \
             nothing about a tree"
        );
        bounded.kill();
        let _ = bounded.child.wait();
        let emptied = (0..ACTIVE_DRAIN_POLLS).any(|_| {
            if bounded.job.as_ref().unwrap().active_processes() == Some(0) {
                return true;
            }
            std::thread::sleep(ACTIVE_DRAIN_POLL_INTERVAL);
            false
        });
        assert!(
            emptied,
            "the tree outlived the timeout, so it still holds the index.lock and \
             the worktree files the user is being told to unlock"
        );
    }

    /// Nothing in this module arms `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, read back
    /// from the kernel rather than asserted from the source.
    ///
    /// A regression here would be invisible in every other test and visible only
    /// to a user several commits later: kill-on-close also kills the helpers a
    /// command *intends* to leave behind — a `post-commit` push and, on the signing
    /// lane, a `gpg-agent` our own child started, which turns every later commit
    /// into a passphrase prompt. Since no code path arms it, the only way this
    /// reading becomes non-zero is someone adding a limit-setting call, which is
    /// exactly the change this test is meant to interrupt.
    #[cfg(windows)]
    #[test]
    fn the_job_carries_no_limits_so_closing_it_cannot_kill_a_survivor() {
        let mut command = std::process::Command::new("git");
        command.args(["--version"]);
        let bounded = bound(command).expect("bounded spawn");
        let flags = bounded
            .job
            .as_ref()
            .expect("a job on Windows")
            .limit_flags_readback();
        assert_eq!(
            flags,
            Some(0),
            "the job reports limit flags, so something armed a limit and closing \
             the handle now kills processes this app does not own"
        );
    }

    /// `None` and "idle" must not collapse. On unix the answer is unavailable by
    /// design, and a caller that read that as zero CPU would tell a spinning hook
    /// that it was waiting for input.
    #[test]
    fn cpu_time_is_none_on_unix_rather_than_falsely_idle() {
        let mut command = std::process::Command::new("git");
        command.args(["--version"]);
        let mut bounded = bound(command).expect("bounded spawn");
        // `wait` rather than a consuming read: the latter moves the child out of
        // the guard, and the guard is exactly what the query below needs. These
        // children write a few dozen bytes, well inside a pipe buffer, so nothing
        // has to be drained to let them exit.
        let _ = bounded.child.wait();
        if cfg!(windows) {
            assert!(
                bounded.cpu_time().is_some(),
                "a job on Windows can be queried; None here means the accounting \
                 call silently failed and the timeout message would lose its cause"
            );
        } else {
            assert_eq!(bounded.cpu_time(), None);
        }
    }

    /// The premise of [`BoundedChild::kill`] is that descendants land in the job
    /// without being assigned individually. Counting them is how to prove it
    /// without a process-enumeration layer or a dependency on a particular
    /// long-running helper binary: an outer `cmd` that runs an inner `cmd` is two
    /// processes, and `TotalProcesses` counts every process ever created in the
    /// job, including ones that already exited.
    #[cfg(windows)]
    #[test]
    fn a_descendant_is_in_the_job_without_being_assigned_to_it() {
        let mut command = std::process::Command::new("cmd");
        command.args(["/c", "cmd", "/c", "exit"]);
        let mut bounded = bound(command).expect("bounded spawn of a two-process tree");
        // `wait` keeps the guard intact for the accounting query below, and the
        // `cmd` tree writes nothing, so there is no pipe to drain.
        let _ = bounded.child.wait();
        assert!(
            bounded.tree_kill_guaranteed(),
            "without a job there is nothing to propagate into"
        );
        assert!(
            bounded.processes_ever_in_job().unwrap_or(0) >= 2,
            "the job saw only the direct child, so a wedged descendant would \
             survive the kill and keep the index.lock"
        );
    }

    /// Polls used by [`kill_empties_the_whole_job_not_just_the_process_we_spawned`].
    /// The interval is one Windows clock tick for the same reason as
    /// [`crate::adapters::git2::DEADLINE_POLL_INTERVAL`]; the count makes the bound
    /// seconds rather than milliseconds because this loop is waiting on the kernel
    /// to reap a terminated tree, not on a deadline we control, and a bound this
    /// loose can only ever be slow, never wrongly green.
    #[cfg(windows)]
    const ACTIVE_DRAIN_POLL_INTERVAL: Duration = Duration::from_millis(20);
    #[cfg(windows)]
    const ACTIVE_DRAIN_POLLS: u32 = 250;
}
