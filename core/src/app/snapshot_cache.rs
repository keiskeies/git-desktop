//! Disk snapshot cache (DESIGN.md 4.3 / 4.12.7). The first paint after opening a
//! repository reads a cached `Snapshot`; a background status pass then emits a
//! fresh one. Cache entries are keyed by repository path + HEAD, versioned and
//! safe to discard.

use crate::api::{Snapshot, SCHEMA_VERSION};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// LRU budget from 4.12.7. Pruning is best-effort and never fails a write.
pub const CACHE_BUDGET_BYTES: u64 = 500 * 1024 * 1024;
const CACHE_PREFIX: &str = "snapshot-";
const CACHE_SUFFIX: &str = ".json";

#[derive(Clone, Debug)]
pub struct SnapshotCache {
    root: PathBuf,
}

impl SnapshotCache {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn repo_dir(&self, repo_root: &str) -> PathBuf {
        self.root
            .join(format!("{:016x}", fnv1a(repo_root.as_bytes())))
    }

    fn entry_path(&self, repo_root: &str, head: Option<&str>) -> PathBuf {
        let head = head.unwrap_or("unborn");
        let safe_head: String = head
            .chars()
            .filter(|ch| ch.is_ascii_hexdigit())
            .take(40)
            .collect();
        self.repo_dir(repo_root)
            .join(format!("{CACHE_PREFIX}{safe_head}{CACHE_SUFFIX}"))
    }

    /// Returns a snapshot only when it matches the current HEAD and schema.
    pub fn load(&self, repo_root: &str, head: Option<&str>) -> Option<Snapshot> {
        let path = self.entry_path(repo_root, head);
        let bytes = fs::read(path).ok()?;
        let snapshot: Snapshot = serde_json::from_slice(&bytes).ok()?;
        if snapshot.schema_version != SCHEMA_VERSION {
            return None;
        }
        if snapshot.repo_root != repo_root {
            return None;
        }
        if snapshot.head.as_deref() != head {
            return None;
        }
        Some(snapshot)
    }

    /// Best-effort write; caching must never break opening a repository.
    pub fn save(&self, snapshot: &Snapshot) {
        let dir = self.repo_dir(&snapshot.repo_root);
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let Ok(bytes) = serde_json::to_vec(snapshot) else {
            return;
        };
        let path = self.entry_path(&snapshot.repo_root, snapshot.head.as_deref());
        let temp = path.with_extension("json.tmp");
        if fs::write(&temp, bytes).is_err() {
            return;
        }
        if fs::rename(&temp, &path).is_err() {
            let _ = fs::remove_file(&temp);
        }
        let _ = self.prune_budget();
    }

    /// Removes oldest entries until the cache fits the budget.
    fn prune_budget(&self) -> io::Result<()> {
        let mut entries: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
        let mut total = 0u64;
        for repo_dir in fs::read_dir(&self.root)?.flatten() {
            let dir_path = repo_dir.path();
            if !dir_path.is_dir() {
                continue;
            }
            for file in fs::read_dir(&dir_path)?.flatten() {
                let path = file.path();
                let Ok(meta) = file.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                total = total.saturating_add(meta.len());
                entries.push((path, meta.len(), modified));
            }
        }
        if total <= CACHE_BUDGET_BYTES {
            return Ok(());
        }
        entries.sort_by_key(|(_, _, modified)| *modified);
        for (path, size, _) in entries {
            if total <= CACHE_BUDGET_BYTES {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
        Ok(())
    }
}

/// FNV-1a 64-bit; dependency-free, deterministic across runs and platforms.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{StatusDto, SCHEMA_VERSION};

    fn snapshot(root: &str, head: Option<&str>, generation: u64) -> Snapshot {
        Snapshot {
            schema_version: SCHEMA_VERSION,
            repo_id: "repo".into(),
            repo_root: root.into(),
            head: head.map(str::to_string),
            head_branch: Some("main".into()),
            detached: false,
            generation,
            status: StatusDto::default(),
            changes: Vec::new(),
            module_roots: vec![],
            shallow: false,
        }
    }

    #[test]
    fn roundtrip_hits_for_matching_head() {
        let dir = tempfile::tempdir().unwrap();
        let cache = SnapshotCache::new(dir.path().to_path_buf());
        let snapshot = snapshot("C:/repo", Some("abc123"), 7);
        cache.save(&snapshot);
        let loaded = cache.load("C:/repo", Some("abc123")).unwrap();
        assert_eq!(loaded.generation, 7);
        assert!(cache.load("C:/repo", Some("def456")).is_none());
        assert!(cache.load("C:/other", Some("abc123")).is_none());
    }

    #[test]
    fn unborn_head_is_cached() {
        let dir = tempfile::tempdir().unwrap();
        let cache = SnapshotCache::new(dir.path().to_path_buf());
        cache.save(&snapshot("C:/repo", None, 1));
        assert!(cache.load("C:/repo", None).is_some());
    }

    #[test]
    fn corrupt_and_wrong_schema_entries_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cache = SnapshotCache::new(dir.path().to_path_buf());
        let path = cache.entry_path("C:/repo", Some("abc123"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not json").unwrap();
        assert!(cache.load("C:/repo", Some("abc123")).is_none());

        let mut snapshot = snapshot("C:/repo", Some("abc123"), 1);
        snapshot.schema_version = SCHEMA_VERSION + 1;
        fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
        assert!(cache.load("C:/repo", Some("abc123")).is_none());
    }

    #[test]
    fn different_repo_paths_do_not_collide() {
        let dir = tempfile::tempdir().unwrap();
        let cache = SnapshotCache::new(dir.path().to_path_buf());
        cache.save(&snapshot("C:/repo-a", Some("aa"), 1));
        assert!(cache.load("C:/repo-b", Some("aa")).is_none());
    }

    #[test]
    fn head_hex_is_sanitized_for_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let cache = SnapshotCache::new(dir.path().to_path_buf());
        let path = cache.entry_path("C:/repo", Some("../../evil"));
        // Only ASCII hex digits survive, so the entry can never escape the cache
        // directory even if a malformed oid reaches this layer (it cannot: the
        // API parses hex oids, this is defense in depth).
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            "snapshot-e.json"
        );
        assert_eq!(path.parent().unwrap(), cache.repo_dir("C:/repo"));
    }
}
