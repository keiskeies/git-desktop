//! Session capacity and eviction policy (DESIGN.md 4.7 / 5.6).
//!
//! DESIGN 4.7 caps the workspace at a number of repository tabs and says that
//! going over the cap must release the least recently used *Suspended* session
//! rather than refuse the open. This module owns that decision and nothing else:
//! it tracks recency and how droppable each slot is, and answers two questions
//! for [`RepoRouter`](crate::app::router::RepoRouter) — "may I open another
//! repository, and what must I release first" and "which session is the oldest
//! releasable one".
//!
//! # What this module deliberately does not know
//!
//! It does not store a session lifecycle state.
//! [`RepoSessionState`](crate::domain::state::RepoSessionState) is the single
//! authority for liveness and validates its own transitions, and a second copy
//! of that state here would be free to drift out of step with it — the failure
//! mode being a tab that is closed on screen while its session is still
//! considered open (or the reverse, a slot that occupies the cap forever). The
//! [`Slot::suspended`] flag here answers only "has the router already released
//! this session's watcher and caches", which is the fact eviction needs; the
//! router keeps the two in step at the one place it changes either.
//!
//! It also owns no clock. Recency in an LRU is a *relative* order, so
//! [`touch`](SuspensionLedger::touch) stamps entries from an internal counter
//! that advances once per recorded use. An external clock would add a
//! monotonicity assumption and a time source to inject, and would buy nothing:
//! nothing here needs to know how long a session has been idle, only which idle
//! session has been idle longest.

use crate::domain::ids::RepoId;
use std::collections::HashMap;

/// Fallback cap of simultaneously open repository tabs (DESIGN.md 4.7 「默认最多
/// 10 个仓库标签」).
///
/// The number is the design's default, not a measured limit: it is chosen so the
/// tab strip stays readable at the 1280px minimum window width (5.2) and so the
/// worst case stays inside the memory budget — one active tab at 100–150MB plus
/// suspended tabs at <= 10MB each (5.6) fits well under a 1GB envelope. It is now
/// the *fallback* rather than the ceiling: the setting surfaced since this
/// constant was written is `behavior.maxOpenRepos`
/// ([`crate::settings::DEFAULT_MAX_OPEN_REPOS`] is derived from here, so the two
/// cannot drift), and [`SuspensionLedger::with_capacity`] keeps taking the bound
/// as data, which is what let that setting land without touching the policy.
pub const MAX_OPEN_REPOS: usize = 10;

/// Answer to "may I open one more repository?".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    /// The cap leaves room: open without touching an existing session.
    Admit,
    /// The cap is reached. Release this session first, then open.
    ///
    /// Returning the victim rather than releasing it inside the ledger is
    /// deliberate: releasing a session means dropping its watcher, its caches
    /// and possibly its session credentials, which is the router's job, and the
    /// caller needs the id in hand to emit the tab event before the open
    /// proceeds.
    EvictThenAdmit(RepoId),
    /// The cap is reached and no session may be released.
    ///
    /// Distinct from [`Admission::EvictThenAdmit`] because the user-facing
    /// response is different: one is a silent optimisation, the other needs the
    /// `error.too_many_repositories` sentence telling the user to close a tab.
    Refused,
}

/// One repository slot: what makes it droppable, and when it was last used.
///
/// `suspended` and `job_pinned` are two flags rather than one "evict class"
/// because they are reported by two independent lanes — the tab lane and the job
/// lane — and arrive in whichever order the scheduler picks. A single enum would
/// have to decide, at write time, which of the two overrode the other; the
/// measured answer (see `a_job_in_flight_pins_whatever_order_the_news_arrive_in`)
/// is that neither may override the other, because the failure being prevented is
/// throwing away work the user started.
#[derive(Debug)]
struct Slot {
    /// The router has released this session's watcher and in-memory caches and
    /// kept only the disk snapshot (DESIGN 4.7 挂起).
    suspended: bool,
    /// A job is in flight for this repository, so releasing it would abandon work
    /// the user started (DESIGN 4.12.3 gives a running job a mailbox and a
    /// cancellation token and no way to resume it elsewhere).
    job_pinned: bool,
    /// Value of [`SuspensionLedger::clock`] at the slot's most recent use.
    last_used: u64,
}

impl Slot {
    /// Suspended *and* idle: the pool DESIGN 4.7 names for eviction. The disk
    /// snapshot survives, so the cost of releasing one is a re-read on the next
    /// visit and no lost work.
    fn evictable(&self) -> bool {
        self.suspended && !self.job_pinned
    }
}

/// Recency and droppability of the open repository slots.
///
/// Selection is a linear scan rather than an O(1) linked-hash LRU: the number of
/// entries is bounded by the configured cap ([`MAX_OPEN_REPOS`] as fallback; the
/// `behavior.maxOpenRepos` setting has been clamped to a tab strip a human has to
/// read long before it reaches the memory bound in
/// [`crate::settings::MAX_OPEN_REPOS_MAX`]), so the linked
/// structure would be pure cost — more code, more invariants, same answer.
#[derive(Debug)]
pub struct SuspensionLedger {
    capacity: usize,
    /// Advances once per recorded use; see the module note about owning no clock.
    clock: u64,
    entries: HashMap<RepoId, Slot>,
}

impl Default for SuspensionLedger {
    fn default() -> Self {
        Self::new()
    }
}

impl SuspensionLedger {
    /// Ledger at the design default cap.
    pub fn new() -> Self {
        Self::with_capacity(MAX_OPEN_REPOS)
    }

    /// Ledger at an explicit cap. Tests use this to reach the boundary without
    /// allocating ten sessions; the `behavior.maxOpenRepos` setting comes in
    /// through here (via the router) rather than through a second constant.
    pub fn with_capacity(capacity: usize) -> Self {
        // A zero cap is not a usable workspace: no repository could ever be
        // opened. Clamping to one leaves exactly one degenerate case — "one tab,
        // it is busy, so refuse" — which is a real answer the user can act on.
        Self {
            capacity: capacity.max(1),
            clock: 0,
            entries: HashMap::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Re-set the cap at runtime (`behavior.maxOpenRepos` saved while the app
    /// runs). Like [`with_capacity`](Self::with_capacity), zero clamps to one —
    /// the setting is clamped in `Settings::normalize` long before this, so a
    /// zero here only guards hand-built callers, not the settings path.
    ///
    /// Growing is the whole change: entries that could not be admitted before
    /// arrive on the next `admit`. Shrinking below [`len`](Self::len) leaves the
    /// entries in place — releasing them means closing sessions, which is the
    /// router's job, so the router runs its eviction pass right after calling
    /// this (see `RepoRouter::set_ledger_capacity`); the ledger only stops
    /// admitting new work until the count falls back under the cap.
    pub fn set_capacity(&mut self, capacity: usize) {
        self.capacity = capacity.max(1);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, repo_id: &RepoId) -> bool {
        self.entries.contains_key(repo_id)
    }

    /// Record that a repository is now occupying a slot, as most recently used.
    ///
    /// Re-registering an open repository is allowed and only refreshes recency:
    /// `RepoId` is derived from the repository path (DESIGN 4.7, one session per
    /// path), so opening an already-open path arrives here rather than at a
    /// second code path, and the answer must be "bring it forward", not "two
    /// slots for one repository".
    pub fn register(&mut self, repo_id: &RepoId) {
        self.clock = self.clock.wrapping_add(1);
        let last_used = self.clock;
        self.entries
            .entry(repo_id.clone())
            .and_modify(|slot| slot.last_used = last_used)
            .or_insert(Slot {
                // A session opens because the user asked for it: it is the
                // active tab, not suspended. The flag is set rather than
                // defaulted so that only an explicit [`suspend`] can ever make a
                // slot droppable — a session that dies between open and first
                // use must not be the one evicted.
                suspended: false,
                // Whether a job is already in flight is unknown here, and
                // assuming "no" is the safe direction: the job lane pins
                // explicitly when it starts work, and a slot with no pin and no
                // suspension is still not evictable (`Slot::evictable`).
                job_pinned: false,
                last_used,
            });
    }

    /// Record use without changing droppability: the tab was clicked, a command
    /// ran against it, a watcher event landed.
    ///
    /// Unknown ids are ignored rather than inserted. Touches come from user
    /// actions *and* from jobs and watcher callbacks that outlive the session
    /// that started them; resurrecting a closed session's slot here would put a
    /// phantom back into the cap and, worse, back into the eviction pool.
    /// Ignoring is the only answer that is wrong in no case.
    pub fn touch(&mut self, repo_id: &RepoId) {
        self.clock = self.clock.wrapping_add(1);
        if let Some(slot) = self.entries.get_mut(repo_id) {
            slot.last_used = self.clock;
        }
    }

    /// A job started for this repository: it may not be dropped silently.
    pub fn pin(&mut self, repo_id: &RepoId) {
        if let Some(slot) = self.entries.get_mut(repo_id) {
            slot.job_pinned = true;
        }
    }

    /// The job finished (or was cancelled), so the slot's own state decides.
    pub fn release_pin(&mut self, repo_id: &RepoId) {
        if let Some(slot) = self.entries.get_mut(repo_id) {
            slot.job_pinned = false;
        }
    }

    /// The session was suspended: watcher off, in-memory caches gone, disk
    /// snapshot kept (DESIGN 4.7).
    ///
    /// Returns whether the id was known, so a router that has to move the
    /// session's own state machine as well can tell "already gone" from
    /// "suspended now" without a second lookup.
    ///
    /// Suspending is deliberately *not* a touch. It is caused by the click that
    /// lands on a different tab, and that click already stamps the new tab;
    /// stamping the tab being left would make it the newest entry and therefore
    /// the last candidate, inverting the ordering the user's own behaviour just
    /// produced. Recency belongs to the touches.
    pub fn suspend(&mut self, repo_id: &RepoId) -> bool {
        match self.entries.get_mut(repo_id) {
            Some(slot) => {
                slot.suspended = true;
                true
            }
            None => false,
        }
    }

    /// The session stopped being suspended; it is the user's again.
    ///
    /// Re-activating *is* a use, unlike suspending: the user just asked to see
    /// this repository.
    pub fn resume(&mut self, repo_id: &RepoId) {
        if let Some(slot) = self.entries.get_mut(repo_id) {
            self.clock = self.clock.wrapping_add(1);
            slot.last_used = self.clock;
            slot.suspended = false;
        }
    }

    /// The tab was closed: the slot is free.
    pub fn forget(&mut self, repo_id: &RepoId) -> bool {
        self.entries.remove(repo_id).is_some()
    }

    /// Whether this session's watcher and caches have already been released.
    pub fn is_suspended(&self, repo_id: &RepoId) -> bool {
        self.entries.get(repo_id).is_some_and(|slot| slot.suspended)
    }

    /// Whether a job currently holds this slot unevictable.
    ///
    /// Separate from [`is_evictable`] because the router asks a different
    /// question there: eviction asks "may this session be dropped", while
    /// *parking* the tab the user just switched away from has to ask "is work
    /// still running here". A pinned repository stays Active — releasing its
    /// watcher and change cache while a fetch is in flight would take the files
    /// out from under a running operation, which is worse than one Active tab
    /// more than the design allows.
    pub fn is_pinned(&self, repo_id: &RepoId) -> bool {
        self.entries
            .get(repo_id)
            .is_some_and(|slot| slot.job_pinned)
    }

    /// Whether the ledger would consider this session droppable right now.
    ///
    /// Independent of [`pick_victim`] because the router needs to ask the
    /// question about one specific repository — before dropping a tab in favour
    /// of another window, for instance — rather than asking "who is next".
    pub fn is_evictable(&self, repo_id: &RepoId) -> bool {
        self.entries.get(repo_id).is_some_and(Slot::evictable)
    }

    /// The least recently used session the router is allowed to drop.
    ///
    /// `evictable` is how the router excludes what the ledger cannot see: a
    /// session whose state machine is mid-transition, a detached worktree
    /// checkout, or a repository holding session-scoped credentials whose loss
    /// would cost the user a re-entry. `None` means "ask the user", which is a
    /// different UX from "just do it" and is why the two are not collapsed.
    pub fn pick_victim(&self, evictable: impl Fn(&RepoId) -> bool) -> Option<RepoId> {
        self.entries
            .iter()
            .filter(|(id, slot)| slot.evictable() && evictable(id))
            // Oldest stamp first. A strict `min_by` keeps the first entry found
            // when two share a stamp, which can only happen after `clock` wraps;
            // a stable answer matters more there than which one wins.
            .min_by(|a, b| a.1.last_used.cmp(&b.1.last_used))
            .map(|(id, _)| id.clone())
    }

    /// Decide whether another repository may be opened, and what it costs.
    ///
    /// `candidate` is excluded from the victim pool: opening a path that is
    /// already open refreshes that slot ([`register`](Self::register)) and must
    /// never evict the very session it is re-opening.
    pub fn admit(&self, candidate: &RepoId, evictable: impl Fn(&RepoId) -> bool) -> Admission {
        if self.entries.len() < self.capacity || self.entries.contains_key(candidate) {
            return Admission::Admit;
        }
        match self.pick_victim(|id| id != candidate && evictable(id)) {
            Some(victim) => Admission::EvictThenAdmit(victim),
            None => Admission::Refused,
        }
    }

    /// Slots ordered most recently used first.
    ///
    /// Not used by the eviction decision (a single minimum); it exists so the
    /// order is assertable, and so a future "several tabs are suspended, close
    /// the oldest?" prompt can show the order it will act on rather than a guess
    /// at it.
    pub fn most_recent_first(&self) -> Vec<RepoId> {
        let mut ordered: Vec<&RepoId> = self.entries.keys().collect();
        ordered.sort_by(|a, b| {
            self.entries[b]
                .last_used
                .cmp(&self.entries[a].last_used)
                // Ids break any remaining tie so the order is deterministic;
                // `HashMap` iteration order is deliberately not part of it.
                .then_with(|| b.cmp(a))
        });
        ordered.into_iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> RepoId {
        RepoId::new(name)
    }

    /// Everything suspended and therefore droppable, the state a router reaches
    /// after the user has clicked through several tabs.
    fn suspended_ledger(cap: usize, names: &[&str]) -> SuspensionLedger {
        let mut ledger = SuspensionLedger::with_capacity(cap);
        for name in names {
            ledger.register(&id(name));
            ledger.suspend(&id(name));
        }
        ledger
    }

    #[test]
    fn default_capacity_is_the_design_cap() {
        assert_eq!(SuspensionLedger::new().capacity(), MAX_OPEN_REPOS);
        assert_eq!(
            MAX_OPEN_REPOS, 10,
            "DESIGN.md 4.7 「默认最多 10 个仓库标签」"
        );
    }

    #[test]
    fn a_zero_capacity_cannot_lock_the_workspace_out() {
        // Clamped to one: the first repository may always be opened, and the
        // session being opened is never its own victim.
        let ledger = SuspensionLedger::with_capacity(0);
        assert_eq!(ledger.capacity(), 1);
        assert_eq!(
            ledger.admit(&id("a"), |_| true),
            Admission::Admit,
            "a cap of zero must not refuse every open"
        );
    }

    /// The mid-session door for `behavior.maxOpenRepos`: the number changes, the
    /// entries wait for the router's release pass. A ledger that truncated entries
    /// itself would be closing sessions it does not own — `set_capacity` only
    /// changes what `admit` allows from now on.
    #[test]
    fn set_capacity_moves_the_cap_without_touching_entries() {
        let mut ledger = suspended_ledger(4, &["a", "b", "c"]);
        ledger.set_capacity(2);
        assert_eq!(ledger.capacity(), 2);
        assert_eq!(ledger.len(), 3, "releasing sessions is the router's job");
        // Over cap now, so admitting a new repository needs a victim immediately.
        assert!(matches!(
            ledger.admit(&id("d"), |_| true),
            Admission::EvictThenAdmit(_)
        ));
        // Growing needs no ceremony: the next admit simply has room again.
        ledger.set_capacity(5);
        assert_eq!(ledger.admit(&id("d"), |_| true), Admission::Admit);
        // Same zero-clamp as `with_capacity`: no configuration locks the workspace.
        ledger.set_capacity(0);
        assert_eq!(ledger.capacity(), 1);
    }

    #[test]
    fn opening_below_the_cap_needs_no_victim() {
        let mut ledger = SuspensionLedger::new();
        ledger.register(&id("a"));
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger.admit(&id("b"), |_| true), Admission::Admit);
        assert!(ledger.pick_victim(|_| true).is_none());
        // Active, so not droppable even though nothing pins it.
        assert!(!ledger.is_evictable(&id("a")));
    }

    #[test]
    fn a_session_becomes_droppable_only_once_suspended() {
        let mut ledger = SuspensionLedger::new();
        ledger.register(&id("a"));
        assert!(
            ledger.pick_victim(|_| true).is_none(),
            "the session the user just opened must not be a candidate"
        );
        assert!(ledger.suspend(&id("a")));
        assert!(ledger.is_suspended(&id("a")));
        assert!(ledger.is_evictable(&id("a")));
        assert_eq!(ledger.pick_victim(|_| true), Some(id("a")));
    }

    #[test]
    fn the_oldest_suspended_session_is_the_victim() {
        let mut ledger = suspended_ledger(3, &["first", "second", "third"]);
        ledger.touch(&id("first"));
        assert_eq!(ledger.pick_victim(|_| true), Some(id("second")));
        ledger.touch(&id("second"));
        assert_eq!(ledger.pick_victim(|_| true), Some(id("third")));
    }

    #[test]
    fn suspending_does_not_move_a_session_in_the_recency_order() {
        // Suspension follows the click *away* from a tab; the click that caused
        // it already touched the new tab. Stamping the suspended session would
        // make the tab the user just left the last one standing.
        let mut ledger = SuspensionLedger::with_capacity(2);
        ledger.register(&id("a"));
        ledger.register(&id("b"));
        ledger.suspend(&id("a"));
        ledger.suspend(&id("b"));
        assert_eq!(ledger.most_recent_first(), vec![id("b"), id("a")]);
        assert_eq!(ledger.pick_victim(|_| true), Some(id("a")));
    }

    #[test]
    fn resuming_undrops_a_session_and_brings_it_forward() {
        let mut ledger = suspended_ledger(2, &["a", "b"]);
        ledger.resume(&id("a"));
        assert!(!ledger.is_suspended(&id("a")));
        assert!(!ledger.is_evictable(&id("a")));
        assert_eq!(ledger.most_recent_first(), vec![id("a"), id("b")]);
        assert_eq!(ledger.pick_victim(|_| true), Some(id("b")));
    }

    #[test]
    fn a_job_in_flight_pins_whatever_order_the_news_arrive_in() {
        // The tab lane and the job lane are independent, so both orders are
        // reachable, and neither may leave a busy session evictable.
        let mut ledger = SuspensionLedger::new();
        ledger.register(&id("a"));
        ledger.pin(&id("a"));
        ledger.suspend(&id("a"));
        assert!(ledger.is_suspended(&id("a")), "the watcher is still off");
        assert!(
            !ledger.is_evictable(&id("a")),
            "…but the job still owns the session"
        );
        assert!(ledger.pick_victim(|_| true).is_none());
        ledger.release_pin(&id("a"));
        assert_eq!(ledger.pick_victim(|_| true), Some(id("a")));

        let mut ledger = SuspensionLedger::new();
        ledger.register(&id("b"));
        ledger.suspend(&id("b"));
        ledger.pin(&id("b"));
        assert!(ledger.pick_victim(|_| true).is_none());
        ledger.release_pin(&id("b"));
        assert_eq!(ledger.pick_victim(|_| true), Some(id("b")));
    }

    /// The router parks the tab the user switched away from, and parking must
    /// skip a repository whose job is still running. `is_evictable` cannot answer
    /// that — it also requires `suspended`, which is exactly the flag being set —
    /// so the pin has to be readable on its own.
    #[test]
    fn a_pin_is_readable_without_the_eviction_question() {
        let mut ledger = SuspensionLedger::new();
        ledger.register(&id("a"));
        assert!(!ledger.is_pinned(&id("a")));
        ledger.pin(&id("a"));
        assert!(ledger.is_pinned(&id("a")));
        // An unknown id has no job, which is the answer a router racing a closed
        // tab needs; `pin` ignoring unknown ids and `is_pinned` answering "no"
        // have to agree.
        ledger.forget(&id("a"));
        assert!(!ledger.is_pinned(&id("a")));
    }

    #[test]
    fn the_router_can_veto_a_candidate_it_cannot_release() {
        let ledger = suspended_ledger(2, &["a", "b"]);
        // `b` is more recent, so `a` would be the victim if the router allowed it.
        assert_eq!(ledger.pick_victim(|_| true), Some(id("a")));
        assert_eq!(
            ledger.pick_victim(|candidate| candidate != &id("a")),
            Some(id("b")),
            "the router's own exclusions must be honoured"
        );
        assert_eq!(ledger.pick_victim(|_| false), None);
    }

    #[test]
    fn at_the_cap_a_suspended_session_is_released_not_the_open_refused() {
        // The whole point of DESIGN 4.7: ten tabs are a tab strip, not a limit on
        // the user's day. Refusing is the last resort, not the first answer.
        let mut ledger = suspended_ledger(3, &["a", "b", "c"]);
        assert_eq!(
            ledger.admit(&id("d"), |_| true),
            Admission::EvictThenAdmit(id("a"))
        );
        ledger.forget(&id("a"));
        ledger.register(&id("d"));
        assert_eq!(ledger.len(), 3);
        assert_eq!(
            ledger.admit(&id("e"), |_| true),
            Admission::EvictThenAdmit(id("b"))
        );
    }

    #[test]
    fn at_the_cap_with_nothing_releasable_the_open_is_refused() {
        let mut ledger = SuspensionLedger::with_capacity(2);
        ledger.register(&id("a"));
        ledger.register(&id("b"));
        assert_eq!(ledger.admit(&id("c"), |_| true), Admission::Refused);
        // …and the refusal is recoverable by the user, not permanent.
        ledger.suspend(&id("a"));
        assert_eq!(
            ledger.admit(&id("c"), |_| true),
            Admission::EvictThenAdmit(id("a"))
        );
    }

    #[test]
    fn reopening_an_open_repository_never_evicts_anything() {
        let mut ledger = suspended_ledger(3, &["a", "b", "c"]);
        ledger.register(&id("b"));
        assert_eq!(
            ledger.admit(&id("b"), |_| true),
            Admission::Admit,
            "an open is a re-focus of an existing tab, not a new tab"
        );
        assert_eq!(ledger.most_recent_first()[0], id("b"));
        assert_eq!(ledger.len(), 3, "one path must not occupy two slots");
    }

    #[test]
    fn reopening_a_busy_repository_does_not_evict_it() {
        // `admit` excludes the candidate from the pool for the whole decision, so
        // a suspended-but-pinned candidate cannot be laundered into a victim by
        // opening the same path twice.
        let mut ledger = suspended_ledger(2, &["a", "b"]);
        ledger.pin(&id("b"));
        ledger.register(&id("b"));
        assert_eq!(ledger.admit(&id("b"), |_| true), Admission::Admit);
        assert!(!ledger.is_evictable(&id("b")));
    }

    #[test]
    fn a_touch_from_a_dead_session_never_resurrects_a_slot() {
        // Jobs and watcher callbacks outlive the session that started them.
        let mut ledger = suspended_ledger(2, &["a", "b"]);
        assert!(ledger.forget(&id("a")));
        assert!(!ledger.forget(&id("a")));
        ledger.touch(&id("a"));
        assert_eq!(ledger.len(), 1);
        assert!(!ledger.contains(&id("a")));
        assert!(
            !ledger.suspend(&id("a")),
            "suspending a closed session is a no-op"
        );
        assert!(!ledger.is_suspended(&id("a")));
        ledger.resume(&id("a"));
        assert_eq!(ledger.len(), 1);
        ledger.pin(&id("a"));
        ledger.release_pin(&id("a"));
        assert_eq!(ledger.len(), 1);
    }

    #[test]
    fn eviction_order_is_visible_and_deterministic() {
        let mut ledger = suspended_ledger(4, &["a", "b", "c", "d"]);
        ledger.touch(&id("b"));
        ledger.touch(&id("d"));
        assert_eq!(
            ledger.most_recent_first(),
            vec![id("d"), id("b"), id("c"), id("a")]
        );
    }

    #[test]
    fn the_cap_holds_under_any_sequence_of_router_calls() {
        // Property: no sequence of registrations, suspensions, pins and touches
        // grows the ledger past its capacity, and a victim is only ever a
        // suspended, unpinned slot. These are the two invariants the router relies
        // on to keep "at most N tabs" and "we never drop busy work" true while the
        // user opens, closes and switches tabs in whatever order they produce.
        use proptest::prelude::*;

        fn step(ledger: &mut SuspensionLedger, which: u8, op: u8, evictable: bool) {
            let repo = id(&format!("r{}", which % 6));
            match op % 6 {
                0 => match ledger.admit(&repo, |_| evictable) {
                    Admission::Admit => ledger.register(&repo),
                    Admission::EvictThenAdmit(victim) => {
                        assert!(ledger.is_evictable(&victim));
                        assert_ne!(victim, repo);
                        ledger.forget(&victim);
                        ledger.register(&repo);
                    }
                    // Nothing may be released, so the open fails: no slot is
                    // added. A router that added one here would break its own cap.
                    Admission::Refused => {}
                },
                1 => {
                    ledger.suspend(&repo);
                }
                2 => {
                    ledger.resume(&repo);
                }
                3 => {
                    ledger.pin(&repo);
                }
                4 => {
                    ledger.release_pin(&repo);
                }
                _ => {
                    ledger.touch(&repo);
                    ledger.forget(&repo);
                }
            }
        }

        proptest!(|(ops: Vec<(u8, u8, bool)>)| {
            let mut ledger = SuspensionLedger::with_capacity(3);
            for (which, op, evictable) in &ops {
                step(&mut ledger, *which, *op, *evictable);
                assert!(ledger.len() <= ledger.capacity());
                if let Some(victim) = ledger.pick_victim(|_| true) {
                    assert!(ledger.is_evictable(&victim));
                }
            }
        });
    }
}
