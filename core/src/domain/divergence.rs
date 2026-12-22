use super::ids::Oid;
use std::collections::HashSet;

/// Ahead/behind counts for a branch relative to its upstream (2.4.1 badges).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Divergence {
    /// Commits reachable from `ours` and not from `theirs` (`↑n`).
    pub ahead: usize,
    /// Commits reachable from `theirs` and not from `ours` (`↓n`).
    pub behind: usize,
}

/// Pure parent-driven reachability; no revwalk needed and bug-for-bug stable
/// with `git rev-list --left-right --count ours...theirs`.
pub fn divergence(ours: Oid, theirs: Oid, parents: impl Fn(&Oid) -> Vec<Oid>) -> Divergence {
    if ours == theirs {
        return Divergence::default();
    }
    let ours_set = reachable(ours, &parents);
    let theirs_set = reachable(theirs, &parents);
    let ahead = ours_set.difference(&theirs_set).count();
    let behind = theirs_set.difference(&ours_set).count();
    Divergence { ahead, behind }
}

fn reachable(start: Oid, parents: &impl Fn(&Oid) -> Vec<Oid>) -> HashSet<Oid> {
    let mut seen = HashSet::new();
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        for parent in parents(&id) {
            if !seen.contains(&parent) {
                stack.push(parent);
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Map-backed DAG helper.
    fn dag(edges: &[(u8, &[u8])]) -> impl Fn(&Oid) -> Vec<Oid> {
        let map: std::collections::HashMap<Oid, Vec<Oid>> = edges
            .iter()
            .map(|(id, parents)| (oid(*id), parents.iter().map(|p| oid(*p)).collect()))
            .collect();
        move |id| map.get(id).cloned().unwrap_or_default()
    }

    fn oid(n: u8) -> Oid {
        Oid::from_bytes([n; 20])
    }

    #[test]
    fn equal_tips_have_zero_divergence() {
        assert_eq!(divergence(oid(1), oid(1), dag(&[])), Divergence::default());
    }

    #[test]
    fn linear_ahead_and_behind() {
        let parents = dag(&[(3, &[2]), (2, &[1]), (1, &[])]);
        assert_eq!(
            divergence(oid(3), oid(1), &parents),
            Divergence {
                ahead: 2,
                behind: 0
            }
        );
        assert_eq!(
            divergence(oid(1), oid(3), &parents),
            Divergence {
                ahead: 0,
                behind: 2
            }
        );
    }

    #[test]
    fn shared_tail_counts_for_neither_side() {
        // 4 -> 2 -> 1 ; 3 -> 2 -> 1
        let parents = dag(&[(4, &[2]), (3, &[2]), (2, &[1]), (1, &[])]);
        assert_eq!(
            divergence(oid(4), oid(3), &parents),
            Divergence {
                ahead: 1,
                behind: 1
            }
        );
    }

    #[test]
    fn mirror_is_symmetric() {
        let parents = dag(&[(9, &[7, 5]), (8, &[6]), (7, &[5]), (6, &[5]), (5, &[])]);
        let a = divergence(oid(9), oid(8), &parents);
        let b = divergence(oid(8), oid(9), &parents);
        assert_eq!(a.ahead, b.behind);
        assert_eq!(a.behind, b.ahead);
    }

    #[test]
    fn cycles_terminate() {
        let parents = dag(&[(1, &[2]), (2, &[1])]);
        let divergence = divergence(oid(1), oid(3), &parents);
        assert_eq!(divergence.ahead, 2);
    }
}
