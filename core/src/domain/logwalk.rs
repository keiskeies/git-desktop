use super::ids::{Oid, RepoPath};
use std::collections::{BinaryHeap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFrontierEntry {
    pub time: i64,
    pub id: Oid,
}

impl Ord for LogFrontierEntry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.time
            .cmp(&other.time)
            .then_with(|| self.id.cmp(&other.id))
    }
}

impl PartialOrd for LogFrontierEntry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Sort ▸ 的引擎侧档位（DESIGN 台账④，`api::LogSortDto` 的域内对应物）。
///
/// 用户场景：默认档看「什么时候进的仓库」（发布考古、bisect 对齐）；作者时间看
/// 「什么时候写的」（评审、跨时区团队，rebase/cherry-pick 不改写作者时间）；拓扑序
/// 看「分支如何汇合」（graph 用户、时钟漂移仓库）。
///
/// 与 D54「顺序即正确性」的关系：D54 约束的是 revert/cherry-pick 批量操作的执行序
/// （`GitRead::history_order_rank`，独立通路），本枚举只决定提交列表的**显示序**，
/// 不进入任何写路径，两不相犯。守卫档（[`Self::AuthorTime`]、[`Self::Topo`]）反而
/// 强化了显示序的拓扑安全：仓库内可达范围内绝不先出父后出子。
///
/// 被否决的档位，连同理由记录在此以免反复讨论：
/// - ref/tag 优先：ref 已由芯片（`RefBadge`）表达、可经筛选条收窄；把某条线钉到
///   「顶部」破坏「时间相邻 = 位置相邻」的局部性，而分页游标 walk 下第 2 页根本没有
///   可见的「顶部」，钉顶语义与分页自相矛盾。
/// - 带守卫的提交时间（git `--date-order` 的严格化）暂不作为第四档：普通用户只需要
///   一个按提交时间的选项，两个只差时钟漂移表现的时间档只会制造无法命名的客服问题；
///   将来要加，作为新枚举变体加入即可，不破坏线上兼容。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogSort {
    /// 默认档：纯提交时间降序的合并 walk，不带拓扑守卫。**与登记项④落地前的行为
    /// 逐字节一致**是硬约束——既有分页、快照与用户习惯都建在这个序上。代价是时钟
    /// 漂移仓库里父可能早于子出现（probe25/probe30 实证），这是现状的已知成本而非
    /// 新缺陷；要规避请切 [`Self::Topo`]。
    #[default]
    CommitterTime,
    /// 作者时间降序 + 拓扑守卫。守卫让「与纯作者降序的唯一偏差」恰好出现在纯作者序
    /// 会把父排在其在途子之前之处：作者时间正是时钟偏移最集中的时间戳（rebase 重写
    /// 提交时间而保留作者时间），不加守卫的图会比默认档碎得更凶。时钟正常的仓库里
    /// 两序重合。
    AuthorTime,
    /// 拓扑守卫档：就绪集合内按提交时间降序，但只要某提交还有**未弹出的在途直系
    /// 子**，它就必须等待——等价于 git topo.c「直系子在队即等待」守卫，把击穿 graph
    /// 「竖线不向上指」契约（`ui/src/lib/graph.ts` 的泳道布局）的时钟漂移类违例（子已在堆、父却先出）
    /// 全部消除，合并点的两侧必先后汇流再出共享尾。键完全落在游标 (time, id) 内，
    /// 分页精确续走。诚实说明残留：一条**尚未被发现**的长分支（其后代线还没走进堆）
    /// 仍可能晚于自己的祖先出现——与 git `--date-order` 同类同因，有限内存的流式走
    /// 序 + 有界游标下不可消除，git 的完整 `--topo-order` 靠无界 pending 池换得，
    /// 页外没有这个池。互不可比提交保留确定性走序，与 D54 先例一致。
    Topo,
}

/// Log filter bar semantics (2.4.2): user/author, text or hash. All empty = off.
///
/// The date and path fields belong to the `>` 更多过滤 panel. They are part of
/// the same struct rather than a side-channel because the panel narrows the same
/// list: a row must satisfy every active field, and the pager has to carry the
/// whole condition across pages.
///
/// `Hash` exists for [`LogWalkIdentity`]: a cross-page dedup ledger may only be
/// shared by pages whose filter is byte-identical, because the filter decides
/// which pops become rows and the ledger remembers rows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogFilter {
    pub user: Option<String>,
    pub text: Option<String>,
    pub hash: Option<String>,
    /// Treat `text` as a regular expression (invalid patterns fail the page).
    pub regex: bool,
    /// Case-sensitive text matching (`Cc` toggle, 2.4.2).
    pub match_case: bool,
    /// Inclusive lower bound, epoch seconds, compared against committer time.
    pub since: Option<i64>,
    /// Inclusive upper bound, epoch seconds. The UI sends the last second of the
    /// picked day so "through today" includes today.
    pub until: Option<i64>,
    /// Repository-relative paths; a commit matches when it touched the path or
    /// anything below it. See [`PathTouch`] for the exact "touched" definition.
    pub paths: Vec<String>,
    /// Sort ▸（台账④）：显示序档位。放在筛选结构里而不是独立参数，是因为游标分页
    /// 要求**每一页**携带同一个序：游标只描述堆内容（time, id），换序不重建游标语义，
    /// 但换序后的第 2 页必须继续用第 1 页的序走，否则页间会重叠/漏行。
    /// 排序不是收窄，所以它**不**参与 [`LogFilter::is_active`]。
    pub sort: LogSort,
    /// Graph Options「Show first parent」: when popping a commit, only
    /// `parents[0]` may enter the heap. Roots still emit normally. Unlike
    /// `sort` this changes which rows exist, so it counts in `is_active`.
    pub first_parent: bool,
    /// Graph Options「No merges」: a commit with more than one parent never
    /// becomes a row. Its parents are still queued (the walker does that
    /// before matching), otherwise the other side of the merge would vanish.
    pub no_merges: bool,
}

/// How a commit relates to one of the paths in [`LogFilter::paths`].
///
/// Adapters that cannot answer the question report [`PathTouch::Unknown`] rather
/// than `No`. A filter that silently reads "didn't touch it" would drop commits
/// and look like a wrong answer, which is the failure class D32 rejects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathTouch {
    /// The commit changed the path itself or anything below it.
    Yes,
    /// The commit definitely did not.
    No,
    /// This adapter cannot tell, so the constraint cannot be enforced.
    Unknown,
}

/// Answers to one batched [`LogWalkRead::touches_paths`] probe, keyed by commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathTouchReport {
    pub answers: HashMap<Oid, PathTouch>,
}

impl PathTouchReport {
    /// Every id answered [`PathTouch::Unknown`]: the shape used by an adapter
    /// that cannot compare trees, or whose git is too old for the flag the
    /// comparison needs.
    pub fn all_unknown(ids: &[Oid]) -> Self {
        Self {
            answers: ids
                .iter()
                .copied()
                .map(|id| (id, PathTouch::Unknown))
                .collect(),
        }
    }

    /// `true` when every probed id has a definite answer. Partial answers are
    /// incomplete on purpose: treating a missing entry as `No` would drop
    /// commits and read as "no commit touched this path", the wrong answer this
    /// three-state exists to avoid (D32).
    pub fn is_complete_for(&self, ids: &[Oid]) -> bool {
        ids.iter().all(|id| {
            matches!(
                self.answers.get(id),
                Some(PathTouch::Yes) | Some(PathTouch::No)
            )
        })
    }

    pub fn touched(&self, id: &Oid) -> bool {
        self.answers.get(id) == Some(&PathTouch::Yes)
    }
}

enum PreparedText {
    Substring(String),
    Regex(regex::Regex),
}

struct PreparedFilter {
    user: Option<String>,
    text: Option<PreparedText>,
    hash: Option<String>,
    match_case: bool,
    since: Option<i64>,
    until: Option<i64>,
    /// 「No merges」 is a row filter like the others, but it is decided here so
    /// both the walker and the bare [`LogFilter::matches`] agree. The walker
    /// schedules parents before calling this, which is what keeps the other
    /// side of a merge reachable.
    no_merges: bool,
}

/// Path syntaxes that make no promise about which files they select, so they are
/// rejected instead of being expanded into a guess.
const PATHSPEC_MAGIC_PREFIX: char = ':';

/// What one raw path entry means: nothing at all, a usable path, or input that
/// cannot be honoured. Blank and rejected must not share a spelling, because a
/// blank entry is dropped while a rejected one fails the page.
enum CleanedPath {
    /// Whitespace, empty, or a path that normalizes away (`/`, `\`) — the user
    /// selected no path.
    Blank,
    Path(String),
    Rejected,
}

fn clean_path(raw: &str) -> CleanedPath {
    let value = raw.trim().replace('\\', "/");
    let value = value.trim_matches('/');
    if value.is_empty() {
        return CleanedPath::Blank;
    }
    // Every pathspec magic form (`:(glob)`, `:(exclude)`, `:(icase)`, `:/regex`)
    // starts with a colon and changes which files a pattern selects. The panel
    // documents a repository-relative path, so a leading colon is an input error
    // rather than a narrower filter.
    if value.starts_with(PATHSPEC_MAGIC_PREFIX) {
        return CleanedPath::Rejected;
    }
    if value.split('/').any(|part| part == "..") {
        return CleanedPath::Rejected;
    }
    // The CLI lane passes each path as one argv entry and object ids through a
    // NUL-separated stream, so an embedded NUL cannot reach either engine.
    if value.bytes().any(|byte| byte == 0) {
        return CleanedPath::Rejected;
    }
    CleanedPath::Path(value.to_string())
}

/// Normalize the caller's paths, dropping blanks. Returns `None` when an entry
/// is syntactically rejected, so the caller can fail the page loudly instead of
/// filtering by a shorter list than the user typed.
pub fn normalize_paths(raw: &[String]) -> Option<Vec<String>> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        match clean_path(entry) {
            CleanedPath::Blank => continue,
            CleanedPath::Rejected => return None,
            CleanedPath::Path(cleaned) => {
                if !out.contains(&cleaned) {
                    out.push(cleaned);
                }
            }
        }
    }
    Some(out)
}

impl PreparedFilter {
    fn matches(&self, meta: &CommitMeta) -> bool {
        if self.no_merges && meta.parents.len() > 1 {
            return false;
        }
        if let Some(since) = self.since {
            if meta.time < since {
                return false;
            }
        }
        if let Some(until) = self.until {
            if meta.time > until {
                return false;
            }
        }
        if let Some(needle) = &self.user {
            let name = meta.author_name.to_lowercase();
            let email = meta.author_email.to_lowercase();
            let matched = if needle.contains('@') {
                email == *needle
            } else {
                name == *needle
            };
            if !matched {
                return false;
            }
        }
        if let Some(text) = &self.text {
            let hay = format!("{}\n{}", meta.summary, meta.body);
            let matched = match text {
                PreparedText::Substring(needle) => {
                    if self.match_case {
                        hay.contains(needle.as_str())
                    } else {
                        hay.to_lowercase().contains(needle)
                    }
                }
                PreparedText::Regex(regex) => regex.is_match(&hay) || regex.is_match(&meta.summary),
            };
            if !matched {
                return false;
            }
        }
        if let Some(needle) = &self.hash {
            if !meta.id.to_hex().starts_with(needle) {
                return false;
            }
        }
        true
    }
}

impl LogFilter {
    /// Whether the filter narrows the list at all. A blank-only path list is not
    /// a constraint, but a rejected one counts as active so the caller fails the
    /// page through [`LogFilter::prepare`] instead of showing an unfiltered list
    /// behind a filter bar that looks armed.
    pub fn is_active(&self) -> bool {
        self.user.is_some()
            || self.text.is_some()
            || self.hash.is_some()
            || self.since.is_some()
            || self.until.is_some()
            || normalize_paths(&self.paths)
                .map(|paths| !paths.is_empty())
                .unwrap_or(true)
            || self.first_parent
            || self.no_merges
    }

    pub fn matches(&self, meta: &CommitMeta) -> bool {
        match self.prepare() {
            Ok(prepared) => prepared.matches(meta),
            // Bare matches() cannot surface errors; the page walker does.
            Err(_) => false,
        }
    }

    fn prepare(&self) -> Result<PreparedFilter, LogWalkError> {
        let text = self
            .text
            .as_ref()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(|value| {
                if self.regex {
                    let pattern = if self.match_case {
                        value
                    } else {
                        format!("(?i){value}")
                    };
                    regex::Regex::new(&pattern)
                        .map(PreparedText::Regex)
                        .map_err(|error| LogWalkError::InvalidRegex(error.to_string()))
                } else {
                    Ok(PreparedText::Substring(if self.match_case {
                        value
                    } else {
                        value.to_lowercase()
                    }))
                }
            })
            .transpose()?;
        // Validated here so a bad path is reported before any walking happens,
        // even when the walk later short-circuits. `walk_page` re-normalizes to
        // get the owned list; re-parsing a handful of short strings next to a
        // whole page of object reads is not a cost worth caching for.
        if normalize_paths(&self.paths).is_none() {
            return Err(LogWalkError::InvalidPath);
        }
        Ok(PreparedFilter {
            user: self
                .user
                .as_ref()
                .map(|value| value.trim().to_lowercase())
                .filter(|value| !value.is_empty()),
            hash: self
                .hash
                .as_ref()
                .map(|value| value.trim().to_lowercase())
                .filter(|value| !value.is_empty()),
            text,
            match_case: self.match_case,
            since: self.since,
            until: self.until,
            no_merges: self.no_merges,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitMeta {
    pub id: Oid,
    pub parents: Vec<Oid>,
    pub time: i64,
    pub summary: String,
    pub body: String,
    pub author_name: String,
    pub author_email: String,
    pub author_time: i64,
    pub committer_name: String,
    pub committer_email: String,
    pub committer_time: i64,
}

impl CommitMeta {
    pub fn full_message(&self) -> String {
        if self.body.trim().is_empty() {
            self.summary.clone()
        } else {
            format!("{}\n\n{}", self.summary, self.body.trim_end())
        }
    }
}

pub trait LogWalkRead {
    fn meta(&mut self, id: &Oid) -> Option<CommitMeta>;
    fn refs_at(&mut self, id: &Oid) -> Vec<RefBadge>;

    /// Did each commit in `ids` touch one of `paths` against its first parent?
    ///
    /// Batched on purpose: a filtered page can ask about a hundred commits, and
    /// a per-commit probe costs a process spawn (~16ms measured), which is two
    /// orders of magnitude past the Log window's frame budget. The default says
    /// "cannot tell" so an adapter that has not implemented it degrades to an
    /// honest "filter unavailable" instead of an empty list.
    fn touches_paths(&mut self, ids: &[Oid], paths: &[RepoPath]) -> PathTouchReport {
        let _ = paths;
        PathTouchReport::all_unknown(ids)
    }
}

/// What kind of pointer a ref badge is. The Log window colors, filters and
/// compacts chips by this, so the distinction has to cross the IPC boundary
/// rather than be guessed from the display name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    /// `refs/heads/*` — a branch in this repository.
    LocalBranch,
    /// The branch `HEAD` currently names, so the chip can read as "you are here".
    CurrentBranch,
    /// `refs/tags/*`.
    Tag,
    /// `refs/remotes/<remote>/*`.
    RemoteBranch,
}

/// One ref pointing at a commit, already shortened for display (no `refs/…`
/// prefix) and classified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefBadge {
    pub name: String,
    pub kind: RefKind,
}

impl RefBadge {
    /// Sort key: current branch, then local branches, then tags, then remotes.
    /// Compact rendering keeps a prefix of the list, so the most useful chip has
    /// to sort first.
    fn rank(&self) -> (u8, &str) {
        let class = match self.kind {
            RefKind::CurrentBranch => 0,
            RefKind::LocalBranch => 1,
            RefKind::Tag => 2,
            RefKind::RemoteBranch => 3,
        };
        (class, self.name.as_str())
    }
}

/// Sorts chips by display priority. Kept next to `rank` so the ordering rule has
/// exactly one definition: the wire order is the display order, and the Log
/// window may drop chips but never re-sorts them.
pub fn sort_ref_badges(badges: &mut [RefBadge]) {
    badges.sort_by(|left, right| left.rank().cmp(&right.rank()));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkedCommit {
    pub meta: CommitMeta,
    pub refs: Vec<RefBadge>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LogPage {
    pub commits: Vec<WalkedCommit>,
    pub frontier: Vec<LogFrontierEntry>,
    pub has_more: bool,
    /// State of the path constraint on this page. Distinguishes "nothing
    /// matched" from "this engine cannot answer", which the list must not render
    /// identically.
    pub path_filter: PathFilterState,
    /// The path hunt stopped at its read budget with the frontier still full.
    /// The UI offers a continuation instead of an end-of-log message.
    pub scan_truncated: bool,
    /// The cross-page dedup of this walk was not enforced on this page, so it
    /// may repeat rows an earlier page already showed (nothing is ever dropped
    /// because of this flag). Reachable when the ledger hit
    /// [`MAX_LEDGER_ENTRIES`] (bounded memory wins; losing a row is worse than
    /// repeating one), when the supplied ledger's identity does not match the
    /// request and stayed inert for this page (see [`LogWalkLedger::accepts`]),
    /// or when the caller used the ledgerless [`walk_page`] wrapper on a later
    /// page of a walk. This page's own rows are always complete and in order.
    /// Precedent: [`Self::scan_truncated`] — the walk hit a bound, the caller
    /// must know.
    pub may_repeat: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathFilterState {
    /// No path constraint is active.
    #[default]
    Off,
    /// Every candidate was answered, so the rows are a complete answer.
    Applied,
    /// A constraint is active but at least one part could not be evaluated.
    /// Rows already in the page are true positives; the emptiness of a page is
    /// not evidence.
    Unavailable,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LogWalkError {
    #[error("log.no_start")]
    NoStart,
    #[error("log.invalid_regex: {0}")]
    InvalidRegex(String),
    #[error("log.invalid_path")]
    InvalidPath,
}

/// How many page-sized batches of candidates a path-narrowed hunt reads before
/// it reports `scan_truncated` instead of walking forever.
///
/// Derivation: the path probe is one engine call per batch and one CLI spawn
/// measures ~15ms, so 20 batches ≈ 300ms — the interactive read budget DESIGN
/// §3 already commits to for incremental status. Without a bound, a path that no
/// commit ever touched walks the entire history. The bound is a multiple of the
/// page size, so a caller asking for more rows per page also scans deeper.
const MAX_PATH_SCAN_BATCHES: usize = 20;

/// Cap on how many emitted commits one [`LogWalkLedger`] remembers before it
/// stops remembering (`may_repeat` flips on; no row is ever dropped).
///
/// Derivation: the scroll stress case the ledger exists for is a user pulling
/// ~50 000 rows in one walk (the number from the design discussion that
/// rejected carrying the ledger in the cursor). Five times that — 250 000 — is
/// the bound, so ordinary sessions never see the degrade. Memory at the bound:
/// a `HashSet<Oid>` is 20-byte keys at hashbrown's 7/8 load with one control
/// byte per slot, ≈25 B per entry rounded to ≈32 B, so the worst case is ≈8 MB
/// per active walk — bounded, per-walk, invisible on the wire, and three
/// orders of magnitude under the "hundreds of KB per page over IPC, growing
/// forever" the cursor-carrying alternative was rejected for.
///
/// Deliberately NOT [`crate::app::MAX_LOG_PAGE`]: that clamps one page's
/// request size; this bounds one walk's lifetime memory. Different meanings,
/// different constants.
///
/// `pub` so the session's per-repository eviction policy can budget against
/// this same number instead of inventing a second, unrelated cap — see
/// `MAX_TRACKED_LOG_ROWS` in `app/session.rs`, which is defined *as* this value.
pub const MAX_LEDGER_ENTRIES: usize = 250_000;

/// What makes two `walk_page` calls pages of the *same* walk, and therefore
/// allowed to share one [`LogWalkLedger`]: the walk's starting tips and the
/// filter — whose `sort` field fixes the display order and whose selection
/// fields fix which pops become rows. Tips are normalized (sorted, deduped) so
/// a multi-tip walk keeps one identity no matter what order the UI enumerated
/// the branches in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LogWalkIdentity {
    pub start_tips: Vec<Oid>,
    pub filter: LogFilter,
}

impl LogWalkIdentity {
    pub fn new<'a>(tips: impl IntoIterator<Item = &'a Oid>, filter: &LogFilter) -> Self {
        let mut start_tips: Vec<Oid> = tips.into_iter().copied().collect();
        start_tips.sort_unstable();
        start_tips.dedup();
        Self {
            start_tips,
            filter: filter.clone(),
        }
    }
}

/// The cross-page emitted set for one log walk. Pure data: no I/O, no clock.
///
/// This is the piece the per-page `seen` set could never be: page N+1 resumes
/// from a frontier that may still reach commits page N already showed, and the
/// wire cursor cannot grow to carry the memory ([`MAX_LEDGER_ENTRIES`]'s doc
/// has the numbers). Feed every page of one walk through
/// [`walk_page_with_ledger`] with one ledger built from the walk's identity,
/// and a commit appears at most once across the whole walk.
///
/// Policy on overflow: keep consulting what is remembered, stop *remembering*
/// new rows, and set [`Self::is_overflowed`] so every later page reports
/// [`LogPage::may_repeat`]. Never lose a row beats never repeat a row.
#[derive(Clone, Debug)]
pub struct LogWalkLedger {
    identity: LogWalkIdentity,
    emitted: HashSet<Oid>,
    overflowed: bool,
    max_entries: usize,
}

impl LogWalkLedger {
    pub fn new(identity: LogWalkIdentity) -> Self {
        Self::with_max_entries(identity, MAX_LEDGER_ENTRIES)
    }

    /// Same as [`Self::new`] with an explicit bound; exists so tests (and any
    /// future session policy) can exercise the overflow path without
    /// allocating the production cap. `max_entries = 0` means "never
    /// remember" — a ledger that only reports.
    pub fn with_max_entries(identity: LogWalkIdentity, max_entries: usize) -> Self {
        Self {
            identity,
            emitted: HashSet::new(),
            overflowed: false,
            max_entries,
        }
    }

    /// The identity this ledger was created for, for caller-side eviction maps.
    pub fn identity(&self) -> &LogWalkIdentity {
        &self.identity
    }

    /// Whether this ledger may serve `request`: a ledger remembers *rows*, and
    /// the filter decides which pops are rows, so a byte-identical filter
    /// (including `sort`) is the sharing contract. A mismatch must never
    /// suppress or leak rows: the walker treats a non-accepting ledger as
    /// inert and reports [`LogPage::may_repeat`] on resumed pages.
    pub fn accepts(&self, request: &LogFilter) -> bool {
        self.identity.filter == *request
    }

    pub fn contains(&self, id: &Oid) -> bool {
        self.emitted.contains(id)
    }

    /// Remember one emitted row. Returns `false` when the row was *not*
    /// remembered because the ledger is at capacity — from that moment
    /// [`Self::is_overflowed`] stays `true` and every later page must report
    /// `may_repeat`.
    pub fn record(&mut self, id: &Oid) -> bool {
        if self.emitted.len() >= self.max_entries {
            self.overflowed = true;
            return false;
        }
        self.emitted.insert(*id);
        true
    }

    pub fn is_overflowed(&self) -> bool {
        self.overflowed
    }

    /// Rows remembered so far — the size a session eviction policy would rank
    /// ledgers by.
    pub fn len(&self) -> usize {
        self.emitted.len()
    }

    pub fn is_empty(&self) -> bool {
        self.emitted.is_empty()
    }

    /// Forget everything (and the overflow flag). Called by
    /// [`walk_page_with_ledger`] when a page arrives with an empty frontier —
    /// that call *is* the start of a walk, so any memory still held belongs to
    /// an earlier run of the same identity and must not suppress this run's
    /// rows. Sessions may call it too; usually they just drop the ledger.
    pub fn reset(&mut self) {
        self.emitted = HashSet::new();
        self.overflowed = false;
    }
}

/// The timestamp a frontier entry is ranked by under each arm. `Topo` shares
/// the default arm's key so switching to the guard only changes *when* a commit
/// is released, never its nominal position — that is what makes the guard a
/// strict subset of default behavior rather than a second clock.
fn sort_key(sort: LogSort, meta: &CommitMeta) -> i64 {
    match sort {
        LogSort::CommitterTime | LogSort::Topo => meta.time,
        LogSort::AuthorTime => meta.author_time,
    }
}

/// DAG walk used by the Log window. The cursor is a frontier of
/// (time, id) entries so a page can resume exactly where it stopped, without an
/// offset scan. Filtering seeks: filtered commits still push their parents, so
/// reachability never changes. `LogFrontierEntry::time` carries the sort key of
/// `filter.sort` (see `sort_key`), and the pager must replay the same sort on
/// every page for the cursor to keep its meaning (台账④).
///
/// **⚠ This entry point carries NO cross-page dedup ledger — it is the
/// thin legacy wrapper, kept only so pre-ledger callers keep compiling.**
/// Its `seen` set lives one page, so page N+1 can re-emit rows page N already
/// showed whenever the returned frontier still reaches them (the defect the
/// [`LogWalkLedger`] exists to kill; pinned by
/// `default_sort_arm_is_the_legacy_walk_exactly`). It is correct only for
/// one-shot walks (`roots` set, empty frontier) and single-page previews.
/// A resumed page (non-empty frontier) reports [`LogPage::may_repeat`] so no
/// caller can mistake it for the deduped path. **Real log paging must call
/// [`walk_page_with_ledger`] with one [`LogWalkLedger`] per walk.**
pub fn walk_page(
    read: &mut impl LogWalkRead,
    frontier: &[LogFrontierEntry],
    roots: &[Oid],
    filter: &LogFilter,
    limit: usize,
) -> Result<LogPage, LogWalkError> {
    walk_page_core(read, frontier, roots, filter, limit, None)
}

/// [`walk_page`] with the cross-page dedup ledger threaded through: every
/// commit this walk has already emitted is remembered here, so page N+1 cannot
/// re-emit a row page N showed, and the wire cursor stays exactly as it was.
///
/// Feed one [`LogWalkLedger`] — built from the walk's identity, i.e. its
/// starting tips plus the byte-identical filter — through every page of one
/// walk. A ledger whose identity does not match `filter` stays inert and the
/// resumed page reports [`LogPage::may_repeat`] rather than suppressing or
/// leaking rows; when the ledger hits [`MAX_LEDGER_ENTRIES`] it keeps
/// consulting what it remembers, stops remembering, and flags every later
/// page the same way. Nothing is ever dropped because of the ledger.
pub fn walk_page_with_ledger(
    read: &mut impl LogWalkRead,
    frontier: &[LogFrontierEntry],
    roots: &[Oid],
    filter: &LogFilter,
    limit: usize,
    ledger: &mut LogWalkLedger,
) -> Result<LogPage, LogWalkError> {
    walk_page_core(read, frontier, roots, filter, limit, Some(ledger))
}

fn walk_page_core(
    read: &mut impl LogWalkRead,
    frontier: &[LogFrontierEntry],
    roots: &[Oid],
    filter: &LogFilter,
    limit: usize,
    mut ledger: Option<&mut LogWalkLedger>,
) -> Result<LogPage, LogWalkError> {
    // Rejected before anything mutates: an error must not touch the caller's
    // ledger state, not even the page-1 reset below. The check keeps its
    // original position relative to `prepare`/`normalize_paths` so error
    // precedence across callers does not shift.
    let prepared = filter.prepare()?;
    let paths: Vec<RepoPath> = normalize_paths(&filter.paths)
        .ok_or(LogWalkError::InvalidPath)?
        .into_iter()
        .map(RepoPath::from_git_output)
        .collect();
    let mut cache: HashMap<Oid, CommitMeta> = HashMap::new();

    if frontier.is_empty() && roots.is_empty() {
        return Err(LogWalkError::NoStart);
    }

    // A ledger may only serve a byte-identical filter (`accepts` explains);
    // a mismatched or absent ledger means this page has no cross-page memory,
    // which a *resumed* page must announce. The filter is fixed for the whole
    // call, so the verdict is computed once.
    let mut ledger_active = false;
    let mut may_repeat = false;
    if let Some(l) = ledger.as_deref_mut() {
        if l.accepts(filter) {
            if frontier.is_empty() {
                // An empty frontier is the authoritative "this call starts a
                // walk" signal — page 1, or a refresh reusing the session's
                // ledger. Whatever it remembered belongs to an earlier run of
                // the same identity; suppressing against it would render a
                // refresh as missing rows — losing rows is the one failure
                // mode this ledger exists to prevent, so the memory is
                // dropped first and the new run records cleanly from here.
                l.reset();
            }
            ledger_active = true;
            // Overflowed before this page: this page cannot promise to be
            // repeat-free (see `LogPage::may_repeat`).
            may_repeat = l.is_overflowed();
        }
    }
    if !ledger_active && !frontier.is_empty() {
        // A resumed page with no serving ledger (ledgerless `walk_page`, or a
        // filter switch mid-walk): the earlier pages are invisible from here.
        may_repeat = true;
    }

    // 守卫档（AuthorTime / Topo）额外维护两本账：
    // - `queued`：当前在途（堆内或缓放区）的提交集，入堆处按它去重。默认档不开这套
    //   账，执行路径与④落地前逐字节一致。
    // - `pending_children`：每个提交还有多少**在途子**未弹出。弹出前提为 0，即 git
    //   topo.c「直系子在队即等待」守卫的等价物。计数在入堆时加（此时子提交 meta 已在
    //   手），永久弹出时按缓存 meta 的父表减；meta 取不到的条目从未计入，因此也无需
    //   减——两边严格对称，不存在漂移。
    let guarded = matches!(filter.sort, LogSort::AuthorTime | LogSort::Topo);
    let mut queued: HashSet<Oid> = HashSet::new();
    let mut pending_children: HashMap<Oid, u32> = HashMap::new();
    // 缓放区：被守卫挡下、仍算在途的条目。堆空时整体回填；若全部仍被挡（DAG 有环 =
    // 仓库损坏，正常 DAG 必有入度最大者可放行），强放键最大者并清其一次守卫，保证
    // 每轮至少消费一条，绝不空转。
    let mut deferred: Vec<LogFrontierEntry> = Vec::new();

    let mut heap: BinaryHeap<LogFrontierEntry> = BinaryHeap::new();
    if !frontier.is_empty() {
        for entry in frontier {
            if guarded && !queued.insert(entry.id) {
                continue;
            }
            if guarded {
                // 精确续走：键沿用游标自带的 time，不重新推导，页与页之间零漂移。
                // 这些 meta 迟早要为弹出走一遍，预取只是把成本前移；路径模式提前断页
                // 时最多多付一页的读取，上限有界。
                if let Some(meta) = meta_cached(read, &mut cache, &entry.id) {
                    for parent in &meta.parents {
                        *pending_children.entry(*parent).or_default() += 1;
                    }
                }
            }
            heap.push(entry.clone());
        }
    } else {
        // One heap, N roots: every selected tip is seeded with its own key and the
        // pop loop's existing `seen`/ledger checks do the merging. That is why the
        // walk takes a slice of roots instead of the caller walking N times — a
        // multi-branch log is ONE walk with one frontier, one ledger and one page
        // budget, and the per-tip-walk alternative is what let a slow branch
        // surface a row *newer* than the bottom of the list (the rows a page
        // returns are only ordered within that page).
        for root in roots {
            // Same claim-before-push shape as the frontier arm above: under the
            // guards an id that is already in flight must not be queued twice, or
            // its parents would be counted twice and `pending_children` could never
            // reach zero.
            if guarded && !queued.insert(*root) {
                continue;
            }
            let Some(meta) = meta_cached(read, &mut cache, root) else {
                // A root whose object cannot be read has no key to be seeded with,
                // so it contributes nothing — as in the single-root walk this
                // replaces. Undo the `queued` claim: nothing was counted in
                // `pending_children` for it, so keeping the id would only suppress a
                // later push of the same object as some other commit's parent.
                if guarded {
                    queued.remove(root);
                }
                continue;
            };
            let time = if guarded {
                sort_key(filter.sort, &meta)
            } else {
                meta.time
            };
            heap.push(LogFrontierEntry { time, id: *root });
            if guarded {
                for parent in &meta.parents {
                    *pending_children.entry(*parent).or_default() += 1;
                }
            }
        }
    }

    let mut seen: HashSet<Oid> = HashSet::new();
    let mut commits = Vec::new();
    let mut candidates: Vec<(CommitMeta, Vec<RefBadge>)> = Vec::new();
    let mut visited = 0usize;
    let mut scan_truncated = false;
    // 有环回退：被强放条目的 id，消费一次即清空。
    let mut forced: Option<Oid> = None;
    while commits.len() < limit {
        let Some(entry) = heap.pop() else {
            if deferred.is_empty() {
                break;
            }
            if guarded
                && !deferred
                    .iter()
                    .any(|d| pending_children.get(&d.id).copied().unwrap_or(0) == 0)
            {
                if let Some(worst) = deferred.iter().max_by(|a, b| a.cmp(b)) {
                    forced = Some(worst.id);
                }
            }
            heap.extend(deferred.drain(..));
            continue;
        };
        if guarded
            && Some(entry.id) != forced
            && pending_children.get(&entry.id).copied().unwrap_or(0) > 0
        {
            deferred.push(entry);
            continue;
        }
        if Some(entry.id) == forced {
            forced = None;
        }
        if !seen.insert(entry.id) {
            // 守卫档在入堆处已按 `queued` 去重，同 id 双在途只在默认档出现（保持原
            // 行为）；防御性清账，守卫计数不会因跳过的重复条目漏减。
            if guarded {
                queued.remove(&entry.id);
                if let Some(meta) = cache.get(&entry.id) {
                    for parent in &meta.parents {
                        if let Some(count) = pending_children.get_mut(parent) {
                            *count -= 1;
                        }
                    }
                }
            }
            continue;
        }
        if ledger_active && ledger.as_deref().is_some_and(|l| l.contains(&entry.id)) {
            // Cross-page dedup: a previous page of this walk already showed this
            // commit. Its parents were scheduled when that page popped it, so
            // there is nothing to re-schedule — only the same guarded cleanup as
            // the page-local dup branch above, or `queued` would keep the id
            // in-flight forever and `pending_children` would never reach zero.
            if guarded {
                queued.remove(&entry.id);
                if let Some(meta) = cache.get(&entry.id) {
                    for parent in &meta.parents {
                        if let Some(count) = pending_children.get_mut(parent) {
                            *count -= 1;
                        }
                    }
                }
            }
            continue;
        }
        visited += 1;
        if !paths.is_empty() && visited > limit.saturating_mul(MAX_PATH_SCAN_BATCHES) {
            // The unprobed entry just came off the heap, so put it back: the next
            // page must resume from it rather than skip a commit.
            heap.push(entry);
            scan_truncated = true;
            break;
        }
        let Some(meta) = meta_cached(read, &mut cache, &entry.id) else {
            // Degraded commit object: skip, never fail the page.
            if guarded {
                queued.remove(&entry.id);
            }
            continue;
        };
        if guarded {
            queued.remove(&entry.id);
            for parent in &meta.parents {
                if let Some(count) = pending_children.get_mut(parent) {
                    *count -= 1;
                }
            }
        }
        // 「Show first parent」: only the first parent may enter the frontier for
        // this pop. The guarded bookkeeping above still settles ALL parents,
        // because every one of them was counted when this commit was queued.
        let parents = if filter.first_parent {
            &meta.parents[..meta.parents.len().min(1)]
        } else {
            &meta.parents[..]
        };
        for parent in parents {
            if seen.contains(parent) {
                continue;
            }
            if guarded && queued.contains(parent) {
                continue;
            }
            if let Some(parent_meta) = meta_cached(read, &mut cache, parent) {
                let time = if guarded {
                    sort_key(filter.sort, &parent_meta)
                } else {
                    parent_meta.time
                };
                heap.push(LogFrontierEntry { time, id: *parent });
                if guarded {
                    queued.insert(*parent);
                    for grandparent in &parent_meta.parents {
                        *pending_children.entry(*grandparent).or_default() += 1;
                    }
                }
            }
        }
        if prepared.matches(&meta) {
            if paths.is_empty() {
                let mut refs = read.refs_at(&entry.id);
                sort_ref_badges(&mut refs);
                if ledger_active {
                    // A `false` here means "not remembered" (capacity), never
                    // "not emitted": the row is pushed either way.
                    may_repeat |= !ledger.as_deref_mut().is_none_or(|l| l.record(&meta.id));
                }
                commits.push(WalkedCommit { refs, meta });
            } else {
                candidates.push((meta, Vec::new()));
                if candidates.len() >= limit {
                    break;
                }
            }
        }
    }

    let mut path_filter = PathFilterState::Off;
    if !paths.is_empty() {
        path_filter = PathFilterState::Applied;
        let ids: Vec<Oid> = candidates.iter().map(|(meta, _)| meta.id).collect();
        // Nothing survived the cheap filters, so there is nothing to ask the
        // adapter: an empty probe would be a wasted spawn.
        let report = if ids.is_empty() {
            PathTouchReport::default()
        } else {
            read.touches_paths(&ids, &paths)
        };
        if !report.is_complete_for(&ids) {
            // The adapter could not answer for every commit. Keep the rows it
            // definitely confirmed and let the UI say the list may be incomplete:
            // an empty list here reads as "no commit touched this path", which is
            // the wrong answer the report exists to avoid.
            path_filter = PathFilterState::Unavailable;
        }
        for (meta, _) in candidates {
            if report.touched(&meta.id) {
                let mut refs = read.refs_at(&meta.id);
                sort_ref_badges(&mut refs);
                if ledger_active {
                    // Record at the *push*, not at the pop: a candidate the
                    // probe rejected was never a row, and must not be remembered
                    // as one (see `walk_page_with_ledger` on filtered walks).
                    may_repeat |= !ledger.as_deref_mut().is_none_or(|l| l.record(&meta.id));
                }
                commits.push(WalkedCommit { refs, meta });
            }
        }
    }

    // 缓放条目同样是「在途未弹出」，必须进游标，否则下一页会丢整条子图。默认档
    // `deferred` 恒空，此处等价于原实现。
    let mut frontier: Vec<LogFrontierEntry> = heap.into_iter().chain(deferred).collect();
    frontier.sort_by(|a, b| b.cmp(a));
    Ok(LogPage {
        has_more: !frontier.is_empty(),
        commits,
        frontier,
        path_filter,
        scan_truncated,
        may_repeat,
    })
}

fn meta_cached(
    read: &mut impl LogWalkRead,
    cache: &mut HashMap<Oid, CommitMeta>,
    id: &Oid,
) -> Option<CommitMeta> {
    if let Some(meta) = cache.get(id) {
        return Some(meta.clone());
    }
    let meta = read.meta(id)?;
    cache.insert(*id, meta.clone());
    Some(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeDag {
        probe_calls: usize,
        probe_ids: Vec<Oid>,
        touches: HashMap<Oid, Vec<String>>,
        meta: HashMap<Oid, CommitMeta>,
        refs: HashMap<Oid, Vec<RefBadge>>,
    }

    impl FakeDag {
        fn add(&mut self, id: u8, time: i64, parents: &[u8], summary: &str, author: &str) {
            let new_oid = oid(id);
            self.meta.insert(
                new_oid,
                CommitMeta {
                    id: new_oid,
                    parents: parents.iter().map(|p| oid(*p)).collect(),
                    time,
                    summary: summary.to_string(),
                    body: String::new(),
                    author_name: author.to_string(),
                    author_email: format!("{author}@example.com"),
                    author_time: time,
                    committer_name: author.to_string(),
                    committer_email: format!("{author}@example.com"),
                    committer_time: time,
                },
            );
        }
    }

    impl LogWalkRead for FakeDag {
        fn meta(&mut self, id: &Oid) -> Option<CommitMeta> {
            self.meta.get(id).cloned()
        }

        fn refs_at(&mut self, id: &Oid) -> Vec<RefBadge> {
            self.refs.get(id).cloned().unwrap_or_default()
        }

        fn touches_paths(&mut self, ids: &[Oid], paths: &[RepoPath]) -> PathTouchReport {
            self.probe_calls += 1;
            self.probe_ids = ids.to_vec();
            let mut results = HashMap::new();
            for id in ids {
                // A commit with no declared diff is `Unknown`, never a definite "No".
                let touch = match self.touches.get(id) {
                    None => PathTouch::Unknown,
                    Some(files) => {
                        let hits = files.iter().any(|file| {
                            let file = RepoPath::from_git_output(file);
                            paths.iter().any(|path| file.starts_with_path(path))
                        });
                        if hits {
                            PathTouch::Yes
                        } else {
                            PathTouch::No
                        }
                    }
                };
                results.insert(*id, touch);
            }
            PathTouchReport { answers: results }
        }
    }

    fn oid(n: u8) -> Oid {
        Oid::from_bytes([n; 20])
    }

    fn badge(name: &str, kind: RefKind) -> RefBadge {
        RefBadge {
            name: name.to_string(),
            kind,
        }
    }

    fn ids(page: &LogPage) -> Vec<u8> {
        page.commits
            .iter()
            .map(|commit| commit.meta.id.as_bytes()[0])
            .collect()
    }

    impl FakeDag {
        /// Declare which paths a commit changed so the probe answers
        /// deterministically. A commit left out reads as `Unknown`.
        fn mark(&mut self, id: u8, files: &[&str]) {
            self.touches
                .insert(oid(id), files.iter().map(|file| file.to_string()).collect());
        }
    }

    fn linear_dag() -> FakeDag {
        let mut dag = FakeDag::default();
        dag.add(5, 50, &[4], "five", "alice");
        dag.add(4, 40, &[3], "four", "bob");
        dag.add(3, 30, &[2], "three", "alice");
        dag.add(2, 20, &[1], "two", "bob");
        dag.add(1, 10, &[], "one", "alice");
        // Deliberately unsorted: the walker owns display priority ordering.
        dag.refs.insert(
            oid(5),
            vec![
                badge("origin/main", RefKind::RemoteBranch),
                badge("v1.0", RefKind::Tag),
                badge("main", RefKind::CurrentBranch),
            ],
        );
        dag
    }

    #[test]
    fn walks_newest_first() {
        let mut dag = linear_dag();
        let page = walk_page(&mut dag, &[], &[oid(5)], &LogFilter::default(), 10).unwrap();
        assert_eq!(ids(&page), vec![5, 4, 3, 2, 1]);
        assert!(!page.has_more);
        assert_eq!(
            page.commits[0]
                .refs
                .iter()
                .map(|badge| (badge.name.as_str(), badge.kind))
                .collect::<Vec<_>>(),
            vec![
                ("main", RefKind::CurrentBranch),
                ("v1.0", RefKind::Tag),
                ("origin/main", RefKind::RemoteBranch),
            ]
        );
    }

    #[test]
    fn pages_resume_from_frontier() {
        let mut dag = linear_dag();
        let first = walk_page(&mut dag, &[], &[oid(5)], &LogFilter::default(), 2).unwrap();
        assert_eq!(ids(&first), vec![5, 4]);
        assert!(first.has_more);
        let second = walk_page(&mut dag, &first.frontier, &[], &LogFilter::default(), 2).unwrap();
        assert_eq!(ids(&second), vec![3, 2]);
        let third = walk_page(&mut dag, &second.frontier, &[], &LogFilter::default(), 2).unwrap();
        assert_eq!(ids(&third), vec![1]);
        assert!(!third.has_more);
    }

    #[test]
    fn merge_sees_both_sides_then_shared_tail_once() {
        let mut dag = FakeDag::default();
        dag.add(6, 60, &[5, 4], "merge", "alice");
        dag.add(5, 50, &[3], "left", "bob");
        dag.add(4, 45, &[3], "right", "carol");
        dag.add(3, 30, &[2], "shared", "alice");
        dag.add(2, 20, &[], "root", "alice");
        let page = walk_page(&mut dag, &[], &[oid(6)], &LogFilter::default(), 10).unwrap();
        assert_eq!(ids(&page), vec![6, 5, 4, 3, 2]);
        assert_eq!(page.commits[0].meta.parents, vec![oid(5), oid(4)]);
    }

    #[test]
    fn filter_seeks_without_changing_reachability() {
        let mut dag = linear_dag();
        let filter = LogFilter {
            text: Some("three".into()),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![3]);
        assert!(!page.has_more);
    }

    #[test]
    fn user_filter_matches_name_or_email() {
        let mut dag = linear_dag();
        let filter = LogFilter {
            user: Some("alice".into()),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![5, 3, 1]);
        let filter = LogFilter {
            user: Some("bob@example.com".into()),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![4, 2]);
    }

    #[test]
    fn regex_and_match_case_filters() {
        let mut dag = linear_dag();
        let filter = LogFilter {
            text: Some("^f(our|ive)$".into()),
            regex: true,
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![5, 4]);
        let case_sensitive = LogFilter {
            text: Some("FIVE".into()),
            match_case: true,
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &case_sensitive, 10).unwrap();
        assert!(page.commits.is_empty());
        let case_insensitive = LogFilter {
            text: Some("FIVE".into()),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &case_insensitive, 10).unwrap();
        assert_eq!(ids(&page), vec![5]);
    }

    #[test]
    fn invalid_regex_is_reported() {
        let mut dag = linear_dag();
        let filter = LogFilter {
            text: Some("(".into()),
            regex: true,
            ..LogFilter::default()
        };
        let error = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap_err();
        assert!(matches!(error, LogWalkError::InvalidRegex(_)));
    }

    #[test]
    fn hash_prefix_filter() {
        let mut dag = linear_dag();
        let prefix = oid(4).to_hex()[..8].to_string();
        let filter = LogFilter {
            hash: Some(prefix),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![4]);
    }

    #[test]
    fn missing_commit_is_skipped_not_fatal() {
        let mut dag = FakeDag::default();
        dag.add(3, 30, &[2], "three", "alice");
        // oid(2) intentionally absent.
        dag.add(1, 10, &[], "one", "alice");
        let page = walk_page(&mut dag, &[], &[oid(3)], &LogFilter::default(), 10).unwrap();
        assert_eq!(ids(&page), vec![3]);
    }

    #[test]
    fn no_start_and_empty_frontier_is_an_error() {
        let mut dag = linear_dag();
        assert_eq!(
            walk_page(&mut dag, &[], &[], &LogFilter::default(), 10).unwrap_err(),
            LogWalkError::NoStart
        );
    }

    #[test]
    fn full_message_joins_subject_and_body() {
        let mut meta = CommitMeta {
            id: oid(1),
            parents: vec![],
            time: 0,
            summary: "subject".into(),
            body: "body\n".into(),
            author_name: "a".into(),
            author_email: "a@x".into(),
            author_time: 0,
            committer_name: "a".into(),
            committer_email: "a@x".into(),
            committer_time: 0,
        };
        assert_eq!(meta.full_message(), "subject\n\nbody");
        meta.body.clear();
        assert_eq!(meta.full_message(), "subject");
    }
    #[test]
    fn date_bounds_use_committer_time_inclusively() {
        let mut dag = linear_dag();
        // A commit authored before the window but committed inside it still
        // shows: the Date column and git's own ordering both use committer time.
        dag.meta.get_mut(&oid(4)).unwrap().author_time = 1;
        let filter = LogFilter {
            since: Some(20),
            until: Some(40),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        // 40 == `until` and 20 == `since` are both kept: an inclusive window is
        // what lets the UI send the last second of a picked day as the bound.
        assert_eq!(ids(&page), vec![4, 3, 2]);
        assert_eq!(page.path_filter, PathFilterState::Off);
    }

    #[test]
    fn inverted_date_bounds_match_nothing() {
        let mut dag = linear_dag();
        let filter = LogFilter {
            since: Some(50),
            until: Some(10),
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert!(page.commits.is_empty());
        // The walker does not silently swap the bounds. It also walks the whole
        // reachable history, so an empty list here is honest: nothing is left
        // behind the frontier. The UI warns about the impossible range itself.
        assert!(!page.has_more);
    }

    #[test]
    fn path_filter_keeps_only_commits_touching_the_path() {
        let mut dag = linear_dag();
        dag.mark(5, &["src/main.rs"]);
        dag.mark(4, &["docs/readme.md"]);
        dag.mark(3, &["src/util/mod.rs"]);
        // A sibling directory that shares the filter's characters is not inside
        // it: `src` selects `src` and what hangs below `src/`, never `srcfoo`.
        dag.mark(2, &["srcfoo/x.c"]);
        dag.mark(1, &["README"]);
        let filter = LogFilter {
            paths: vec!["src".to_string()],
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![5, 3]);
        assert_eq!(page.path_filter, PathFilterState::Applied);
        assert_eq!(
            dag.probe_calls, 1,
            "the probe is batched, one call per page"
        );
    }

    #[test]
    fn path_filter_is_orthogonal_to_other_filters_and_pages() {
        let mut dag = linear_dag();
        dag.mark(5, &["src/a.rs"]);
        dag.mark(4, &["src/b.rs"]);
        dag.mark(3, &["src/c.rs"]);
        dag.mark(2, &["src/d.rs"]);
        dag.mark(1, &["src/e.rs"]);
        let filter = LogFilter {
            user: Some("alice".into()),
            paths: vec!["src/".to_string()],
            ..LogFilter::default()
        };
        let first = walk_page(&mut dag, &[], &[oid(5)], &filter, 1).unwrap();
        assert_eq!(ids(&first), vec![5]);
        assert!(first.has_more);
        let second = walk_page(&mut dag, &first.frontier, &[], &filter, 1).unwrap();
        assert_eq!(ids(&second), vec![3]);
        let third = walk_page(&mut dag, &second.frontier, &[], &filter, 1).unwrap();
        assert_eq!(ids(&third), vec![1]);
        assert!(!third.has_more);
    }

    #[test]
    fn unknown_path_answer_reports_unavailable_not_empty() {
        let mut dag = linear_dag();
        dag.mark(5, &["src/a.rs"]);
        // 4 and the rest have no declared diff: the adapter cannot answer.
        let filter = LogFilter {
            paths: vec!["src".to_string()],
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap();
        assert_eq!(page.path_filter, PathFilterState::Unavailable);
        // Rows already proven positive stay visible; the UI explains the rest.
        assert_eq!(ids(&page), vec![5]);
    }

    #[test]
    fn path_page_stays_bounded_when_nothing_matches() {
        let mut dag = FakeDag::default();
        for n in 1..=40u8 {
            dag.add(
                n,
                i64::from(n) * 10,
                &[n.saturating_sub(1)],
                "commit",
                "alice",
            );
            dag.mark(n, &["docs/only.md"]);
        }
        let filter = LogFilter {
            paths: vec!["missing".to_string()],
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(40)], &filter, 5).unwrap();
        assert!(page.commits.is_empty());
        assert_eq!(page.path_filter, PathFilterState::Applied);
        assert!(!page.scan_truncated);
        assert!(page.has_more, "an empty page is not end of log");
        // One page probes once and asks about at most `limit` commits, so the
        // caller's hunt bound is what caps the total work.
        assert_eq!(dag.probe_calls, 1);
        assert_eq!(dag.probe_ids.len(), 5);
    }

    #[test]
    fn path_scan_budget_truncates_when_cheap_filters_reject_everything() {
        let mut dag = FakeDag::default();
        for n in 1..=50u8 {
            dag.add(
                n,
                i64::from(n) * 10,
                &[n.saturating_sub(1)],
                "commit",
                "alice",
            );
            dag.mark(n, &["src/a.rs"]);
        }
        // A text filter that rejects every commit produces no candidates, so the
        // walk would otherwise read the whole history for one page.
        let filter = LogFilter {
            text: Some("absent-summary".into()),
            paths: vec!["src".to_string()],
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(50)], &filter, 2).unwrap();
        assert!(page.scan_truncated);
        assert!(
            page.has_more,
            "the frontier must resume, not report end of log"
        );
        assert_eq!(page.path_filter, PathFilterState::Applied);
        // No candidate survived, so the adapter is not asked an empty question.
        assert_eq!(dag.probe_calls, 0);
        // The entry that tripped the budget goes back on the heap untouched, so
        // the next page resumes at it instead of skipping a commit.
        assert_eq!(page.frontier.len(), 1);
        assert_eq!(
            page.frontier[0].id,
            oid(50 - 2 * MAX_PATH_SCAN_BATCHES as u8)
        );
    }

    #[test]
    fn blank_paths_are_off_but_invalid_paths_fail_the_page() {
        let mut dag = linear_dag();
        let blanks = LogFilter {
            paths: vec!["  ".to_string(), "/".to_string()],
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(5)], &blanks, 10).unwrap();
        assert_eq!(ids(&page), vec![5, 4, 3, 2, 1]);
        assert_eq!(page.path_filter, PathFilterState::Off);
        assert_eq!(dag.probe_calls, 0);

        for bad in ["../escape", ":(glob)src", "src/../x"] {
            let filter = LogFilter {
                paths: vec![bad.to_string()],
                ..LogFilter::default()
            };
            assert_eq!(
                walk_page(&mut dag, &[], &[oid(5)], &filter, 10).unwrap_err(),
                LogWalkError::InvalidPath,
                "{bad} must be rejected rather than quietly widened"
            );
        }
    }

    #[test]
    fn normalize_paths_dedupes_and_normalizes_separators() {
        let cleaned = normalize_paths(&[
            "src\\a.rs".to_string(),
            " src/a.rs ".to_string(),
            "docs/".to_string(),
            "".to_string(),
        ])
        .unwrap();
        assert_eq!(cleaned, vec!["src/a.rs".to_string(), "docs".to_string()]);
    }

    #[test]
    fn is_active_covers_the_new_fields() {
        assert!(!LogFilter::default().is_active());
        assert!(LogFilter {
            since: Some(1),
            ..LogFilter::default()
        }
        .is_active());
        assert!(LogFilter {
            until: Some(1),
            ..LogFilter::default()
        }
        .is_active());
        assert!(LogFilter {
            paths: vec!["a".to_string()],
            ..LogFilter::default()
        }
        .is_active());
        // A blank-only path list is not a constraint, a rejected one is.
        assert!(!LogFilter {
            paths: vec![" ".to_string()],
            ..LogFilter::default()
        }
        .is_active());
        assert!(LogFilter {
            paths: vec![":(exclude)src".to_string()],
            ..LogFilter::default()
        }
        .is_active());
        // Sort ▸ is an ordering, not a narrowing: it never arms the filter bar.
        assert!(!LogFilter {
            sort: LogSort::Topo,
            ..LogFilter::default()
        }
        .is_active());
        // Graph Options change the row set: unlike sort they ARE active.
        assert!(!LogFilter::default().first_parent);
        assert!(!LogFilter::default().no_merges);
        assert!(LogFilter {
            first_parent: true,
            ..LogFilter::default()
        }
        .is_active());
        assert!(LogFilter {
            no_merges: true,
            ..LogFilter::default()
        }
        .is_active());
    }

    // ---- Graph Options（§5.1）-----------------------------------------------

    /// 一个 merge 9 带着左侧 first-parent 线 8 → 7 → 5 → 4 与右侧 6 → 5。
    /// 6 只通过 merge 的第二父可达：first-parent 若漏掉父边限制，6 就会冒出来；
    /// no-merges 若把整个 merge 子图丢掉，6 同样会消失。
    fn graph_options_dag() -> FakeDag {
        let mut dag = FakeDag::default();
        dag.add(9, 90, &[8, 6], "merge", "alice");
        dag.add(8, 80, &[7], "main one", "alice");
        dag.add(7, 70, &[5], "main two", "bob");
        dag.add(6, 60, &[5], "side one", "carol");
        dag.add(5, 50, &[4], "shared", "alice");
        dag.add(4, 40, &[], "root", "alice");
        dag
    }

    #[test]
    fn first_parent_follows_only_the_first_parent_chain() {
        let mut dag = graph_options_dag();
        // 无过滤时全图（含 6 的旁支）都在；first-parent 只走 9 的 parents[0]，
        // 但 merge 行 9 自己仍是普通一行。
        let all = walk_page(&mut dag, &[], &[oid(9)], &LogFilter::default(), 10).unwrap();
        assert_eq!(ids(&all), vec![9, 8, 7, 6, 5, 4]);
        let filter = LogFilter {
            first_parent: true,
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(9)], &filter, 10).unwrap();
        assert_eq!(
            ids(&page),
            vec![9, 8, 7, 5, 4],
            "the second-parent branch 6 is skipped"
        );
        assert!(!page.has_more);
        // 根 commit 没有父，不是错误：正常出。
        let root_only = walk_page(&mut dag, &[], &[oid(4)], &filter, 10).unwrap();
        assert_eq!(ids(&root_only), vec![4]);
    }

    #[test]
    fn no_merges_hides_merge_rows_but_keeps_both_parent_sides_reachable() {
        let mut dag = graph_options_dag();
        let filter = LogFilter {
            no_merges: true,
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(9)], &filter, 10).unwrap();
        // 9 是 merge：不出行。但它的两个父 8 与 6 都还在堆里，6 的旁支照常出现，
        // 共享尾 5 只出一次。若把 merge 的父边一起丢，这里会少 6。
        assert_eq!(ids(&page), vec![8, 7, 6, 5, 4]);
        assert!(!ids(&page).contains(&9));
        assert!(
            ids(&page).contains(&6),
            "the other side of the merge must survive"
        );
        assert!(!page.has_more);
    }

    #[test]
    fn first_parent_plus_no_merges_is_the_plain_first_parent_line() {
        let mut dag = graph_options_dag();
        let filter = LogFilter {
            first_parent: true,
            no_merges: true,
            ..LogFilter::default()
        };
        let page = walk_page(&mut dag, &[], &[oid(9)], &filter, 10).unwrap();
        // 纯 first-parent 链去掉 merge 行：等价于 linear 的 [8, 7, 5, 4]，无重复、
        // 无旁支 6，也不漏掉不可由第一父到达之外的非 merge 节点。
        assert_eq!(ids(&page), vec![8, 7, 5, 4]);
        assert_eq!(ids(&page).len(), 4);
        assert!(!page.has_more);
    }

    #[test]
    fn graph_options_row_filters_also_apply_to_bare_matches() {
        let dag = graph_options_dag();
        let merge = dag.meta.get(&oid(9)).unwrap().clone();
        let tip = dag.meta.get(&oid(8)).unwrap().clone();
        assert!(LogFilter::default().matches(&merge));
        assert!(!LogFilter {
            no_merges: true,
            ..LogFilter::default()
        }
        .matches(&merge));
        assert!(LogFilter {
            no_merges: true,
            ..LogFilter::default()
        }
        .matches(&tip));
        // first_parent 只限制父边入堆，不改行匹配本身。
        assert!(LogFilter {
            first_parent: true,
            ..LogFilter::default()
        }
        .matches(&merge));
    }

    #[test]
    fn graph_options_ledgered_paging_has_no_shifted_rows_or_cursor_loss() {
        for (first_parent, no_merges, expected) in [
            (true, false, vec![9u8, 8, 7, 5, 4]),
            (false, true, vec![8u8, 7, 6, 5, 4]),
            (true, true, vec![8u8, 7, 5, 4]),
        ] {
            let filter = LogFilter {
                first_parent,
                no_merges,
                ..LogFilter::default()
            };
            let mut dag = graph_options_dag();
            let single = walk_page(&mut dag, &[], &[oid(9)], &filter, 10).unwrap();
            assert_eq!(
                ids(&single),
                expected,
                "single page first_parent={first_parent} no_merges={no_merges}"
            );
            assert!(!single.has_more);
            for page_size in [1usize, 2] {
                let mut dag = graph_options_dag();
                let (rows, flags) =
                    paged_ids_with_ledger(&mut dag, &[oid(9)], &[oid(9)], &filter, page_size)
                        .unwrap();
                assert_eq!(rows, expected, "ledgered paging at size {page_size}");
                assert!(
                    flags.iter().all(|flag| !*flag),
                    "no may_repeat under graph options"
                );
            }
            // 游标续载：第一页 limit 2 的 has_more 与后续页一起复现单页的精确序。
            let mut dag = graph_options_dag();
            let first = walk_page(&mut dag, &[], &[oid(9)], &filter, 2).unwrap();
            assert!(first.has_more, "more rows remain");
            let mut rest = Vec::new();
            let mut frontier = first.frontier.clone();
            while !frontier.is_empty() {
                let page = walk_page(&mut dag, &frontier, &[], &filter, 2).unwrap();
                rest.extend(ids(&page));
                frontier = page.frontier;
            }
            // 无账本 wrapper 会重发共享尾（既有已知退化），但账本路径不能；
            // 这里只钉游标绝不出错/漏行：首段 + 续段覆盖每个期望 oid。
            let mut seen: Vec<u8> = ids(&first);
            for id in &rest {
                if !seen.contains(id) {
                    seen.push(*id);
                }
            }
            assert_eq!(
                seen, expected,
                "cursor resume covers the same non-merge rows"
            );
        }
    }

    // ---- Sort ▸（台账④）----------------------------------------------------

    /// 按游标逐页走完整个 DAG，返回拼接后的完整序——「拼接 == 单大页」的合同用它验证。
    fn paged_ids(
        dag: &mut FakeDag,
        roots: &[Oid],
        filter: &LogFilter,
        page_size: usize,
    ) -> Result<Vec<u8>, LogWalkError> {
        let mut all = Vec::new();
        let mut frontier: Vec<LogFrontierEntry> = Vec::new();
        // 防呆：分页若有回归（游标不消费），宁可 panic 报告，也不要吊死测试运行器。
        // 上界 = 提交数 + 8 页：正常收敛的分页页数不会超过提交数加个位数，测试
        // fixture 里最坏路径（默认档跨页重发）实测 7 页 / 5 提交。
        let budget = dag.meta.len() + 8;
        for _ in 0..budget {
            let page = walk_page(
                dag,
                &frontier,
                if frontier.is_empty() { roots } else { &[] },
                filter,
                page_size,
            )?;
            all.extend(ids(&page));
            if !page.has_more {
                return Ok(all);
            }
            frontier = page.frontier;
        }
        panic!("paged walk made no progress after {budget} pages");
    }

    /// 直接父子对中「父（祖先）先于子（后代）出现」的违例数——graph「竖线不向上指」
    /// 契约的量化形式。
    fn upward_edges(dag: &FakeDag, order: &[u8]) -> Vec<(u8, u8)> {
        let index: HashMap<u8, usize> = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let mut broken = Vec::new();
        for (id, meta) in &dag.meta {
            for parent in &meta.parents {
                let (Some(&child_i), Some(&parent_i)) = (
                    index.get(&id.as_bytes()[0]),
                    index.get(&parent.as_bytes()[0]),
                ) else {
                    continue;
                };
                if parent_i < child_i {
                    broken.push((parent.as_bytes()[0], id.as_bytes()[0]));
                }
            }
        }
        broken.sort();
        broken
    }

    /// 合并 + 时钟漂移：共享尾 3 的提交时间(70)晚于仍在堆里的旁支子 5(50)，
    /// 默认档因此先出父后出子；守卫档必须消化这个违例。
    fn skewed_merge_dag() -> FakeDag {
        let mut dag = FakeDag::default();
        dag.add(6, 100, &[5, 4], "merge", "alice");
        dag.add(5, 50, &[3], "side", "bob");
        dag.add(4, 60, &[3], "main", "alice");
        // 漂移点：3 比它的子 5 更「新」。
        dag.add(3, 70, &[2], "shared", "bob");
        dag.add(2, 80, &[], "root", "alice");
        dag
    }

    #[test]
    fn default_sort_arm_is_the_legacy_walk_exactly() {
        // 手算的旧行为 oracle：纯提交时间合并 walk，无守卫。6(100) → 4(60) 先于
        // 5(50) → 3(70) 越过仍在堆里的 5 → 2(80) 越过 5 → 5。守卫违例恰 1 条，
        // 这是④落地前的既有现状，默认档必须原样保留。
        let mut dag = skewed_merge_dag();
        let filter = LogFilter {
            sort: LogSort::CommitterTime,
            ..LogFilter::default()
        };
        let single = walk_page(&mut dag, &[], &[oid(6)], &filter, 10).unwrap();
        assert_eq!(ids(&single), vec![6, 4, 3, 2, 5]);
        assert_eq!(upward_edges(&dag, &ids(&single)), vec![(3, 5)]);
        // 线性链逐页 = 旧行为逐页（④落地前的 `pages_resume_from_frontier` 同款走序）。
        let mut chain = linear_dag();
        assert_eq!(
            paged_ids(&mut chain, &[oid(5)], &filter, 2).unwrap(),
            vec![5, 4, 3, 2, 1]
        );
        // 显式默认档与 `LogFilter::default()` 逐页逐游标等价，默认路径零漂移。
        let default_paged = paged_ids(&mut dag, &[oid(6)], &LogFilter::default(), 2).unwrap();
        let explicit_paged = paged_ids(&mut dag, &[oid(6)], &filter, 2).unwrap();
        assert_eq!(default_paged, explicit_paged);
        // m56 改变了这两串的现状地位：`paged_ids` 走的是无账本的 `walk_page`
        // 薄包装，它仍拼出跨页重发尾 `3,2`——但那现在是「一次性包装的已知退化」，
        // 且每一页会通过 `LogPage::may_repeat` 自我声明，不再是静默现状。真正的
        // 分页路径（一条 `LogWalkLedger` 贯穿全程）在下方锁成每提交恰好一次。
        // 旧断言（④现状锁）：`assert_eq!(default_paged, vec![6, 4, 3, 2, 5, 3, 2]);`
        // 与页大小 1 的同款断言；新断言：包装档保持原串、账本档去掉重发尾
        // `3,2`。变更理由：跨页重发正是 m56 要消灭的缺陷，锁从「背书默认档行为」
        // 降级为「锁死一次性包装的退化面」，修复面由账本路径接管（§4.1 授权变更）。
        assert_eq!(default_paged, vec![6, 4, 3, 2, 5, 3, 2]);
        assert_eq!(
            paged_ids(&mut dag, &[oid(6)], &LogFilter::default(), 1).unwrap(),
            vec![6, 4, 3, 2, 5, 3, 2]
        );
        // 账本档锁：同一 DAG、同一分页边界，一条贯穿账本让每个提交恰好出现一次，
        // 且全程 `may_repeat` 安静——这就是 session 侧必须换用
        // `walk_page_with_ledger` 的契约。
        for size in [1usize, 2] {
            let (rows, flags) =
                paged_ids_with_ledger(&mut dag, &[oid(6)], &[oid(6)], &LogFilter::default(), size)
                    .unwrap();
            assert_eq!(
                rows,
                vec![6, 4, 3, 2, 5],
                "ledgered default arm at size {size}"
            );
            assert!(
                flags.iter().all(|flag| !*flag),
                "ledgered default arm at size {size} must not flag may_repeat"
            );
        }
    }

    #[test]
    fn topo_arm_holds_a_parent_while_its_child_is_still_queued() {
        let mut dag = skewed_merge_dag();
        let filter = LogFilter {
            sort: LogSort::Topo,
            ..LogFilter::default()
        };
        let single = walk_page(&mut dag, &[], &[oid(6)], &filter, 10).unwrap();
        // 守卫把 3(70) 压到 5(50) 之后：在途直系子为 0 才放行。
        assert_eq!(ids(&single), vec![6, 4, 5, 3, 2]);
        assert!(upward_edges(&dag, &ids(&single)).is_empty());
        // 分页拼接与单大页同序：守卫状态能从 (time, id) 游标完整重建。
        for size in [1usize, 2, 3] {
            assert_eq!(
                paged_ids(&mut dag, &[oid(6)], &filter, size).unwrap(),
                vec![6, 4, 5, 3, 2],
                "topo pagination at page size {size} must not reorder"
            );
        }
    }

    #[test]
    fn author_time_arm_orders_by_author_time_and_guards_children() {
        let mut dag = skewed_merge_dag();
        // FakeDag::add 把作者时间写成与提交时间相同，这里人为解耦两把钟：
        // 5 的「写作时间」最近（90），作者序里 5 必须紧跟 6 出现。
        dag.meta.get_mut(&oid(5)).unwrap().author_time = 90;
        dag.meta.get_mut(&oid(4)).unwrap().author_time = 40;
        dag.meta.get_mut(&oid(3)).unwrap().author_time = 50;
        dag.meta.get_mut(&oid(2)).unwrap().author_time = 60;
        let filter = LogFilter {
            sort: LogSort::AuthorTime,
            ..LogFilter::default()
        };
        let single = walk_page(&mut dag, &[], &[oid(6)], &filter, 10).unwrap();
        // 6(100) → 5(90) → 3(50) 被守卫压下（子 4 在途）→ 4(40) → 3(50) → 2(60)。
        assert_eq!(ids(&single), vec![6, 5, 4, 3, 2]);
        assert!(upward_edges(&dag, &ids(&single)).is_empty());
        // 作者档确实换了一把钟：同一 DAG 的提交时间档给出不同序。
        let committer_order =
            walk_page(&mut dag, &[], &[oid(6)], &LogFilter::default(), 10).unwrap();
        assert_ne!(ids(&committer_order), vec![6, 5, 4, 3, 2]);
        for size in [1usize, 2] {
            assert_eq!(
                paged_ids(&mut dag, &[oid(6)], &filter, size).unwrap(),
                vec![6, 5, 4, 3, 2],
                "author-time pagination at page size {size} must not reorder"
            );
        }
    }

    /// 等时间戳 + 「祖先 id 大于后代 id」：并列打破完全由 Oid 决定，不掺任何输入序。
    fn equal_time_dag() -> FakeDag {
        let mut dag = FakeDag::default();
        // 10 → 9 与 5，5 又是 9 的子：默认档里 9(50,id大) 会抢在堆里的 5 前面出。
        dag.add(10, 50, &[5, 9], "tip", "alice");
        dag.add(5, 50, &[9], "descendant", "bob");
        dag.add(9, 50, &[], "ancestor", "alice");
        dag
    }

    #[test]
    fn equal_timestamps_break_ties_by_oid_not_by_insertion_order() {
        // 同一逻辑 DAG 用两种插入顺序重建：若走序掺了 HashMap 迭代序或输入序，两半
        // 结果会分叉。
        let mut first = equal_time_dag();
        let mut second = FakeDag::default();
        second.add(9, 50, &[], "ancestor", "alice");
        second.add(5, 50, &[9], "descendant", "bob");
        second.add(10, 50, &[5, 9], "tip", "alice");
        for sort in [LogSort::CommitterTime, LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let a = walk_page(&mut first, &[], &[oid(10)], &filter, 10).unwrap();
            let b = walk_page(&mut second, &[], &[oid(10)], &filter, 10).unwrap();
            assert_eq!(
                ids(&a),
                ids(&b),
                "arm {sort:?} must not see insertion order"
            );
        }
        // 默认档按 (50, id降) 出 10,9,5 —— 9 抢在子 5 前，正是守卫要修的那条边。
        let plain = walk_page(&mut first, &[], &[oid(10)], &LogFilter::default(), 10).unwrap();
        assert_eq!(ids(&plain), vec![10, 9, 5]);
        assert_eq!(upward_edges(&first, &ids(&plain)), vec![(9, 5)]);
        // 守卫档把这条边压回去（作者==提交时间，两守卫档键相同、走序相同），
        // 且逐页拼接精确。
        for sort in [LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let mut dag = equal_time_dag();
            let guarded = walk_page(&mut dag, &[], &[oid(10)], &filter, 10).unwrap();
            assert_eq!(ids(&guarded), vec![10, 5, 9], "arm {sort:?}");
            assert!(upward_edges(&dag, &ids(&guarded)).is_empty());
            let mut dag = equal_time_dag();
            assert_eq!(
                paged_ids(&mut dag, &[oid(10)], &filter, 1).unwrap(),
                vec![10, 5, 9],
                "arm {sort:?} paging must concat to the same order"
            );
        }
    }

    #[test]
    fn paged_concat_equals_one_big_page_for_guarded_arms() {
        // 精确续走合同（④新增）：守卫档逐页拼接 == 单大页。默认档在合并尾上有
        // ④之前就存在的跨页重复行（`seen` 按页重置、游标只带堆内容），拼接不等于
        // 大页——该现状锁在 `default_sort_arm_is_the_legacy_walk_exactly` 里，此处
        // 不背书。线性链无合并，默认档天然精确，一并在下方验证。
        for sort in [LogSort::CommitterTime, LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let mut big_dag = linear_dag();
            let big = walk_page(&mut big_dag, &[], &[oid(5)], &filter, 50).unwrap();
            for size in [1usize, 2, 3, 4] {
                let mut dag = linear_dag();
                assert_eq!(
                    paged_ids(&mut dag, &[oid(5)], &filter, size).unwrap(),
                    ids(&big),
                    "linear arm {sort:?} page size {size} concat differs"
                );
            }
        }
        for sort in [LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let mut big_dag = skewed_merge_dag();
            let big = walk_page(&mut big_dag, &[], &[oid(6)], &filter, 50).unwrap();
            for size in [1usize, 2, 3, 4] {
                let mut dag = skewed_merge_dag();
                assert_eq!(
                    paged_ids(&mut dag, &[oid(6)], &filter, size).unwrap(),
                    ids(&big),
                    "merge arm {sort:?} page size {size} concat differs"
                );
            }
        }
    }

    #[test]
    fn sort_arms_compose_with_text_and_path_filters_page_by_page() {
        // 筛选只决定「成不成行」，从不重排出堆序：行序就是该档的弹出序。默认档
        // 弹 6→4→3→2→5，命中行于是是 [3,5]；守卫档弹 6→4→5→3→2 → [5,3]。
        let fixture = || {
            let mut dag = skewed_merge_dag();
            dag.mark(5, &["src/side.rs"]);
            dag.mark(3, &["src/core.rs"]);
            dag
        };
        for (sort, expect) in [
            (LogSort::CommitterTime, vec![3u8, 5]),
            (LogSort::AuthorTime, vec![5, 3]),
            (LogSort::Topo, vec![5, 3]),
        ] {
            let text = LogFilter {
                text: Some("^(side|shared)$".into()),
                regex: true,
                sort,
                ..LogFilter::default()
            };
            let path = LogFilter {
                paths: vec!["src".into()],
                sort,
                ..LogFilter::default()
            };
            let mut dag = fixture();
            let big = walk_page(&mut dag, &[], &[oid(6)], &text, 10).unwrap();
            assert_eq!(ids(&big), expect, "arm {sort:?} text filter rows");
            let mut dag = fixture();
            let big = walk_page(&mut dag, &[], &[oid(6)], &path, 10).unwrap();
            assert_eq!(ids(&big), expect, "arm {sort:?} path filter rows");
            if matches!(sort, LogSort::AuthorTime | LogSort::Topo) {
                // 守卫档：筛选组合下分页边界同样稳定。默认档的跨页重复是既有现状，
                // 与筛选组合正交，不在这里背书。
                let mut dag = fixture();
                assert_eq!(
                    paged_ids(&mut dag, &[oid(6)], &text, 1).unwrap(),
                    expect,
                    "arm {sort:?} text-filtered paging must keep the boundary"
                );
                let mut dag = fixture();
                assert_eq!(
                    paged_ids(&mut dag, &[oid(6)], &path, 1).unwrap(),
                    expect,
                    "arm {sort:?} path-filtered paging must keep the boundary"
                );
            }
        }
    }

    #[test]
    fn sort_arms_survive_empty_and_single_commit_histories() {
        for sort in [LogSort::CommitterTime, LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            // 单提交历史：一行、无后续、逐页拼回同一行。
            let mut dag = FakeDag::default();
            dag.add(1, 10, &[], "only", "alice");
            let page = walk_page(&mut dag, &[], &[oid(1)], &filter, 10).unwrap();
            assert_eq!(ids(&page), vec![1], "arm {sort:?} single commit");
            assert!(!page.has_more);
            // 筛选命中 0 行的空页：空而不报错，游标干净收尾。
            let none = LogFilter {
                text: Some("absent".into()),
                sort,
                ..LogFilter::default()
            };
            let mut dag = FakeDag::default();
            dag.add(1, 10, &[], "only", "alice");
            let page = walk_page(&mut dag, &[], &[oid(1)], &none, 10).unwrap();
            assert!(page.commits.is_empty(), "arm {sort:?} empty page");
            assert!(!page.has_more);
            // 无起始点（空仓库/孤儿游标）在每一档都报同样的错，守卫不改变错误语义。
            let mut dag = FakeDag::default();
            assert_eq!(
                walk_page(&mut dag, &[], &[], &filter, 10).unwrap_err(),
                LogWalkError::NoStart
            );
        }
    }

    #[test]
    fn cyclic_repository_terminates_under_guarded_arms() {
        // 损坏仓库（提交图有环）：守卫的强放回退必须保证前进，绝不空转。
        let mut dag = FakeDag::default();
        dag.add(1, 30, &[2], "cycle-a", "alice");
        dag.add(2, 20, &[1], "cycle-b", "bob");
        dag.add(3, 40, &[1], "tip", "alice");
        // 从尖端进入：走序天然打破环（弹出 1 时 2 尚未在途），单页正常收敛。
        for sort in [LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let page = walk_page(&mut dag, &[], &[oid(3)], &filter, 10).unwrap();
            assert_eq!(ids(&page), vec![3, 1, 2], "arm {sort:?}");
            assert!(!page.has_more, "arm {sort:?} must drain the frontier");
        }
        // 最恶劣的游标形态：环的两侧同时出现在页边界（上一页恰好停在环上），
        // 互挡成立，强放键最大者（1@30）破局，两条各出一行后干净收尾。
        for sort in [LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let frontier = vec![
                LogFrontierEntry {
                    time: 30,
                    id: oid(1),
                },
                LogFrontierEntry {
                    time: 20,
                    id: oid(2),
                },
            ];
            let page = walk_page(&mut dag, &frontier, &[], &filter, 10).unwrap();
            assert_eq!(ids(&page), vec![1, 2], "arm {sort:?} force-release");
            assert!(!page.has_more);
        }
    }

    // ---- 跨页去重账本（m56）--------------------------------------------------

    fn default_filter() -> LogFilter {
        LogFilter {
            sort: LogSort::CommitterTime,
            ..LogFilter::default()
        }
    }

    /// 一条账本贯穿整次走查的逐页驱动器，镜像 session 侧的用法：第 1 页带
    /// `start`、空游标，之后每页只回传游标。返回拼接行序 + 每页 `may_repeat`，
    /// 让测试既能锁行序又能锁「安静/响亮」信号。防呆预算同 `paged_ids`：
    /// 提交数 + 8 页（fixture 最坏路径实测 7 页 / 5 提交）。
    fn paged_ids_with_ledger(
        dag: &mut FakeDag,
        roots: &[Oid],
        tips: &[Oid],
        filter: &LogFilter,
        page_size: usize,
    ) -> Result<(Vec<u8>, Vec<bool>), LogWalkError> {
        let mut ledger = LogWalkLedger::new(LogWalkIdentity::new(tips, filter));
        let mut all = Vec::new();
        let mut flags = Vec::new();
        let mut frontier: Vec<LogFrontierEntry> = Vec::new();
        let budget = dag.meta.len() + 8;
        for _ in 0..budget {
            let page = walk_page_with_ledger(
                dag,
                &frontier,
                if frontier.is_empty() { roots } else { &[] },
                filter,
                page_size,
                &mut ledger,
            )?;
            all.extend(ids(&page));
            flags.push(page.may_repeat);
            if !page.has_more {
                return Ok((all, flags));
            }
            frontier = page.frontier;
        }
        panic!("ledgered paged walk made no progress after {budget} pages");
    }

    /// 三尖端共享一个根（union 形历史）：分支多选会把多个 ref 同时作为起始尖端，
    /// 共享祖先从每条线都可达——无账本分页时每条线各重发一遍尾段。
    fn three_tip_union_dag() -> FakeDag {
        let mut dag = FakeDag::default();
        dag.add(30, 90, &[20], "tip-a", "alice");
        dag.add(21, 85, &[20], "tip-b", "bob");
        dag.add(22, 80, &[20], "tip-c", "carol");
        dag.add(20, 70, &[10], "shared", "alice");
        dag.add(10, 60, &[], "root", "bob");
        dag
    }

    #[test]
    fn measured_repro_two_tips_shared_tail_emits_each_commit_once() {
        // §1 的实测形状：页大小 4 的两页在无账本下是 [6,4,3,2] + [5,3,2]。
        let mut dag = skewed_merge_dag();
        let filter = default_filter();
        let first = walk_page(&mut dag, &[], &[oid(6)], &filter, 4).unwrap();
        assert_eq!(ids(&first), vec![6, 4, 3, 2]);
        let second = walk_page(&mut dag, &first.frontier, &[], &filter, 4).unwrap();
        assert_eq!(
            ids(&second),
            vec![5, 3, 2],
            "wrapper still repeats: that is the bug"
        );

        // 同图同页界，一条账本贯穿：3 和 2 跨两页恰好一次，一行不丢。
        let mut dag = skewed_merge_dag();
        let mut ledger = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
        let page1 =
            walk_page_with_ledger(&mut dag, &[], &[oid(6)], &filter, 4, &mut ledger).unwrap();
        assert_eq!(ids(&page1), vec![6, 4, 3, 2]);
        assert!(!page1.may_repeat, "a ledgered page may not flag");
        let page2 =
            walk_page_with_ledger(&mut dag, &page1.frontier, &[], &filter, 4, &mut ledger).unwrap();
        assert_eq!(
            ids(&page2),
            vec![5],
            "5 was the only survivor of page 1's heap"
        );
        assert!(!page2.may_repeat);
        assert!(!page2.has_more);
        let mut concat: Vec<u8> = ids(&page1);
        concat.extend(ids(&page2));
        assert_eq!(
            concat,
            vec![6, 4, 3, 2, 5],
            "exactly the single-big-page order, no repeats"
        );
    }

    #[test]
    fn fresh_ledger_per_page_reproduces_the_old_duplicates() {
        // 每页新建账本 = 没有账本：必须原样拼出旧的跨页重发尾 `3,2`。锁死这条，
        // 未来任何重构都无法悄悄丢掉「同一账本贯穿全程」的接线而不自知。
        let mut dag = skewed_merge_dag();
        let filter = default_filter();
        let mut all = Vec::new();
        let mut frontier: Vec<LogFrontierEntry> = Vec::new();
        for _ in 0..8 {
            let mut ledger = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
            let roots = [oid(6)];
            let page = walk_page_with_ledger(
                &mut dag,
                &frontier,
                if frontier.is_empty() {
                    roots.as_slice()
                } else {
                    &[]
                },
                &filter,
                2,
                &mut ledger,
            )
            .unwrap();
            all.extend(ids(&page));
            if !page.has_more {
                break;
            }
            frontier = page.frontier;
        }
        assert_eq!(
            all,
            vec![6, 4, 3, 2, 5, 3, 2],
            "per-page ledgers are a missing ledger"
        );
    }

    #[test]
    fn every_sort_arm_resumes_without_repeats_under_one_ledger() {
        for sort in [LogSort::CommitterTime, LogSort::AuthorTime, LogSort::Topo] {
            let filter = LogFilter {
                sort,
                ..LogFilter::default()
            };
            let mut big = skewed_merge_dag();
            let oracle = walk_page(&mut big, &[], &[oid(6)], &filter, 50).unwrap();
            for size in [1usize, 2, 3, 4] {
                let mut dag = skewed_merge_dag();
                let (rows, flags) =
                    paged_ids_with_ledger(&mut dag, &[oid(6)], &[oid(6)], &filter, size).unwrap();
                assert_eq!(
                    rows,
                    ids(&oracle),
                    "arm {sort:?} page size {size}: ledgered concat must equal the big page"
                );
                assert!(
                    flags.iter().all(|flag| !*flag),
                    "arm {sort:?} page size {size}: a served ledger must stay quiet"
                );
            }
        }
    }

    #[test]
    fn ledgered_walk_survives_a_cursor_roundtrip_through_json_shapes() {
        // 游标往返稳定性：把第 N 页的游标原样序列化-反序列化再喂回（DTO 只带
        // (time, id)，这里用等价的 clone 建模），第 N+1 页的行序必须与不往返时
        // 完全一致——账本改变的是「哪些行出现」，不改变游标携带的任何排序信息。
        let mut dag = skewed_merge_dag();
        let filter = default_filter();
        let mut ledger = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
        let page1 =
            walk_page_with_ledger(&mut dag, &[], &[oid(6)], &filter, 2, &mut ledger).unwrap();
        // 「往返」：按 DTO 形状重建（clone 保真序，sort 在 walk 内幂等，重放无害）。
        let wire: Vec<LogFrontierEntry> = page1.frontier.clone();
        assert_eq!(
            wire, page1.frontier,
            "the cursor survives the roundtrip untouched"
        );
        let page2 = walk_page_with_ledger(&mut dag, &wire, &[], &filter, 2, &mut ledger).unwrap();
        // 同一状态的第二驱动器，页界一致：行序逐页相同。
        let mut dag2 = skewed_merge_dag();
        let mut ledger2 = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
        let other1 =
            walk_page_with_ledger(&mut dag2, &[], &[oid(6)], &filter, 2, &mut ledger2).unwrap();
        let other2 =
            walk_page_with_ledger(&mut dag2, &other1.frontier, &[], &filter, 2, &mut ledger2)
                .unwrap();
        assert_eq!(ids(&page1), ids(&other1));
        assert_eq!(
            ids(&page2),
            ids(&other2),
            "roundtrip must not reorder the next page"
        );
        assert_eq!(page2.frontier, other2.frontier);
    }

    #[test]
    fn filtered_ledgered_walks_record_only_real_rows() {
        // 文本档：被筛掉的提交照常推父，但绝不进账本；否则「曾弹出的淘汰者」
        // 会在后续页把合法行压掉——那是把重复行 bug 换成丢行 bug。
        let filter = LogFilter {
            user: Some("alice".into()),
            sort: LogSort::CommitterTime,
            ..LogFilter::default()
        };
        let mut dag = skewed_merge_dag();
        // 账本先记下一个未来会合法成行的提交（2 是 alice 的行）。第 1 页（空游标）
        // 会按设计清空这种外来的旧记忆；若哪天「页 1 自重置」回归，2 会被旧账本
        // 压掉——这条断言就是丢行的回归锁。
        let mut ledger = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
        ledger.record(&oid(2));
        let (rows, flags) =
            paged_ids_with_ledger_with(&mut dag, &[oid(6)], &filter, 1, &mut ledger);
        // alice 的行 = 6、4、2（3、5 是 bob）。页大小 1 的多页拼接不重不漏。
        assert_eq!(
            rows,
            vec![6, 4, 2],
            "text filter + ledger: rows complete, no repeats"
        );
        assert!(flags.iter().all(|flag| !*flag));
        assert!(
            !ledger.contains(&oid(3)),
            "a filtered-out pop must never be recorded"
        );

        // 路径档：探针淘汰的候选同样不进账本。
        let path_filter = LogFilter {
            paths: vec!["src".into()],
            sort: LogSort::CommitterTime,
            ..LogFilter::default()
        };
        let mut dag = skewed_merge_dag();
        dag.mark(5, &["src/side.rs"]);
        dag.mark(3, &["src/core.rs"]);
        // 6、4、2 声明为「确实没碰 src」——探针答 No，是淘汰者而非行。
        dag.mark(6, &["docs/a.md"]);
        dag.mark(4, &["docs/b.md"]);
        dag.mark(2, &["docs/c.md"]);
        let mut dag2 = skewed_merge_dag();
        dag2.mark(5, &["src/side.rs"]);
        dag2.mark(3, &["src/core.rs"]);
        dag2.mark(6, &["docs/a.md"]);
        dag2.mark(4, &["docs/b.md"]);
        dag2.mark(2, &["docs/c.md"]);
        let big = walk_page(&mut dag2, &[], &[oid(6)], &path_filter, 50).unwrap();
        // 手算：6、4 被探针淘汰但照常推父；3(70) 先于 5(50) 成行——时间序，
        // 不是编号序。
        assert_eq!(
            ids(&big),
            vec![3, 5],
            "path rows come from the probe, unchanged"
        );
        let (rows, flags) =
            paged_ids_with_ledger(&mut dag, &[oid(6)], &[oid(6)], &path_filter, 1).unwrap();
        assert_eq!(
            rows,
            ids(&big),
            "path filter + ledger: paged concat equals the big page"
        );
        assert!(flags.iter().all(|flag| !*flag));
    }

    /// `paged_ids_with_ledger` 的显式账本变体：容量测试需要预置/缩容账本。
    fn paged_ids_with_ledger_with(
        dag: &mut FakeDag,
        roots: &[Oid],
        filter: &LogFilter,
        page_size: usize,
        ledger: &mut LogWalkLedger,
    ) -> (Vec<u8>, Vec<bool>) {
        let mut all = Vec::new();
        let mut flags = Vec::new();
        let mut frontier: Vec<LogFrontierEntry> = Vec::new();
        // 防呆预算同 `paged_ids`：提交数 + 8 页（推导见彼处注释）。
        let budget = dag.meta.len() + 8;
        for _ in 0..budget {
            let page = walk_page_with_ledger(
                dag,
                &frontier,
                if frontier.is_empty() { roots } else { &[] },
                filter,
                page_size,
                ledger,
            )
            .unwrap();
            all.extend(ids(&page));
            flags.push(page.may_repeat);
            if !page.has_more {
                return (all, flags);
            }
            frontier = page.frontier;
        }
        panic!("ledgered paged walk made no progress after {budget} pages");
    }

    #[test]
    fn ledger_at_capacity_returns_every_row_and_flags_may_repeat() {
        // 容量 4（测试用缩容，生产上限见 `MAX_LEDGER_ENTRIES` 推导注释）：
        // 歪斜图 5 行、页大小 2。前 4 行安静记账，第 5 行起响亮可能重复——
        // 但没有任何一行被丢弃（选项 (a)）。
        let filter = default_filter();
        let mut dag = skewed_merge_dag();
        let mut ledger =
            LogWalkLedger::with_max_entries(LogWalkIdentity::new([&oid(6)], &filter), 4);
        let (rows, flags) =
            paged_ids_with_ledger_with(&mut dag, &[oid(6)], &filter, 2, &mut ledger);
        // 行序与无限容量完全一致：容量只关掉「记住」，不关掉「发出」。
        assert_eq!(rows, vec![6, 4, 3, 2, 5]);
        assert!(ledger.is_overflowed());
        // 手算：页大小 2 → 页 1 记 6、4，页 2 记 3、2（第 4 条恰好装满容量 4，
        // `record` 仍成功）；页 3 记 5 时 `len >= max` → 该次 record 失败，
        // 本页的 `may_repeat |= !record(..)` 翻成 true——且页 3 恰好是末页
        //（前沿清空、has_more=false），所以旗标序列止于此页。注意页头的
        // `is_overflowed()` 读取只反映**上一页**遗留的溢出，本页内新增的溢出
        // 靠 `record` 返回值兜底，两条路都通向同一旗标。
        assert_eq!(flags, vec![false, false, true], "overflow page flags first");
    }

    #[test]
    fn three_tips_union_walk_emits_the_shared_tail_once() {
        // 分支多选的形状：三个尖端共享一条尾。无账本逐页（页大小 2）会把共享尾
        // 重发多遍；一条账本让 20、10 各出现一次，五个提交一个不丢。
        let filter = default_filter();
        let tips = [oid(30), oid(21), oid(22)];
        // 单尖端起步对照（走通即可，真正的考验在下面多点起始）。
        let mut plain = three_tip_union_dag();
        let _single_tip_rows = paged_ids(&mut plain, &[oid(30)], &filter, 2).unwrap();
        // 旁支尖端在单尖端起步时不在堆里，此形状的真正考验在多点起始：
        // 直接用三尖端游标进入（session 侧多 ref 起步的游标形状）。
        let mut dag = three_tip_union_dag();
        let mut ledger = LogWalkLedger::new(LogWalkIdentity::new(&tips, &filter));
        let frontier = vec![
            LogFrontierEntry {
                time: 90,
                id: oid(30),
            },
            LogFrontierEntry {
                time: 85,
                id: oid(21),
            },
            LogFrontierEntry {
                time: 80,
                id: oid(22),
            },
        ];
        let mut all = Vec::new();
        let mut flags = Vec::new();
        let mut frontier_now = frontier.clone();
        // 防呆预算同 `paged_ids`（提交数 + 8 页，推导见彼处）。
        for _ in 0..(dag.meta.len() + 8) {
            let page = walk_page_with_ledger(&mut dag, &frontier_now, &[], &filter, 2, &mut ledger)
                .unwrap();
            all.extend(ids(&page));
            flags.push(page.may_repeat);
            if !page.has_more {
                break;
            }
            frontier_now = page.frontier;
        }
        assert_eq!(
            all,
            vec![30, 21, 22, 20, 10],
            "union walk: shared tail once each"
        );
        assert!(flags.iter().all(|flag| !*flag));
        // 同一游标形状走无账本对照：确实出现重复（多尖端起步同样踩坑，页大小 2
        // 下第 2 页从 {22} 起步会把 20、10 再推一遍）。
        let mut repeat_total = Vec::new();
        let mut frontier_now = frontier;
        for _ in 0..(dag.meta.len() + 8) {
            let page = walk_page(&mut dag, &frontier_now, &[], &filter, 2).unwrap();
            repeat_total.extend(ids(&page));
            if !page.has_more {
                break;
            }
            frontier_now = page.frontier;
        }
        assert!(
            repeat_total.len() > all.len(),
            "control must repeat, saw {repeat_total:?} vs ledgered {all:?}"
        );
        // 起始尖端集归一化：录入顺序与重复项不改身份。
        assert_eq!(
            LogWalkIdentity::new([&oid(22), &oid(30), &oid(30), &oid(21)], &filter),
            LogWalkIdentity::new(&tips, &filter)
        );
    }

    #[test]
    fn page_one_livelock_claim_does_not_reproduce() {
        // §1 的「页 1 livelock」声称：默认档单页走查可能空转不退出。用假 DAG
        // 正面复现，结论：**不可复现**。默认档 while 循环每轮要么从有限堆弹走
        // 一个条目，要么堆空即 `break`（deferred/forced 通道只在守卫档开启），
        // 单次调用必然返回。连最恶劣形状（坏仓库：提交图 1↔2 有环）也只是
        // 「每页恰好带一行」的交替续走——那是推进，不是空转。
        let filter = default_filter();
        let mut dag = FakeDag::default();
        dag.add(1, 30, &[2], "cycle-a", "alice");
        dag.add(2, 20, &[1], "cycle-b", "bob");
        dag.add(3, 40, &[1], "tip", "alice");
        // 页 1（空游标 + start）：单调用直接收敛。
        let page = walk_page(&mut dag, &[], &[oid(3)], &filter, 10).unwrap();
        assert_eq!(ids(&page), vec![3, 1, 2]);
        assert!(
            !page.has_more,
            "cyclic graph drains in one default-arm page"
        );
        // 坏游标（环两侧同场）+ 页大小 1：包装档每页都返回且每页带行。有界
        // 6 页 = 交替周期 2 的三倍，足以锁死形状且不掩盖任何周期行为。
        let mut dag = FakeDag::default();
        dag.add(1, 30, &[2], "cycle-a", "alice");
        dag.add(2, 20, &[1], "cycle-b", "bob");
        let bad_cursor = vec![
            LogFrontierEntry {
                time: 30,
                id: oid(1),
            },
            LogFrontierEntry {
                time: 20,
                id: oid(2),
            },
        ];
        let mut pingpong = Vec::new();
        let mut frontier = bad_cursor;
        for _ in 0..6 {
            let page = walk_page(&mut dag, &frontier, &[], &filter, 1).unwrap();
            assert!(
                !page.commits.is_empty(),
                "every page makes progress: no livelock"
            );
            pingpong.extend(ids(&page));
            frontier = page.frontier;
        }
        // 这不是 livelock，是有环图在「无跨页记忆」下的无限续走（每页一行，
        // 有推进）。账本档在同一环上干净收尾：第二次遇到 1 即被跨页记忆拦停。
        assert_eq!(
            pingpong,
            vec![1, 2, 1, 2, 1, 2],
            "wrapper ping-pong, one row per page"
        );
        let mut dag = FakeDag::default();
        dag.add(1, 30, &[2], "cycle-a", "alice");
        dag.add(2, 20, &[1], "cycle-b", "bob");
        let (rows, flags) =
            paged_ids_with_ledger(&mut dag, &[oid(1)], &[oid(1)], &filter, 1).unwrap();
        assert_eq!(rows, vec![1, 2], "the ledger terminates the cyclic walk");
        assert!(flags.iter().all(|flag| !*flag));
    }

    #[test]
    fn ledger_identity_and_page_one_semantics_are_lossless() {
        let filter = default_filter();
        // 筛选身份不匹配的账本：在第 1 页保持惰性且不重置对方，在续走页响亮。
        let text = LogFilter {
            text: Some("x".into()),
            ..default_filter()
        };
        let mut alien = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &text));
        alien.record(&oid(1));
        let mut dag = skewed_merge_dag();
        let page =
            walk_page_with_ledger(&mut dag, &[], &[oid(6)], &filter, 10, &mut alien).unwrap();
        assert_eq!(
            ids(&page),
            vec![6, 4, 3, 2, 5],
            "a mismatched ledger may not suppress"
        );
        assert!(!page.may_repeat, "page 1 is repeat-free by construction");
        assert!(
            alien.contains(&oid(1)),
            "page 1 must not reset a foreign ledger"
        );
        assert_eq!(
            alien.len(),
            1,
            "only its own old record, nothing from this walk"
        );

        // 同身份账本在第 1 页自重置：刷新 = 重新起步，绝不拿旧记忆压掉新行。
        let mut stale = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
        for id in [6u8, 4, 3, 2, 5] {
            stale.record(&oid(id));
        }
        let mut dag = skewed_merge_dag();
        let page =
            walk_page_with_ledger(&mut dag, &[], &[oid(6)], &filter, 10, &mut stale).unwrap();
        assert_eq!(
            ids(&page),
            vec![6, 4, 3, 2, 5],
            "a refresh must show everything"
        );
        assert_eq!(
            stale.len(),
            5,
            "records are the fresh page's, not the stale union"
        );

        // 无账本包装的续走页：响亮 may_repeat。第 1 页（limit 4，测量过的形状）
        // 干净收尾但留下前沿 {5}；续走页照旧把第 1 页发过的 3 再发一遍——
        // 这正是本次修复的测量现象，包装器保留它并响亮认领。
        let mut dag = skewed_merge_dag();
        let first = walk_page(&mut dag, &[], &[oid(6)], &filter, 4).unwrap();
        assert!(
            !first.may_repeat,
            "wrapper page 1 is repeat-free by construction"
        );
        let resume = walk_page(&mut dag, &first.frontier, &[], &filter, 2).unwrap();
        assert_eq!(
            ids(&resume),
            vec![5, 3],
            "the known degradation stays as-is"
        );
        assert!(resume.may_repeat, "a resumed wrapper page must flag");

        // 带账本续走中途换筛选：旧账本对新筛选惰性，续走页响亮而非压行。
        let mut ledger = LogWalkLedger::new(LogWalkIdentity::new([&oid(6)], &filter));
        let mut dag = skewed_merge_dag();
        let first =
            walk_page_with_ledger(&mut dag, &[], &[oid(6)], &filter, 2, &mut ledger).unwrap();
        assert_eq!(ids(&first), vec![6, 4]);
        let switched =
            walk_page_with_ledger(&mut dag, &first.frontier, &[], &text, 2, &mut ledger).unwrap();
        assert!(
            switched.may_repeat,
            "the new filter has no cross-page memory"
        );
    }
}
