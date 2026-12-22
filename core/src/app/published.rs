//! The router's published-snapshot ledger.
//!
//! ## Why this exists
//!
//! `DESIGN.md` 4.6: 「写操作排队并串行化；写期间新读请求可取消重发，不阻塞 UI」.
//! Every action on a repository goes through `RepoRouter::with_session`, which holds the
//! per-session `Mutex<RepoSession>` for the whole call. A fetch, pull or push runs *inside*
//! that hold and can take minutes; while it does, any `fetch_snapshot` for the same
//! repository parks on the mutex — and because the read lane is finite
//! (`READ_LANE_MAX_THREADS`), one fetching repository starves every other tab's reads.
//!
//! The ledger is the read side of that fix: every snapshot the router publishes to the UI
//! is also stored here, and `fetch_snapshot` answers a *pinned* repository (one with a job
//! in flight, per the suspension ledger) from this cell without ever touching the session
//! mutex. The answer is the last snapshot the UI already saw, which is exactly the
//! "stale-but-current, never blocked" contract §4.6 asks for.
//!
//! ## Ordering
//!
//! `publish` overwrites only when `snapshot.generation >= the generation already stored`.
//! The comparison is against the *stored snapshot*, not against the session's generation
//! cell: `RepoSession::next_generation` locks that cell to bump it and releases it before
//! the snapshot is built, so minting and publication are never inside one critical section
//! and a lock on the cell could not order anything. What does order the pair is that both
//! live in one `Snapshot` — `generation` is a field of the value being stored — so the
//! stored value's own generation is the whole history the guard needs. Two publishers whose
//! scans minted N and N-1 can enter the entry cell in either order; the older one leaves
//! `false` and the newer one's value stands.
//!
//! Equal generations are admitted, for the two arrivals that legitimately re-publish a
//! number the cell already holds; `publish` states them. The entry cell itself is a leaf
//! lock (nothing is called while it is held), which keeps the ledger out of the
//! registry-vs-session lock-order conversation entirely.
//!
//! ## Memory, measured honestly
//!
//! `DESIGN.md` 3 budgets 「挂起仓库成本 | 每个非活动仓库（无监听、无内存缓存） | ≤ 10MB」,
//! enforced by `BUDGET_SUSPEND_BYTES_PER_REPO` in the envelope bench (D37). An entry here
//! costs one `Snapshot` clone per **open** repository — the same shape
//! `RepoSession::changes_cache` already holds, so the marginal cost over today's Active
//! footprint is one duplicate of the working-tree change list plus the status DTO. That is
//! small relative to the 10 MB line for typical repositories. The honest caveat:
//! `Snapshot::changes` is a `Vec<ChangeDto>` with no cap — on a repository with hundreds of
//! thousands of changes the duplicate can pass 10 MB on its own. The ledger does not invent a
//! byte budget for it: entries are pruned when the repository closes (the only unbounded axis
//! is the number of *open* tabs, which the tab-count rules already bound), and the duplicate
//! dies with the session it mirrors. A cap on `changes` itself would be a `Snapshot` design
//! change, out of scope here. The 10 MB row is a *suspended*-repository budget and the ledger
//! never outlives a session, so nothing here claims to be inside that row — it is the yardstick
//! this section is measured against, and the caveat above says where the yardstick stops.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::api::Snapshot;
use crate::domain::ids::RepoId;

#[derive(Default)]
pub struct PublishedSnapshots {
    entries: Mutex<HashMap<RepoId, Arc<Mutex<Option<Snapshot>>>>>,
}

impl PublishedSnapshots {
    /// The last published snapshot for `id`, if one exists.
    pub fn get(&self, id: &RepoId) -> Option<Snapshot> {
        // Look the entry up without holding the map lock across the cell lock: the Arc clone
        // releases the map guard first, so `get` can never be a holder in a cycle.
        let entry = self
            .entries
            .lock()
            .ok()
            .and_then(|entries| entries.get(id).cloned())?;
        entry.lock().ok().and_then(|cell| cell.clone())
    }

    /// Store `snapshot` unless a *newer* generation is already published.
    ///
    /// Equal generations are admitted on purpose: `RepoSession::fetch_snapshot` replays
    /// the cached scan at the generation it was minted at without bumping the cell, and
    /// a warm re-open republishes a replayed snapshot whose generation the cell was
    /// already seeded to (`RepoSession::open_with_cache` only ever moves the cell up).
    /// Both arrivals read as `==`, and both are authoritative — refusing `==` would
    /// strand the live snapshot outside the ledger while the pinned fast path kept
    /// answering from whatever older value survived there.
    pub fn publish(&self, snapshot: &Snapshot) -> bool {
        // The guard compares against the stored snapshot's own generation. Minting is not
        // held under any lock that reaches here (see the module doc), and the generation a
        // snapshot carries travels inside it, so the stored value is the only authority this
        // cell can read without adding a lock the rest of the code does not keep.
        let key = RepoId::new(snapshot.repo_id.as_str());
        let entry = {
            let Ok(mut entries) = self.entries.lock() else {
                return false;
            };
            or_insert_owned_entry(&mut entries, &key)
        };
        let Ok(mut cell) = entry.lock() else {
            return false;
        };
        if cell
            .as_ref()
            .is_some_and(|stored| stored.generation > snapshot.generation)
        {
            return false;
        }
        *cell = Some(snapshot.clone());
        true
    }

    /// Drop every entry whose repository is no longer in `active`.
    pub fn prune_active(&mut self, active: &HashSet<RepoId>) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.retain(|id, _| active.contains(id));
        }
    }

    /// Number of repositories holding a published entry.
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .map(|entries| entries.len())
            .unwrap_or_default()
    }

    /// `true` when no repository holds a published entry; defined through
    /// [`Self::len`] so the two can never disagree.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn or_insert_owned_entry(
    entries: &mut HashMap<RepoId, Arc<Mutex<Option<Snapshot>>>>,
    id: &RepoId,
) -> Arc<Mutex<Option<Snapshot>>> {
    entries
        .entry(id.clone())
        .or_insert_with(|| Arc::new(Mutex::new(None)))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(repo: &str, generation: u64) -> Snapshot {
        Snapshot {
            schema_version: crate::api::SCHEMA_VERSION,
            repo_id: repo.to_string(),
            repo_root: format!("/repo/{repo}"),
            head: None,
            head_branch: None,
            detached: false,
            generation,
            status: crate::api::StatusDto::default(),
            changes: Vec::new(),
            module_roots: Vec::new(),
            shallow: false,
        }
    }

    #[test]
    fn publish_refuses_an_older_generation() {
        let id = RepoId::new("repo-a");
        let ledger = PublishedSnapshots::default();
        assert!(ledger.publish(&snapshot("repo-a", 3)));
        // A stale scan that minted earlier must not clobber the newer publication —
        // the out-of-order arrival the stored-generation guard exists for. Nothing outside
        // the stored value orders the two calls, so this is the whole defence.
        assert!(!ledger.publish(&snapshot("repo-a", 2)));
        assert_eq!(ledger.get(&id).unwrap().generation, 3);
    }

    #[test]
    fn publish_admits_an_equal_generation() {
        // Equal must be admitted: `fetch_snapshot` replays the cached scan at its
        // minted generation without touching the cell, and a warm re-open publishes a
        // replay whose generation the cell was seeded up to — both read `==`. Refusing
        // that would leave the live snapshot unpublished while the ledger answers
        // pinned reads from an older value.
        let id = RepoId::new("repo-a");
        let ledger = PublishedSnapshots::default();
        assert!(ledger.publish(&snapshot("repo-a", 5)));
        assert!(ledger.publish(&snapshot("repo-a", 5)));
        assert_eq!(ledger.get(&id).unwrap().generation, 5);
    }

    #[test]
    fn publish_admits_a_newer_generation() {
        let id = RepoId::new("repo-a");
        let ledger = PublishedSnapshots::default();
        assert!(ledger.publish(&snapshot("repo-a", 5)));
        assert!(ledger.publish(&snapshot("repo-a", 6)));
        assert_eq!(ledger.get(&id).unwrap().generation, 6);
    }

    #[test]
    fn prune_active_keeps_only_live_repositories() {
        let mut ledger = PublishedSnapshots::default();
        assert!(ledger.publish(&snapshot("stay", 1)));
        assert!(ledger.publish(&snapshot("leave", 1)));
        assert_eq!(ledger.len(), 2);
        let mut active = HashSet::new();
        active.insert(RepoId::new("stay"));
        ledger.prune_active(&active);
        assert_eq!(ledger.len(), 1);
        assert!(ledger.get(&RepoId::new("stay")).is_some());
        assert!(ledger.get(&RepoId::new("leave")).is_none());
    }
}
