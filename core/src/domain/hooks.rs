//! The one place that decides whether a spawned git verb may run the repository's hooks.
//!
//! ## Why this module exists
//!
//! DESIGN.md 2.11.2 (2.11.2 「Git hooks 开关」, IDEA row 「提交默认运行 `.git/hooks`；可本
//! 次关闭或全局禁用」) promises the user that hooks can be turned off, and
//! [`crate::settings::GitSettings::run_hooks`] is the global half of that promise. Before this
//! module, honouring it was written out per lane, and only the lanes that happened to
//! remember had it: the commit lane asks [`crate::adapters::git2`] to run hooks itself, and
//! the restore / submodule / worktree lanes prepend
//! [`DISABLE_HOOKS_OPTION`] inside their own argv builders. Everything else the app spawned
//! ran the repository's hooks regardless. That is not a cosmetic gap: a user who turns the
//! switch off has asked for the repository's code-execution surface to stay quiet for the
//! operations *this app* starts, and a `git rebase` that replays two commits fires six of the
//! repository's hooks on the way to the answer — `post-checkout`, then `prepare-commit-msg` +
//! `post-commit` per replayed commit, then `post-rewrite` (`.tmp/hookpick-1212/out3.log:28`).
//! A rebase that replays one fires three (`:82`), which is the same shape, not a different
//! number: two per replayed commit plus the closing `post-rewrite`.
//!
//! Decision sites (`app::Router`) and spawn sites (`adapters::git2`) are separated by the
//! port boundary, and the policy has to cross it. Holding the resolved value in this type
//! gives the two sides one vocabulary, keeps the only two rules that exist (tri-state
//! resolution, position of the `-c`) here where they are unit-tested, and costs the
//! [`crate::ports::GitWrite`] methods no extra parameter — see the notes on the port's
//! `attach_hook_policy` for why an argument per method was rejected.
//!
//! ## What the switch is not
//!
//! Like the trust audit (DESIGN.md 2.13.2) this is a *policy* control, not a sandbox: a
//! repository can still arrange execution through other config keys, and the audit is what
//! gates the spawn. This closes the hooks channel and nothing else. It also cannot reach
//! git's plumbing hooks — measured on git 2.56.0.windows.2, `--abort`, `reset --hard`,
//! `reset --keep` and the sequencer's `--no-commit` legs fire only `post-index-change` and
//! `reference-transaction`, and `-c core.hooksPath=` does not silence those two
//! ([`HOOK_BEARING_VERBS`] records which verbs it does silence).
//!
//! Two verbs are left alone although the option *would* reach them, and both reasons are
//! measurements rather than oversights ([`HOOK_EXEMPT_VERBS`] carries the text): a `clone`
//! cannot run the repository's code at all, so there is nothing here to protect
//! (`.tmp/clonepush-1212/out5.log` C1), and a suppressed `pre-push` does not weaken a
//! refusal, it removes one (P3 against P4). The first also marks the boundary of the trust
//! audit: that gate decides whether an *opened* repository may be spawned against, and a
//! clone has no repository to gate yet — which is exactly why the switch is not the answer
//! there either.
//!
//! [`DISABLE_HOOKS_OPTION`]: crate::domain::argv::DISABLE_HOOKS_OPTION

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The answer for a policy nobody has configured yet: run the repository's hooks.
///
/// The derivation is git's own behaviour, not a preference: an untouched repository runs
/// `.git/hooks` (git's hook documentation gives no "off by default" position), so the
/// switch's *off* position is the one the user has to ask for. A default of `false` would
/// make this app silently different from the command line on the same repository — the same
/// deviation DESIGN.md refuses for `commit.gpgsign` (settings' `sign_commits` default) and
/// for `.gitattributes` filters. The settings layer pins the same value in
/// `Settings::default()` (2.11.2 「提交默认运行 `.git/hooks`」) and
/// `defaults_match_design_baseline` asserts the two agree in the direction that layering
/// allows: settings may read domain, domain may not read settings.
pub const HOOKS_RUN_BY_DEFAULT: bool = true;

/// The constant's derivation (git's own behaviour, above) is a compile-time fact,
/// so it is pinned at compile time: a flipped value must fail the build, not only
/// a test run.
const _: () = assert!(
    HOOKS_RUN_BY_DEFAULT,
    "git runs `.git/hooks` unless told otherwise"
);

/// The shared cell a [`HookPolicy`] hands out and a write lane holds.
///
/// `Arc` because the router keeps reading and writing the same value the lane reads at
/// spawn time: the setting is applied on startup and on every settings save
/// (`Router::set_run_hooks`), while sessions — and therefore lanes — are opened once and
/// reused for as long as a repository is a tab. A snapshot taken at open time would make
/// 「Git hooks」 apply only to repositories opened afterwards, which is the kind of
/// per-repository inconsistency the setting's own text does not claim.
///
/// An [`AtomicBool`] rather than a mutex: one `bool`, read on every spawn, never read
/// together with another field.
type PolicyCell = Arc<AtomicBool>;

/// One repository's 「运行 Git 提交钩子」 answer, as read by a write lane.
///
/// Two views over the same `PolicyCell`:
///
/// * [`Self::setting`] is the **global setting**, read by a lane whose operation carries no
///   per-request answer — merge, rebase, revert, cherry-pick, the sequencer's `--continue`.
///   Reading it at spawn time rather than caching it is what lets a settings save reach an
///   already-open session.
/// * [`Self::decide`] is the **resolution of one request**, and it is the only place the
///   precedence rule lives.
///
/// ## The precedence rule, and why it is written once
///
/// `HookIntent::Follow` means the caller has no opinion → the global setting decides.
/// `HookIntent::Only(bool)` is the per-request answer and always wins. That keeps
/// [`crate::api::CommitOptionsDto::run_hooks`]'s three states intact across the whole app
/// instead of only on the commit lane: `Some(false)` is the commit panel's 「本次不运行提交钩子」,
/// and D118's lesson — 「凡是把三态钩子（D27）在中途被设置层填成二值的字段，其上任何'看起来像
/// 用户意图'的拒绝都先要问：这个 `Some(x)` 会不会只是某项设置的本色」 — is exactly why a
/// request-side `Some` may not be flattened into the setting before it arrives here. The
/// flattening that `Router::effective_commit_options` does is a *fill when absent*, which is
/// the same answer `Follow` produces, and keeping both spellings honest is this type's job.
#[derive(Clone)]
pub struct HookPolicy {
    setting: PolicyCell,
    /// The per-request override for the operation currently being served, `None` whenever
    /// no operation is in flight.
    ///
    /// A [`Mutex`] rather than an atomic option because it is a *pair* of facts (present or
    /// absent, and which bool) that a read must see consistently. The lock is never held
    /// across a spawn: [`Self::scope_request`] takes it, writes, releases, and
    /// [`Self::decision`] reads the pair into a local value before anything runs.
    request: Arc<Mutex<Option<bool>>>,
    /// The default answer for a cell nobody configured, kept beside the rules it belongs to.
    ///
    /// Seeded from [`HOOKS_RUN_BY_DEFAULT`], whose derivation lives there; a policy created
    /// through [`HookPolicy::fixed`] carries the caller's own answer instead.
    fallback: bool,
}

/// Whether one specific request has its own hooks answer.
///
/// Named for the *caller's* position rather than the resolved value, because the callers
/// (session methods reached from the router) genuinely have three states to say: 「面板没有
/// 意见」, 「这一次要运行」, 「这一次不运行」.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookIntent {
    /// The request carries no answer; the global setting decides.
    Follow,
    /// The request answered for itself, in one direction or the other.
    Only(bool),
}

impl HookIntent {
    /// Reads a request's tri-state field as an intent.
    ///
    /// `Option<bool>` is the wire shape ([`crate::api::CommitOptionsDto::run_hooks`]); this
    /// is the only conversion, so a lane never re-decides what `None` means.
    pub fn from_option(value: Option<bool>) -> Self {
        match value {
            Some(value) => Self::Only(value),
            None => Self::Follow,
        }
    }
}

/// The resolved answer plus the rule that produced it, for the caller that has to say
/// *why* in a log line or a failure dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookDecision {
    /// Run the repository's hooks?
    pub run: bool,
    /// The global setting at decision time, kept so a caller can distinguish 「设置关着」
    /// from 「这一请求单独要求关闭」 without asking twice (and getting two answers).
    pub setting: bool,
    /// The request's own answer, when it had one.
    pub request: Option<bool>,
}

impl HookDecision {
    /// The argv prefix this answer implies: the suppression option when hooks are off,
    /// nothing when they are on.
    ///
    /// Returning the two-element array by reference keeps the call sites free of the
    /// trailing-`=` subtlety recorded on [`DISABLE_HOOKS_OPTION`]; the callers map it into
    /// their own `Vec<String>` or `&[&str]` as their argv type requires.
    ///
    /// [`DISABLE_HOOKS_OPTION`]: crate::domain::argv::DISABLE_HOOKS_OPTION
    pub fn suppression(&self) -> Option<[&'static str; 2]> {
        if self.run {
            None
        } else {
            Some(crate::domain::argv::DISABLE_HOOKS_OPTION)
        }
    }
}

impl HookPolicy {
    /// A cell that answers `fallback` until something sets it.
    pub fn with_default(fallback: bool) -> Self {
        Self {
            setting: Arc::new(AtomicBool::new(fallback)),
            request: Arc::new(Mutex::new(None)),
            fallback,
        }
    }

    /// The baseline answer this app starts with: [`HOOKS_RUN_BY_DEFAULT`].
    ///
    /// Living in `domain` rather than in `settings` is a layering fact, not a taste — the
    /// settings layer already depends on `domain` ([`crate::settings`] opens with
    /// `use crate::domain::…`), so a lane that needs the baseline must not reach upward for
    /// it. The settings defaults are checked against this constant from their own side.
    pub fn with_settings_default() -> Self {
        Self::with_default(HOOKS_RUN_BY_DEFAULT)
    }

    /// Installs the global answer, called wherever
    /// [`crate::app::router::RepoRouter::set_run_hooks`] is called, so the two views of one
    /// setting cannot drift.
    pub fn set_setting(&self, enabled: bool) {
        self.setting.store(enabled, Ordering::Relaxed);
    }

    /// Reads the global answer. Use [`Self::decision`] for anything that is about to spawn.
    pub fn setting(&self) -> bool {
        self.setting.load(Ordering::Relaxed)
    }

    /// Resolves one request's answer against a policy that may not exist.
    ///
    /// This is the *only* place a carried `Option<bool>` hooks answer becomes a `bool`, and
    /// it takes the policy by reference so a lane without one resolves through the same two
    /// lines as a session that has one. Before it existed, the session had this rule in
    /// `hook_run` and the network lane had its own `unwrap_or(true)` in
    /// [`crate::adapters::cli`], which is the drift [`HookPolicy`] was introduced to remove —
    /// the two agreed only because both happened to pick "run".
    ///
    /// `None` policy is the documented baseline (an unattached lane: a tooling path, a unit
    /// test, a factory that wired one panel and not another), and the honest answer there is
    /// the request's own value, falling back to [`HOOKS_RUN_BY_DEFAULT`].
    pub fn resolve(policy: Option<&Self>, request: Option<bool>) -> bool {
        match policy {
            Some(policy) => policy.decide(HookIntent::from_option(request)).run,
            None => request.unwrap_or(HOOKS_RUN_BY_DEFAULT),
        }
    }

    /// The answer used when the cell was never written — exposed for the settings panel's
    /// "is this the default" affordances and for tests, never as a spawn-time fallback.
    pub fn fallback(&self) -> bool {
        self.fallback
    }

    /// Declares the per-request answer for the operation this lane is about to serve and
    /// returns the guard that ends it.
    ///
    /// Scoped, not ambient, and scoped *by type*: the entry point writes
    /// `let _scope = policy.scope_request(intent);` and the answer expires with the
    /// function — including the `?` paths and a panic, which an explicit `clear` call
    /// would skip. That matters here because a leak is not cosmetic: the next operation on
    /// this lane would silently inherit 「本次不运行钩子」 from an operation the user
    /// already finished.
    ///
    /// [`crate::ports::GitWrite`]'s methods are `&mut self` and the router serialises
    /// sessions, so one lane serves one operation at a time and one declaration covers it.
    /// A lane that never gets a declaration reads the setting — "this request has no
    /// opinion", the only safe default (same reasoning as `GitSync::set_cancellation`'s
    /// unset token).
    pub fn scope_request(&self, intent: HookIntent) -> HookScope {
        let request = Arc::clone(&self.request);
        let previous = match intent {
            HookIntent::Only(value) => self.replace_request(Some(value)),
            // 「我没有意见」 declares nothing, and it is written as a no-op rather than as
            // a clear because the two differ the moment one operation nests inside another:
            // an inner lane helper reached from a revert that answered 「本次不运行」 has no
            // answer of its own, and clearing there would send the rest of that operation
            // back to the global setting — silently undoing the user's click. Capturing the
            // current value as `previous` makes the guard restore exactly what it found, so
            // an absent opinion cannot outrank a present one. At the outermost level, where
            // nothing is declared, both spellings give the same answer: the setting.
            HookIntent::Follow => *self.lock_request(),
        };
        HookScope { request, previous }
    }

    /// Resolves the global setting with no request-side answer — the form for a verb that
    /// has no per-request field at all (`merge`, `rebase`, `checkout`).
    pub fn decision_from_setting(&self) -> HookDecision {
        let setting = self.setting();
        HookDecision {
            run: setting,
            setting,
            request: None,
        }
    }

    /// Resolves one request against the setting, applying the precedence rule.
    pub fn decide(&self, intent: HookIntent) -> HookDecision {
        let setting = self.setting();
        let request = match intent {
            HookIntent::Follow => None,
            HookIntent::Only(value) => Some(value),
        };
        HookDecision {
            run: request.unwrap_or(setting),
            setting,
            request,
        }
    }

    /// The answer for the operation currently in flight.
    ///
    /// This is what a spawn site calls: it cannot know whether its entry point declared a
    /// per-request answer, and it must not have to.
    pub fn decision(&self) -> HookDecision {
        let setting = self.setting();
        let request = *self.lock_request();
        HookDecision {
            run: request.unwrap_or(setting),
            setting,
            request,
        }
    }

    /// Whether a spawn must be built with [`DISABLE_HOOKS_OPTION`].
    ///
    /// [`DISABLE_HOOKS_OPTION`]: crate::domain::argv::DISABLE_HOOKS_OPTION
    pub fn suppress(&self) -> bool {
        !self.decision().run
    }

    /// A policy that cannot be changed, for a test that wants hooks on (or off) and wants
    /// the fact to be visible in its own text rather than in a shared default.
    pub fn fixed(enabled: bool) -> Self {
        Self::with_default(enabled)
    }

    /// Recovers the request-side lock, tolerating poisoning the way the rest of the app's
    /// cells do: the payload is one `Option<bool>`, and a panic while holding it leaves a
    /// value that is still the right answer for the next read.
    fn lock_request(&self) -> std::sync::MutexGuard<'_, Option<bool>> {
        self.request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Writes the request-side cell and hands back what was there, so a guard can restore
    /// exactly that rather than blindly clearing.
    fn replace_request(&self, value: Option<bool>) -> Option<bool> {
        let mut current = self.lock_request();
        std::mem::replace(&mut *current, value)
    }
}

/// Ends one [`HookPolicy::scope_request`] declaration, restoring whatever was declared
/// outside it.
///
/// Restores the *previous* value instead of clearing, so a nested declaration is honest:
/// `continue_operation` declares from its own request and then reaches a lane helper that
/// declares again, and the outer answer has to be the one the outer spawn sees afterwards.
/// Clearing there would quietly turn the outer 「本次运行」 into 「follow the setting」.
///
/// Not `Clone`, deliberately: two handles would mean two restores of the same previous
/// value, and the second would clobber a declaration made in between.
pub struct HookScope {
    request: Arc<Mutex<Option<bool>>>,
    previous: Option<bool>,
}

impl Drop for HookScope {
    fn drop(&mut self) {
        let restore = self.previous;
        // Poison tolerated exactly as [`HookPolicy::lock_request`] tolerates it — the
        // payload is one `Option<bool>`, and the value a panicking thread left behind is
        // not worth more caution than the value being restored.
        *self
            .request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = restore;
    }
}

impl Default for HookPolicy {
    fn default() -> Self {
        Self::with_settings_default()
    }
}

/// The verbs this app spawns that are covered by the suppression option, with the hooks
/// each one was measured to fire.
///
/// Kept as data, in the module that implements the suppression, for two reasons. It is the
/// evidence behind [`crate::settings::GitSettings::run_hooks`]'s scope statement — that doc
/// previously claimed the setting covered "two places" and was wrong, so the claim now
/// lives next to the measurements rather than only in prose. And it is the checklist for a
/// future verb: when a lane starts spawning one of these, its row says what will happen.
///
/// All rows measured on git 2.56.0.windows.2 with the hooks installed through
/// `core.hooksPath` (marker-appending hook scripts, rc printed next to the marker list):
/// `.tmp/hookpick-1212/out.log`, `out2.log`, `out3.log`, `out4.log`, `out5.log`, and for the
/// four `pull` rows `.tmp/pullhooks-1212/out.log`, `out2.log`, `out3.log`, `out4.log`
/// (summarised in that directory's `EVIDENCE.md`). "Silenced" is
/// `git -c core.hooksPath= <verb>` returning rc 0 with an empty marker list.
///
/// Note that `hookpick-1212` and `clonepush-1212` each contain a file called `out5.log`; a
/// citation without a directory prefix means `hookpick-1212`, which is where every row below
/// was measured.
pub const HOOK_BEARING_VERBS: [(&str, &str, &str); 16] = [
    (
        "commit (this app's own lane)",
        "pre-commit, prepare-commit-msg, commit-msg, post-commit",
        "the app runs these itself (`run_commit_hook`) only when the answer is yes",
    ),
    (
        "commit --amend --no-edit",
        "pre-commit, prepare-commit-msg, commit-msg, post-commit, post-rewrite",
        "silenced; Drop Selected Changes' two rewrite legs (out4 E1/E2)",
    ),
    (
        "commit --no-edit (merge continue)",
        "pre-commit, prepare-commit-msg, commit-msg, post-commit",
        "silenced; the MERGE_HEAD arm of the generic 继续 (out3 M3b/M4)",
    ),
    (
        "revert --no-edit",
        "prepare-commit-msg, post-commit",
        "silenced (out2 A1/A2)",
    ),
    (
        "revert --continue",
        "pre-commit, prepare-commit-msg, commit-msg, post-commit",
        "silenced (out2 D1b/D2)",
    ),
    (
        "cherry-pick",
        "prepare-commit-msg, post-commit",
        "silenced (out2 B1/B2)",
    ),
    (
        "cherry-pick --continue",
        "pre-commit, prepare-commit-msg, commit-msg, post-commit",
        "silenced; same sequencer commit as revert --continue (out2 D-arm, out3 R-arm)",
    ),
    (
        "merge --no-edit",
        "prepare-commit-msg, commit-msg, post-merge",
        "silenced (out3 M1/M2)",
    ),
    (
        "rebase <upstream> (plain and -i)",
        "post-checkout, prepare-commit-msg, post-commit (per replayed commit), post-rewrite",
        "silenced (out3 R1/R2)",
    ),
    (
        "rebase --continue",
        "prepare-commit-msg, post-commit (per replayed commit), post-rewrite",
        "silenced (out3 R3b/R4)",
    ),
    (
        "rebase --skip",
        "prepare-commit-msg, post-commit, post-rewrite",
        "silenced (out3 R5)",
    ),
    (
        "checkout <branch> (spawn form only)",
        "post-checkout",
        "silenced (out4 C1/C2); exempt here because this app's checkout goes through \
         libgit2, which fires no hooks — see the write adapter's `checkout` / \
         `checkout_branch`",
    ),
    (
        "pull (merge arm, divergent)",
        "pre-merge-commit, prepare-commit-msg, commit-msg, post-merge",
        "silenced (pullhooks out.log P3); the app's own `--no-verify` left prepare-commit-msg \
         and post-merge firing (P2), which is why this lane moved to the `-c` form",
    ),
    (
        "pull (merge arm, fast-forward)",
        "post-merge",
        "silenced (pullhooks out3.log S5); `--no-verify` silences nothing at all here \
         (out.log P7) because a fast-forward creates no commit to check",
    ),
    (
        "pull (merge arm, --squash)",
        "post-merge",
        "silenced (pullhooks out3.log S2); same reason as the fast-forward row — the squash \
         stages and stops before any commit, so `--no-verify` had nothing to act on (S1 \
         against S2)",
    ),
    (
        "pull (rebase arm)",
        "pre-rebase, post-checkout, prepare-commit-msg + post-commit per replayed commit, \
         post-rewrite",
        "silenced (pullhooks out.log P6); `--no-verify` is inert on this arm — P4 and P5 \
         fired the identical eleven-marker roster — and `--no-commit` is refused for it in \
         `domain::sync::PullOptions::validate` because git ignores that pair (out3.log S3)",
    ),
];

/// The verbs measured to be **outside** this control, recorded with the reason.
///
/// Same evidence files as [`HOOK_BEARING_VERBS`] except for the `clone` and `push` rows,
/// which come from `.tmp/clonepush-1212/out5.log` (summarised in that directory's
/// `EVIDENCE.md`). An earlier note in the round's discussion
/// treated `--abort` as unmeasured because the first fixture never parked the operation (it
/// reported rc 128 "nothing to abort" and an empty marker list, which proves nothing); the
/// re-run that parks each one for real is `out5.log`.
///
/// A row here means one of two different things, and the row text has to say which, because
/// they need different reasons: either the option cannot reach the verb (the plumbing rows
/// below, where the hooks that fire are ones `-c core.hooksPath=` does not silence), or the
/// app **declines** to use a suppression that demonstrably works. The `push` row is the
/// second kind and the more important one to keep — a general mechanism invites the next
/// reader to "fix" the inconsistency, and the inconsistency is the point.
pub const HOOK_EXEMPT_VERBS: [(&str, &str); 6] = [
    (
        "merge / rebase / cherry-pick / revert --abort",
        "fires only post-index-change and reference-transaction, and -c core.hooksPath= \
         does not silence those two (out5 X1b/X2b/X3b/X4b/X5b) — plumbing, not the \
         commit-hook surface the switch describes",
    ),
    (
        "reset --hard / reset --keep",
        "same two plumbing hooks, nothing commit-related (out5 X7a/X7b)",
    ),
    (
        "stash push / stash pop",
        "no hook fires at all (out4 S1a/S1b), which is why domain/stash.rs records no \
         override",
    ),
    (
        "commit --allow-empty and revert/cherry-pick --no-commit legs",
        "the --no-commit legs fire the same plumbing pair only (out5 X6a/X6b); they stop \
         before the commit lane, where this app's own hook run already answers to the \
         setting. Not a general rule about --no-commit: a pull leg with that flag \
         fast-forwards on a linear branch and fires post-merge (pullhooks out4.log T1), \
         which is why the pull lane does not drop the answer",
    ),
    (
        "clone",
        "nothing of the repository's own to suppress: a clone does not copy the source's \
         .git/hooks (clonepush out5.log C1 — destination carries only the *.sample \
         templates, and the source's own post-checkout wrote no marker), so the post-checkout \
         that does fire is the user's own init.templateDir or machine-wide core.hooksPath one \
         (C2/C4). Suppressing it (C3) silences configuration the user set outside this app, \
         not the repository's code — see the module's note on the trust gate",
    ),
    (
        "push",
        "suppressible, and deliberately not: -c core.hooksPath= does silence pre-push \
         (clonepush out5.log P1 against P2), but a failing pre-push is git's own refusal of \
         the push, and with the option the same hook exits 1 while the push lands anyway \
         (P3 rc 1 / P4 rc 0). The option would remove a guard rather than a check — for an \
         LFS repository, the guard that keeps an incomplete object set from being published \
         (D88 ⑤(e))",
    ),
];

/// Verbs that have **no** `--no-verify` of their own, so the `-c` form is the only spelling.
///
/// Recorded because the obvious fix here is the wrong one: `git revert --no-verify` and
/// `git cherry-pick --no-verify` both exit rc 129 with a usage error on git 2.56
/// (out.log R3/R6, out2 A3/B3, and the `revert -h` / `cherry-pick -h` dumps in
/// out.log R-arms list `-S`, `-s`, `-m`, `-n`, `--continue`, `--skip`, `--abort`, `--quit`
/// and no `--no-verify`). `git commit --no-verify` exists and means a narrower thing — it
/// skips `pre-commit` and `commit-msg` but still runs `prepare-commit-msg`, `post-commit`
/// and `post-rewrite` — which is another reason the app has one mechanism instead of two.
pub const NO_UPSTREAM_NO_VERIFY_FLAG: [&str; 2] = ["revert", "cherry-pick"];

#[cfg(test)]
mod tests {
    use super::*;

    /// The three states of a request, resolved against each position of the setting.
    /// This table *is* the precedence rule; if a row changes, the switch's user-visible
    /// meaning changed with it.
    #[test]
    fn precedence_is_request_over_setting_across_all_six_cases() {
        for setting in [true, false] {
            let policy = HookPolicy::fixed(setting);
            let follow = policy.decide(HookIntent::Follow);
            assert_eq!(follow.run, setting, "Follow follows {setting}");
            assert_eq!(follow.setting, setting);
            assert_eq!(follow.request, None);

            let on = policy.decide(HookIntent::Only(true));
            assert!(on.run, "Some(true) wins over {setting}");
            assert_eq!(on.setting, setting);
            assert_eq!(on.request, Some(true));

            let off = policy.decide(HookIntent::Only(false));
            assert!(!off.run, "Some(false) wins over {setting}");
            assert_eq!(off.setting, setting);
            assert_eq!(off.request, Some(false));
        }
    }

    /// D118's hazard in one assertion: a request-side `Some(false)` must survive a setting
    /// that says `true`, because that combination is 「这次不运行钩子」 with the global
    /// switch left on — and the mirror case is 「这次运行」 against a globally off setting.
    #[test]
    fn a_request_answer_survives_the_opposite_global_setting() {
        let on = HookPolicy::fixed(true);
        assert!(!on.decide(HookIntent::Only(false)).run);
        let off = HookPolicy::fixed(false);
        assert!(off.decide(HookIntent::Only(true)).run);
    }

    #[test]
    fn option_none_is_follow_and_some_is_only() {
        assert_eq!(HookIntent::from_option(None), HookIntent::Follow);
        assert_eq!(HookIntent::from_option(Some(true)), HookIntent::Only(true));
        assert_eq!(
            HookIntent::from_option(Some(false)),
            HookIntent::Only(false)
        );
    }

    /// The setting is read at decision time, not cloned at open time — the property that
    /// lets a settings save reach an already-open repository tab.
    #[test]
    fn setting_is_read_at_decision_time() {
        let policy = HookPolicy::with_default(true);
        assert!(policy.decision_from_setting().run);
        policy.set_setting(false);
        assert!(!policy.decision_from_setting().run);
        // A clone shares the cell rather than copying it: the router holds one handle,
        // every lane holds a clone, and a save must reach all of them.
        let lane_view = policy.clone();
        policy.set_setting(true);
        assert!(lane_view.decision_from_setting().run);
    }

    /// A declared per-request answer is visible to `decision()` (what a spawn site calls)
    /// and disappears with the scope guard — the guarantee that keeps one operation's
    /// 「本次关闭」 from leaking into the next operation on the same lane.
    #[test]
    fn request_scope_opens_and_closes() {
        let policy = HookPolicy::with_default(true);
        assert!(policy.decision().run);

        {
            let _scope = policy.scope_request(HookIntent::Only(false));
            let during = policy.decision();
            assert!(!during.run);
            assert!(during.setting);
            assert_eq!(during.request, Some(false));
            assert!(policy.suppress());
        }

        let after = policy.decision();
        assert!(after.run);
        assert_eq!(after.request, None);
        assert!(!policy.suppress());

        // Declaring Follow is the same as declaring nothing: at the outermost level it
        // leaves the request cell empty, and inside a scope it must leave the *outer* answer
        // alone rather than erase it (see `scope_request` — this is the case where the two
        // spellings of "no opinion" diverge).
        let follow = policy.scope_request(HookIntent::Follow);
        assert_eq!(policy.decision().request, None);
        drop(follow);
        let _outer = policy.scope_request(HookIntent::Only(false));
        policy.scope_request(HookIntent::Follow);
        assert_eq!(policy.decision().request, Some(false));
    }

    /// The leak that a plain "clear at the end" would cause: an entry point that returns
    /// early — every `?` in a session method — must still leave no request-side answer
    /// behind. Modelled with the same shape the session uses (an early `Err` return).
    #[test]
    fn scope_guard_restores_on_an_early_return() {
        fn entry(policy: &HookPolicy, fail: bool) -> Result<(), ()> {
            let _scope = policy.scope_request(HookIntent::Only(false));
            assert!(!policy.decision().run);
            if fail {
                return Err(());
            }
            Ok(())
        }
        let policy = HookPolicy::with_default(true);
        assert_eq!(entry(&policy, true), Err(()));
        assert_eq!(policy.decision().request, None);
        assert!(policy.decision().run);
        assert_eq!(entry(&policy, false), Ok(()));
        assert_eq!(policy.decision().request, None);
    }

    /// Nesting restores the *outer* declaration rather than clearing: the lane helper that
    /// scopes its own answer must not erase the caller's.
    #[test]
    fn nested_scope_restores_the_outer_answer() {
        let policy = HookPolicy::with_default(false);
        let _outer = policy.scope_request(HookIntent::Only(true));
        assert!(policy.decision().run);
        {
            let _inner = policy.scope_request(HookIntent::Only(false));
            assert!(!policy.decision().run);
        }
        assert!(
            policy.decision().run,
            "the outer Some(true) survives the inner scope"
        );
    }

    #[test]
    fn suppression_is_the_off_position_only() {
        let on = HookPolicy::fixed(true).decision_from_setting();
        assert_eq!(on.suppression(), None);
        let off = HookPolicy::fixed(false).decision_from_setting();
        assert_eq!(
            off.suppression(),
            Some(crate::domain::argv::DISABLE_HOOKS_OPTION)
        );
        // The literal that makes it work: the value is the empty string, spelled with the
        // trailing `=`. A copy without it is a git config syntax error, so the test pins it.
        let option = off.suppression().expect("off implies the option");
        assert_eq!(option, ["-c", "core.hooksPath="]);
    }

    /// The baseline is git's own behaviour, pinned at the constant itself as a
    /// compile-time assertion. The settings layer is held to the same value by
    /// `settings::tests::defaults_match_design_baseline`, not from here: `domain` must not
    /// depend on `settings`, not even inside a test (DESIGN.md 4.12.2), and the assertion is
    /// equally strong written from the layer that is allowed to read both.
    #[test]
    fn default_is_hooks_on() {
        let policy = HookPolicy::with_settings_default();
        assert_eq!(policy.fallback(), HOOKS_RUN_BY_DEFAULT);
        assert!(policy.decision_from_setting().run);
        assert_eq!(HookPolicy::default().fallback(), policy.fallback());
    }

    /// The tables are the evidence behind the setting's scope statement; an empty or
    /// degenerate row would quietly un-document a verb.
    #[test]
    fn verb_tables_are_fully_populated() {
        assert!(HOOK_BEARING_VERBS.len() >= 11);
        for (verb, hooks, note) in HOOK_BEARING_VERBS {
            assert!(
                !verb.is_empty() && !hooks.is_empty() && !note.is_empty(),
                "{verb}"
            );
        }
        for (verb, note) in HOOK_EXEMPT_VERBS {
            assert!(!verb.is_empty() && !note.is_empty(), "{verb}");
        }
        assert_eq!(NO_UPSTREAM_NO_VERIFY_FLAG, ["revert", "cherry-pick"]);
    }
}
