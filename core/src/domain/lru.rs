//! 计算 diff 载荷的按字节预算 LRU 缓存（DESIGN.md 4.12.7「Diff 缓存 | 内存 |
//! LRU 64MB，key = (oldOid, newOid, 空白策略)」、4.2 分层图「Cache — … LRU diff
//! 缓存（上限 64MB）」、4.12.6 读路径「命中 LRU 直接返回；否则 gix 计算 → 分页
//! 返回 → 写回 LRU（带空白策略 key）」、4.5「所有缓存走统一 LRU 并有上限」）。
//! 纯 `std`，无第三方 crate —— `domain/` 只编译到 std（4.12.2 的分层约束）。
//!
//! ## 为什么键不是两个 oid
//! 4.12.7 把键字面写成 `(oldOid, newOid, 空白策略)`，但本代码库里 diff 的两边
//! 并不总是对象：`app::RepoSession::baseline_pair` 的三个分支里，`Head` 与
//! `Index` 基线的新侧是**工作区文件**、`Index` 基线的旧侧是**索引项**，二者都
//! 没有 oid（`Index` 分支对 `resolved_oid` 的诚实回答就是 `None`）。所以键的两
//! 侧是「身份字节（[`Side::identity`]）+ 计算该 diff 时这一侧内容的字节数
//! （[`Side::bytes`]）」：有 oid 的调用方放 oid 十六进制，其余按下一节的口径放
//! 内容摘要，`bytes` 永远作为额外判别项。把键类型做成 oid 会让工作区基线在类型
//! 上就进不了缓存——功能真降级，故不可如此。第三段直接用真的
//! [`WhitespaceStrategy`] 而不是序列化替身：键无法在策略未定之前被铸出来，枚举
//! 即依据。
//!
//! ## 第四段是 context，且存的是生效值
//! 表行漏了一段：`crate::domain::diff::FileDiff::compute` 吃的第三个参数（上下文
//! 行数）和策略一样决定输出，同两侧内容在 context=3 与 context=20 下的 hunk 行
//! 数不同。漏掉它不是「多算一次」而是「答错」——缓存会把窄上下文的 hunk 端给宽
//! 上下文的请求，而用户刚在设置页把上下文调大。所以 [`CacheKey::context`] 是第四
//! 段，存的是**生效值**：请求值 `None` 必须先落成实际计算用的那个数，`None`、请
//! 求默认值、恰好等于默认值三者必须是同一个键，否则每个不带参数的读取都自带一个
//! miss。归一化由铸键的那一侧负责（`crate::app::side`，唯一能同时看到设置与请求
//! 的地方）而不是记在调用方心里：写成约定就是一句注释，等下一个调用点忘了就失效。
//!
//! ## 令牌由内容摘要铸，而不是 (路径, mtime, 长度)
//! `bench diff 10000` 的分段实测（`.tmp/bench-diffsplit.log`，10k 行 fixture，
//! 3 轮）：`open` 0–1ms、`read` 0–1ms、`compute` 69–73ms——缓存真正省掉的是计算
//! 段，读侧几乎免费。既然读免费，把两侧字节喂进 [`super::digest::Sha256`] 就是
//! 付得起的：摘要只吃渲染闸门 [`super::diff::LARGE_FILE_BYTES`]（1 MiB）以内的侧
//! ——超出的侧根本不铸键（`crate::app::side` 的 `digestible` 直接放弃这一段），
//! 于是 miss 至多摘要 2 MiB（两侧都到闸门的情形），SHA-256 约 1.2–3.4ms，换掉的
//! 是那 70ms。用内容摘要而不是
//! (路径, mtime, 长度) 换来的是三件 (路径, mtime) 做不到的事：同内容不同基线（HEAD
//! 移动但该文件的 blob 未变）仍然命中；mtime 粒度内的改写必然 miss；工作区与索引
//! 两侧无需各自的端口方法就能定名。代价是每次 miss 多一次摘要，而上界已给出。
//!
//! ## 表示法与复杂度
//! 精确 LRU 需要「任意节点 O(1) 摘除 + 追加到 MRU 端」。实现是 `HashMap<K,
//! usize>`（键 → arena 槽位下标）+ 槽位数组 `slots` + 两个下标数组
//! （`prev`/`next`）与一个计费数组（`charged`）把活槽串成双向链表，另有一组
//! （`owner_of`/`own_prev`/`own_next`）把同一批槽按所有者串成第二条链表，死槽进
//! freelist 复用。get / insert / 单条摘除 / 单步淘汰 / 按所有者释放都是 O(1) 摊还
//! （后者是 O(被释放条数)，与 arena 大小无关），唯一的摊还
//! 来源是 HashMap 探测，没有任何随条目数增长的循环；`clear` 是 O(活条目数)，
//! 因为每个 K、V 都要真 drop。被否决的两个替身：VecDeque + 线性摘除让每次
//! **命中**都要 O(n) touch，n 的上界 = 预算 ÷ 最小条目账
//! [`LruCache::entry_charge`] 加 [`LruCache::owner_charge`]（零字节载荷是最坏情形），64MB 预算下是十万到百万
//! 级，每次命中为省一次 gix 计算的收益反付几十万次搬移，不值；Box 指针节点或
//! Rc<RefCell> 链表要么 unsafe 要么引用计数开销，下标 arena 用每条多几个
//! `usize` 的确定性代价换来全程 safe。淘汰循环的终止性不依赖表示法：每条条目
//! 至少入账这两个值之和个字节且该和恒 > 0，循环每轮 total 严格
//! 下降至少一个条目账，轮数上界 = 插入前的活条目数——零字节载荷也不例外。
//!
//! ## 字节账本：收什么、诚实地不收什么
//! 单条条目入账 = [`LruCache::entry_charge`]（arena 槽 `Option<(K, V)>`、
//! `prev`/`next`/`charged` 三个平行槽、HashMap 里一格 `(K, 下标)`）+ [`LruCache::owner_charge`]
//! （`owner_of`/`own_prev`/`own_next` 三个平行槽，所有者分账的代价）+ 调用方声明的
//! `external_bytes`（K、V 指针后面挂的堆）。四项全部由 `std::mem::size_of` 在单态化
//! 时算出，不是挑出来的常量。`external_bytes` 由调用方声明而不
//! 是缓存自测，是因为 `V: Clone` 对缓存是黑盒：用 `size_of::<V>()` 自测会把
//! 1 MiB 的 diff 记成一个二十几字节的胖指针，64MB 上限当场变成小说。键侧堆由
//! [`CacheKey::identity_bytes`] 精确给出：`Box<[u8]>` 从 `&[u8]` 或
//! `Vec::into_boxed_slice` 铸出时容量修到与长度相等，声明长度就是声明分配，
//! 不存在「长度诚实、容量说谎」。载荷侧要求调用方按**容量**（`Vec::capacity`
//! 一类）而不是长度声明，宁可高估（容量 ≥ 长度，恒成立）。
//!
//! 刻意不入账的四样，各自有界、且只会低估不会高估：HashMap 内部表的扩容余量
//! （std 的表按比例留空槽，量级小于载荷本体）；分配器的每分配元数据；淘汰后
//! 不收缩的槽位数组尾——死槽被正常周转复用，只有「驻留峰值远高于当前驻留」才
//! 留下持久尾，其长度受淘汰前瞬时条目数封顶（瞬时 total ≤ 预算 + 单条条目账 ⇒
//! 瞬时条目 ≤ 2 × 预算 ÷ 条目账），尾宽 ≤ 条目账给出的同一比值再乘预算，对载荷
//! 主导的真实 diff 键远小于此，且 `clear`（挂起路径按 4.7 会调用）全部归还；
//! 最后是所有者登记表本身——每格一个仓库令牌，条数上界是**同时打开**的仓库数
//! [`crate::settings::MAX_OPEN_REPOS_MAX`]（88），与缓存了多少条无关，故其量级是
//! 千字节级常数，写死在设置的取值范围里而不是随使用增长。
//! 另外如实声明瞬时峰值：一次 insert 在淘汰完成前同时持有新条目和待逐条目，
//! 被计入的 total 瞬时可到「预算 + 单条条目账」，这是「上限 64MB」的诚实读法，
//! 不是「恰好 64MB」。
//!
//! ## 条目按所有者分账
//! [`DIFF_CACHE_BUDGET_BYTES`] 是**整个进程一份**的预算，而一个进程可以同时开
//! [`crate::settings::MAX_OPEN_REPOS_MAX`] 个仓库。既然预算是一份，缓存就必须自己
//! 带一把作用域锁，否则它就不是「上限 64MB」而是「每个所有者各 64MB」。因此每条
//! 条目带一个所有者令牌（[`LruCache::insert`] 的 `owner` 参数），仓库关闭与容量
//! 淘汰都要能把这个所有者的条目立刻清出去，见 [`LruCache::release_owned`]——否则
//! 关掉的仓库会把自己的 diff 漏进别的仓库的份额里，而那个仓库的用户永远不知道自己
//! 的缓存被人占了一半。
//!
//! ## 可观测性不靠计数器暴露在外面
//! [`LruCache::hits`] 与 [`LruCache::misses`] 与自增同处一把锁内，因此它们与
//! [`LruCache::total_bytes`]、[`LruCache::len`] 是同一瞬间的事实。
//! [`LruCache::observe`] 一次取齐这一组，并在每 2^OBSERVE_PERIOD_BITS 次读取的
//! 边界返回一个报告：边界取 2 的幂，是因为「每 N 次」的 N 需要一个依据，而 2 的
//! 幂是唯一能由位与免费判定、又不需要计数器与配置项的那个 N——32 次读里出现一次
//! 日志，既够算出命中率，又不至于让一个来回切标签页的用户刷出满屏。调用方（
//! `crate::app::session`）把非 `None` 的报告喂给 `tracing`，于是「命中 LRU 直接
//! 返回」在日志里可查证，而不必新造一个 DTO、一条 IPC 命令和一对文案键。计数器
//! 随缓存生命周期累计，`clear` 与 `release_owned` 刻意不清零——清空内容不等于抹
//! 掉历史账。
//!
//! ## 零预算的语义
//! [`LruCache::with_budget`]`(0)` 是合法输入，语义明确：什么都不存、不循环、
//! 不 panic。条目账恒 > 0，故任何插入都在进门检查处被拒，链表与淘汰循环都不
//! 会被碰到——「预算为 0 时淘汰空转」这类事故在结构上不可达。

use super::diff::WhitespaceStrategy;
use super::digest::Digest;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::mem::size_of;

/// The whole-cache byte budget mandated by DESIGN.md 4.12.7 (「LRU 64MB」, the
/// Diff-cache row) and drawn in the 4.2 layering diagram (「LRU diff 缓存（上限
/// 64MB）」). Not a tuned value — moving it requires moving the table row first.
pub const DIFF_CACHE_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Sentinel for "no slot", one past any possible arena length on any supported
/// platform, so it can never alias a real slot index.
const NIL: usize = usize::MAX;

/// One side of a cached comparison, identified the way a caller can actually
/// name it. See the module docs for why this is not an oid.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Side {
    /// What uniquely names this side at compute time, compared byte-exactly.
    /// For a repository object that is the oid hex; for a worktree file or an
    /// index entry — neither of which has an oid — it is the content digest
    /// minted by [`Side::from_digest`]. The cache gives the bytes no meaning;
    /// it only gives them equality, which is why one field serves both.
    pub identity: Box<[u8]>,
    /// Byte length of this side's content when the cached diff was computed.
    /// A second discriminator beside [`Side::identity`], kept unconditionally
    /// rather than only for the callers that seem to need it: a digest names
    /// content, and a length is free corroboration that costs nothing in the
    /// key's charge (it is one `u64` inside an already-sized slot) while
    /// keeping a length-only caller able to contradict a stale identity.
    pub bytes: u64,
}

impl Side {
    /// Builds one side from a token and the content length the token names.
    /// `identity` takes anything `Into<Box<[u8]>>` provides — `Vec<u8>`,
    /// `String`, `Cow`, an already-exact `Box<[u8]>`; borrowed tokens enter as
    /// `s.as_bytes().as_slice().to_vec().into_boxed_slice()` or plain
    /// `to_vec()`. Every route lands on capacity equal to length, which is
    /// what makes [`CacheKey::identity_bytes`] an exact charge rather than an
    /// estimate.
    pub fn new(identity: impl Into<Box<[u8]>>, bytes: u64) -> Self {
        Self {
            identity: identity.into(),
            bytes,
        }
    }

    /// Names a side by the digest of the bytes it was computed from — the
    /// route the diff read path takes, per the module docs. Fixed width
    /// ([`Digest::BYTES`], 32) whatever the file size, which is what keeps the
    /// key's charge constant instead of proportional to the content it
    /// identifies; `bytes` still records the content length as the second
    /// discriminator, so a caller that knows a length without the bytes can
    /// contradict a stale entry even in principle.
    pub fn from_digest(digest: &Digest, bytes: u64) -> Self {
        Self {
            identity: digest.as_bytes().to_vec().into_boxed_slice(),
            bytes,
        }
    }
}

/// Identifies one owner inside the owner registry. An arena index, so its
/// width only has to reach the high-water mark of *simultaneously* live owners:
/// the registry prunes an entry the moment its last entry is retracted, and the
/// number of simultaneously open repositories is capped by
/// [`crate::settings::MAX_OPEN_REPOS_MAX`], two orders of magnitude below what
/// `u32` names. Narrowing the per-slot link from 8 bytes to 4 is the point —
/// at the 64 MB budget's entry count that is megabytes of ledger that does not
/// have to exist.
type OwnerId = u32;

/// One owner's half of the registry: its token, how many live entries were
/// inserted under it (so [`OwnerRegistry::retract`] knows when the token may go
/// away), and the head of that owner's entry chain. `entries` and `head` are
/// `usize` because this cell is *not* charged per entry and cannot become
/// ledger-relevant: the registry holds at most one cell per simultaneously open
/// repository, bounded by [`crate::settings::MAX_OPEN_REPOS_MAX`] (88), so its
/// total width is fixed at compile time by the settings bound rather than by
/// anything the cache holds. The `entries` count is a plain `usize` so no
/// saturation case exists to reason about.
#[derive(Debug)]
struct OwnerRecord {
    token: Box<str>,
    entries: usize,
    head: usize,
}

/// Token → stable id → live count and chain, with an id freelist so that opening
/// and closing repositories over a long session does not grow the arena.
///
/// Kept separate from the arena because it answers a different question: the
/// arena says what is cached, this says *for whom*, and it holds at most one
/// cell per simultaneously-open repository. Storing the token per entry instead
/// would duplicate a repository id across every one of that repository's cached
/// diffs — heap the ledger would own but no caller declares, which is exactly
/// the hole the `external_bytes` declaration in [`LruCache::insert`] exists to
/// close.
#[derive(Debug, Default)]
struct OwnerRegistry {
    records: Vec<Option<OwnerRecord>>,
    ids: HashMap<Box<str>, OwnerId>,
    free: Vec<OwnerId>,
}

impl OwnerRegistry {
    /// The id for `token`, creating its record on first sight. Two allocations
    /// for a brand-new owner (the record's token and the id map's key) and none
    /// for a repeat, which is the common case: one owner is one open repository
    /// and every cached diff in it reuses the id.
    fn id_of(&mut self, token: &str) -> OwnerId {
        if let Some(&id) = self.ids.get(token) {
            return id;
        }
        debug_assert!(
            self.arena_room(),
            "owner arena exhausted: {:?} simultaneous owners exceeds the id width",
            self.records.len()
        );
        let id = match self.free.pop() {
            Some(id) => id,
            None => self.records.len() as OwnerId,
        };
        let at = id as usize;
        let record = OwnerRecord {
            token: token.to_owned().into_boxed_str(),
            entries: 0,
            head: NIL,
        };
        // The freelist can only hand back an index below `len`, and the fresh
        // case is a push: either way the slot exists after this match.
        if at == self.records.len() {
            self.records.push(Some(record));
        } else {
            self.records[at] = Some(record);
        }
        self.ids.insert(token.to_owned().into_boxed_str(), id);
        id
    }

    /// The id already granted to `token`, without creating one — the read-only
    /// half, used by [`LruCache::release_owned`] where "this owner has nothing
    /// cached" is the ordinary answer and must not allocate a record.
    fn lookup(&self, token: &str) -> Option<OwnerId> {
        self.ids.get(token).copied()
    }

    /// Whether the next fresh id still fits the id width. Separate from the
    /// assert so the comparison itself is testable without a 4-billion-entry
    /// registry.
    fn arena_room(&self) -> bool {
        self.records.len() < OwnerId::MAX as usize
    }

    fn live_record(&mut self, id: OwnerId) -> &mut OwnerRecord {
        self.records[id as usize].as_mut().expect(
            "ids are only handed out with a live record, and only the last retract retires it",
        )
    }

    /// One entry was stored under `id`, becoming the head of its chain.
    fn claim(&mut self, id: OwnerId, slot: usize) {
        let record = self.live_record(id);
        record.entries += 1;
        record.head = slot;
    }

    /// The current head of `id`'s chain, or `None` once the record is retired.
    fn head(&self, id: OwnerId) -> Option<usize> {
        self.records[id as usize].as_ref().map(|record| record.head)
    }

    /// One entry under `id` is gone. Retires the record when it was the last,
    /// which is what keeps the registry proportional to the repositories that
    /// are open rather than to every repository the session ever touched. The
    /// chain head has already moved by then — [`LruCache::unlink_owner`] owns
    /// that pointer, this only owns the count and the retirement.
    fn retract(&mut self, id: OwnerId) {
        {
            let record = self.live_record(id);
            debug_assert!(record.entries > 0, "each slot claims and retracts once");
            record.entries -= 1;
            if record.entries > 0 {
                return;
            }
        }
        let retired = self.records[id as usize]
            .take()
            .expect("checked live above");
        self.ids.remove(&retired.token);
        self.free.push(id);
    }
}

/// The read-side sample [`LruCache::observe`] reports on, all of it true at the
/// same instant because it is taken inside the cache's own critical section.
/// Fields, not a formatted string: the caller decides what a log line looks
/// like, and this type's job is to hand over a consistent snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheReport {
    /// Reads (hits + misses) accumulated since construction.
    pub reads: u64,
    /// Reads answered from cache.
    pub hits: u64,
    /// Reads that had to compute.
    pub misses: u64,
    /// Live entries.
    pub entries: usize,
    /// Accounted bytes of those entries.
    pub used_bytes: usize,
    /// The budget they are held against.
    pub budget: usize,
}

/// Cache key for one computed diff: both sides, the whitespace strategy and the
/// context width. DESIGN.md 4.12.7 names three legs (「(oldOid, newOid, 空白
/// 策略)」); the fourth is [`CacheKey::context`], see the module docs for why
/// leaving it out answers questions wrongly rather than slowly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheKey {
    /// The left/old side of the comparison.
    pub old: Side,
    /// The right/new side of the comparison.
    pub new: Side,
    /// The whitespace strategy the hunks were computed under. Part of the key
    /// because the same pair of sides yields different hunks per strategy; a
    /// strategy-blind key would serve 「Do not ignore」 noise under an
    /// 「Ignore whitespaces」 request.
    pub whitespace: WhitespaceStrategy,
    /// Context lines the hunks were computed with, as the **effective** value
    /// actually passed to `FileDiff::compute` — never the request's `Option`.
    /// Normalizing belongs to whoever mints the key (the app layer is the only
    /// place that sees both the setting and the request), because a convention
    /// held in callers' heads expires at the first caller that forgets it.
    pub context: usize,
}

impl CacheKey {
    /// Assembles the four key legs. Kept as a plain constructor rather than a
    /// builder: four arguments, each mandatory, nothing to omit — an omitted
    /// leg would have to default, and a defaulted leg is exactly the silent
    /// wrong answer this type exists to prevent.
    pub fn new(old: Side, new: Side, whitespace: WhitespaceStrategy, context: usize) -> Self {
        Self {
            old,
            new,
            whitespace,
            context,
        }
    }

    /// Heap bytes the key itself owns behind its pointers — the two identity
    /// tokens, exactly their length, which is exactly their allocation for a
    /// `Box<[u8]>`. Callers pass this (plus the payload's own measured bytes)
    /// as the `external_bytes` argument of [`LruCache::insert`], so key and
    /// value get charged with the same honesty.
    pub fn identity_bytes(&self) -> usize {
        self.old.identity.len() + self.new.identity.len()
    }
}

impl Hash for CacheKey {
    /// Field-wise hashing matching the derived `PartialEq`: two keys are equal
    /// exactly when both sides are byte-equal including their recorded lengths,
    /// the strategy variant is the same, and the context width is the same —
    /// and that is exactly what this consumes. The strategy hashes as its
    /// discriminant because `WhitespaceStrategy` is a fieldless enum and the
    /// variant *is* the value; going through `mem::discriminant` would tie this
    /// hash to that type's internals for the same bytes. Dropping any one of
    /// these four consumes from here would not weaken the cache's *equality*
    /// (the derive still separates them) but would collide every key that
    /// differs only in that leg, which is how a cache silently stops hitting.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.old.hash(state);
        self.new.hash(state);
        (self.whitespace as u8).hash(state);
        self.context.hash(state);
    }
}

/// What an [`LruCache::insert`] did. Returned as an enum, not an eviction count
/// or a bool, because the two failure-shaped outcomes — "stored, and N old
/// entries just lost their cache" and "not stored at all, you will recompute
/// this diff on every open" — must not be collapsible by a caller who does not
/// read the value; the `#[must_use]` makes ignoring either one a compile
/// warning rather than a silent policy choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "an oversized entry is silently never cached; read which outcome happened"]
pub enum InsertReport {
    /// The entry is cached. `evicted` counts the *other* entries this insert
    /// evicted to stay within budget (a same-key replacement is re-accounted,
    /// not evicted, and is not counted). A large `evicted` is observable
    /// pressure, not an error.
    Stored { evicted: usize },
    /// The entry was **not** stored: its own byte charge exceeds the entire
    /// budget, so admitting it would evict everything and then itself. The
    /// cache state is untouched, and the caller — which must now serve the
    /// value uncached — sees the charge that was rejected.
    Rejected { entry_bytes: usize },
}

/// A size-budgeted LRU cache: least-recently-used entries are evicted until the
/// accounted total fits the budget. `K` is cloned into both the index and the
/// arena slot (the slot needs the key at eviction time to retract the index
/// entry); `V` is cloned out on every `get` because the cache hands out values,
/// not borrows — a borrow would pin the entry against the eviction the budget
/// guarantees.
///
/// The intended instantiation is `LruCache<CacheKey, FileDiffDto>`; the
/// generics exist because DESIGN.md 4.5 says 所有缓存走统一 LRU, and the
/// snapshot row of 4.12.7 (「LRU 500MB」) is a second budget over this same
/// structure, not a second cache implementation.
#[derive(Debug)]
pub struct LruCache<K, V> {
    budget: usize,
    /// Sum of the per-entry charges of all live entries. Kept incrementally —
    /// recomputing it is O(n) and it is read on every insert.
    total: usize,
    hits: u64,
    misses: u64,
    /// Reads counted for [`Self::observe`]'s period. Kept separate from
    /// `hits + misses` so that the two counters stay what their names say even
    /// if a future read path stops counting one of them.
    reads: u64,
    /// Which observation window [`Self::observe`] last reported, so calling it
    /// twice after one read cannot log twice while a window with no reads in it
    /// never invents a report.
    window_reported: u64,
    /// Token → stable id → live count, the scope half of the ledger. See the
    /// module docs for why a process-wide budget needs this.
    owners: OwnerRegistry,
    /// Key → arena slot. Owns the lookup half; amortized O(1) is the only
    /// amortized step in this module.
    index: HashMap<K, usize>,
    /// Slot storage; `None` marks a slot on the freelist, and dropping the
    /// `Some` is what actually releases the cached bytes.
    slots: Vec<Option<(K, V)>>,
    /// Recency list, LRU end at `lru`, MRU end at `mru`.
    prev: Vec<usize>,
    next: Vec<usize>,
    /// Bytes charged per slot, refunded exactly on removal.
    charged: Vec<usize>,
    /// Owner chain, per slot: which registry record the entry was stored under
    /// (`NIL_OWNER` while the slot is dead), plus the two links of that owner's
    /// own list. A second list beside the recency list is what makes
    /// [`Self::release_owned`] and the eviction path both O(1) per entry — see
    /// the module docs for why scoping cannot be done by scanning.
    owner_of: Vec<OwnerId>,
    own_prev: Vec<usize>,
    own_next: Vec<usize>,
    /// Recycled slot indices, so sustained churn does not grow `slots`.
    free: Vec<usize>,
    lru: usize,
    mru: usize,
}

/// Chain head for an owner with no live entries. Lives beside the cache rather
/// than in [`OwnerRegistry`] because the chain nodes are slot indices, which
/// only the arena can interpret.
const NIL_OWNER: OwnerId = OwnerId::MAX;

/// Log every 2^this reads. See the module docs: the period needs a basis, and a
/// power of two is the only "every N" whose N is both free to test with a bit
/// mask and free of a counter or a settings item.
const OBSERVE_PERIOD_BITS: u32 = 5;

/// Reads per observation window.
///
/// Test-only: the read path derives the same quantity by shifting
/// ([`LruCache::observe`], where a division would be a second way to compute what a
/// shift already computes exactly), so materialising it outside `cfg(test)` would be
/// dead code in the shipped binary — and the tests are precisely where spelling the
/// window out beats repeating `1 << 5` in five places.
#[cfg(test)]
const OBSERVE_PERIOD: u64 = 1 << OBSERVE_PERIOD_BITS;

impl<K: Eq + Clone + Hash, V: Clone> LruCache<K, V> {
    /// The fixed cost of caching one entry, independent of payload and of
    /// owner: the arena slot, its three side-vector cells, and its index cell.
    /// Every term is `size_of` at monomorphization — there is no entry-count
    /// cap or minimum-entry-size constant elsewhere in this module because none
    /// is derivable, and this quantity plus [`Self::owner_charge`], being always
    /// positive, is what makes the eviction loop terminate and bounds the live
    /// entry count at budget ÷ (`entry_charge` + `owner_charge`) for any
    /// concrete `K`/`V`.
    pub const fn entry_charge() -> usize {
        size_of::<Option<(K, V)>>() + 3 * size_of::<usize>() + size_of::<(K, usize)>()
    }

    /// What the owner scoping costs per entry: the slot's owner id and the two
    /// links of its owner's chain, all three of which are real per-slot array
    /// cells, so this term is exact rather than an upper bound. It is spelled
    /// separately from [`Self::entry_charge`] to keep the price of the scoping
    /// feature visible in the ledger instead of folded into an unexplained sum —
    /// the same reason the recency links are named in `entry_charge` rather than
    /// hand-waved as "bookkeeping". The registry cells are per *simultaneously
    /// open* owner, at most [`crate::settings::MAX_OPEN_REPOS_MAX`] of them, and
    /// are listed with the other bounded, deliberately unaccounted items in the
    /// module docs.
    pub const fn owner_charge() -> usize {
        2 * size_of::<usize>() + size_of::<OwnerId>()
    }

    /// A cache at the DESIGN.md 4.12.7 budget (see [`DIFF_CACHE_BUDGET_BYTES`]).
    pub fn new() -> Self {
        Self::with_budget(DIFF_CACHE_BUDGET_BYTES)
    }

    /// A cache at a chosen budget. Exists for the second LRU budget in the
    /// 4.12.7 table (snapshot 「LRU 500MB」) to reuse this structure, and so
    /// tests can exercise exact-budget boundaries without allocating 64 MB to
    /// reach one.
    pub fn with_budget(budget: usize) -> Self {
        Self {
            budget,
            total: 0,
            hits: 0,
            misses: 0,
            reads: 0,
            window_reported: 0,
            owners: OwnerRegistry::default(),
            index: HashMap::new(),
            slots: Vec::new(),
            prev: Vec::new(),
            next: Vec::new(),
            charged: Vec::new(),
            owner_of: Vec::new(),
            own_prev: Vec::new(),
            own_next: Vec::new(),
            free: Vec::new(),
            lru: NIL,
            mru: NIL,
        }
    }

    /// Number of cached entries.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// Whether nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Accounted bytes of the live entries: [`Self::entry_charge`] per entry
    /// plus the `external_bytes` each insert declared. What is deliberately
    /// *not* inside this number (hash-table growth slack, allocator metadata,
    /// the unshrunken slot-array tail) is enumerated, and bounded, in the
    /// module docs.
    pub fn total_bytes(&self) -> usize {
        self.total
    }

    /// Cumulative `get` hits since construction. The existence proof for
    /// 4.12.6's 「命中 LRU 直接返回」; survives [`Self::clear`] on purpose.
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// Cumulative `get` misses since construction; with [`Self::hits`] this is
    /// what makes the budget's value checkable from a log.
    pub fn misses(&self) -> u64 {
        self.misses
    }

    /// The one observability surface this cache offers: a consistent snapshot at
    /// most once per `2^OBSERVE_PERIOD_BITS` reads, `None` otherwise.
    ///
    /// `completed = reads >> OBSERVE_PERIOD_BITS` is a shift rather than a
    /// remainder so "did we cross a boundary" costs nothing, and comparing
    /// against the last reported window — instead of testing `reads % PERIOD`
    /// — makes the call idempotent within a window while still reporting if a
    /// future caller ever batches several reads between observations. Nothing
    /// here is reset by [`Self::clear`] or [`Self::release_owned`]: the counters
    /// are lifetime evidence, and emptying content is not erasing history.
    pub fn observe(&mut self) -> Option<CacheReport> {
        let completed = self.reads >> OBSERVE_PERIOD_BITS;
        if completed <= self.window_reported {
            return None;
        }
        self.window_reported = completed;
        Some(CacheReport {
            reads: self.reads,
            hits: self.hits,
            misses: self.misses,
            entries: self.index.len(),
            used_bytes: self.total,
            budget: self.budget,
        })
    }

    /// Returns a clone of the cached value and marks the entry most-recently-
    /// used (this is why `get` takes `&mut self`: LRU that a lookup cannot
    /// refresh is FIFO with extra steps). Counts one hit or one miss.
    pub fn get(&mut self, key: &K) -> Option<V> {
        // `copied` severs the borrow of `index` before any mutation of `self`,
        // so neither this body nor `touch` fights the borrow checker.
        match self.index.get(key).copied() {
            Some(slot) => {
                self.hits += 1;
                self.reads += 1;
                let value = self.slots[slot].as_ref().map(|(_, v)| v.clone());
                self.touch(slot);
                value
            }
            None => {
                self.misses += 1;
                self.reads += 1;
                None
            }
        }
    }

    /// Inserts, replacing any existing entry under the same key (a replacement
    /// is removed and re-accounted at the new size, and re-enters as
    /// most-recently-used), then evicts least-recently-used entries until the
    /// accounted total fits the budget.
    ///
    /// `external_bytes` is the heap this key and value own behind their
    /// pointers: the key half from [`CacheKey::identity_bytes`], the payload
    /// half as measured by whoever produced it — declared as *capacity*
    /// (`Vec::capacity` and friends), never as a `size_of` guess at the value,
    /// per the module docs. Under-declaring here is the one way to defeat the
    /// budget; the cache cannot see the heap, only its accounting.
    ///
    /// `owner` is the scope token — the repository id for the diff cache. It is
    /// **not** part of the key: two repositories holding byte-identical content
    /// genuinely do want the same answer, and sharing it is free. What the token
    /// buys is [`Self::release_owned`], and it marks *who stored this*, so a
    /// repository's close drops the entries it put there and nothing it merely
    /// re-validated for someone else.
    ///
    /// An entry whose own charge (`entry_charge` + `owner_charge` +
    /// `external_bytes`) exceeds the whole budget — including every entry at
    /// budget 0 — is rejected before the structure is touched, so nothing is
    /// evicted for an entry that cannot fit and no eviction loop can spin. See
    /// [`InsertReport`].
    pub fn insert(&mut self, key: K, value: V, external_bytes: usize, owner: &str) -> InsertReport {
        let charge = Self::entry_charge() + Self::owner_charge() + external_bytes;
        if charge > self.budget {
            return InsertReport::Rejected {
                entry_bytes: charge,
            };
        }
        // A replacement pays its old charge back before the new one is added;
        // doing it here (rather than letting the eviction loop meet the key)
        // keeps the replaced key out of the `evicted` count — it was
        // superseded, not evicted.
        if let Some(old) = self.index.get(&key).copied() {
            self.remove(old);
        }
        let owner_id = self.owners.id_of(owner);
        let slot = match self.free.pop() {
            Some(slot) => {
                self.slots[slot] = Some((key.clone(), value));
                slot
            }
            None => {
                self.slots.push(Some((key.clone(), value)));
                self.prev.push(NIL);
                self.next.push(NIL);
                self.charged.push(0);
                self.owner_of.push(NIL_OWNER);
                self.own_prev.push(NIL);
                self.own_next.push(NIL);
                self.slots.len() - 1
            }
        };
        self.charged[slot] = charge;
        self.index.insert(key, slot);
        self.link_back(slot);
        self.link_owner(slot, owner_id);
        self.total += charge;

        let mut evicted = 0;
        while self.total > self.budget {
            let victim = self.lru;
            if victim == NIL {
                // Unreachable while `total` is the sum of live charges: a
                // positive total implies a live entry implies a list head, and
                // the just-inserted entry sits at the MRU end with charge ≤
                // budget, so it can never be this victim. The `break` keeps
                // the loop unconditionally terminating even against an
                // accounting bug rather than turning one into a hang.
                break;
            }
            self.remove(victim);
            evicted += 1;
        }
        InsertReport::Stored { evicted }
    }

    /// Drops every entry this owner stored and refunds every byte they are
    /// charged for, returning how many went. Called when a repository closes or
    /// is evicted from the open set: without it, a closed repository's diffs
    /// keep occupying the one process-wide budget and the repositories still
    /// open pay for them in evictions they cannot see.
    ///
    /// An unknown token is not an error — "nothing cached under that name" is
    /// the ordinary answer, and the lookup is read-only so asking it allocates
    /// nothing. The walk is O(entries released): the owner chain is a list, not
    /// a scan of the arena, which is why each slot carries two links.
    pub fn release_owned(&mut self, owner: &str) -> usize {
        let Some(id) = self.owners.lookup(owner) else {
            return 0;
        };
        let mut released = 0;
        while let Some(slot) = self.owners.head(id) {
            if slot == NIL {
                // Same reason as the eviction loop's guard: unreachable while
                // the head mirrors a live entry, kept so that an accounting bug
                // cannot become a hang in a desktop session.
                break;
            }
            self.remove(slot);
            released += 1;
        }
        released
    }

    /// Drops every entry and refunds every byte. The counters are lifetime
    /// evidence and deliberately survive.
    pub fn clear(&mut self) {
        self.index.clear();
        self.slots.clear();
        self.prev.clear();
        self.next.clear();
        self.charged.clear();
        self.owner_of.clear();
        self.own_prev.clear();
        self.own_next.clear();
        self.free.clear();
        self.owners = OwnerRegistry::default();
        self.lru = NIL;
        self.mru = NIL;
        self.total = 0;
    }

    /// Removes slot from index, both lists, the owner count and total;
    /// recycles the slot.
    fn remove(&mut self, slot: usize) {
        self.unlink(slot);
        self.unlink_owner(slot);
        if let Some((key, _)) = self.slots[slot].take() {
            self.index.remove(&key);
        }
        if self.owner_of[slot] != NIL_OWNER {
            self.owners.retract(self.owner_of[slot]);
            self.owner_of[slot] = NIL_OWNER;
        }
        self.total -= self.charged[slot];
        self.free.push(slot);
    }

    /// Cuts slot out of the recency list, patching the ends; leaves slot's own
    /// links untouched (callers either recycle or re-link them).
    fn unlink(&mut self, slot: usize) {
        let p = self.prev[slot];
        let n = self.next[slot];
        if p == NIL {
            self.lru = n;
        } else {
            self.next[p] = n;
        }
        if n == NIL {
            self.mru = p;
        } else {
            self.prev[n] = p;
        }
    }

    /// Moves slot to the MRU end without touching payload or accounting.
    fn touch(&mut self, slot: usize) {
        if self.mru == slot {
            return;
        }
        self.unlink(slot);
        self.link_back(slot);
    }

    /// Appends slot after the current MRU end, making it the MRU.
    fn link_back(&mut self, slot: usize) {
        let tail = self.mru;
        self.prev[slot] = tail;
        self.next[slot] = NIL;
        if tail == NIL {
            self.lru = slot;
        } else {
            self.next[tail] = slot;
        }
        self.mru = slot;
    }

    /// Attaches slot to the front of `owner_id`'s chain. The order inside an
    /// owner's chain carries no meaning — release order is irrelevant, every
    /// entry of a closing repository is dropped — so "front" is chosen purely
    /// because the head is the one pointer the registry already keeps, which
    /// makes the insert two writes and the release loop O(released).
    fn link_owner(&mut self, slot: usize, owner_id: OwnerId) {
        let head = self
            .owners
            .head(owner_id)
            .expect("insert resolves the token through `id_of`, which always leaves a live record");
        self.owner_of[slot] = owner_id;
        self.own_prev[slot] = NIL;
        self.own_next[slot] = head;
        if head != NIL {
            self.own_prev[head] = slot;
        }
        self.owners.claim(owner_id, slot);
    }

    /// Cuts slot out of its owner's chain, moving the recorded head when it was
    /// the head. `own_prev` doubles as "is this slot in a chain": a slot in a
    /// chain always has a prev *or* is the head, and the head is exactly the
    /// slot whose `own_prev` is `NIL`, which is what lets one array answer both.
    fn unlink_owner(&mut self, slot: usize) {
        let owner_id = self.owner_of[slot];
        if owner_id == NIL_OWNER {
            return;
        }
        let p = self.own_prev[slot];
        let n = self.own_next[slot];
        if p == NIL {
            // `slot` was the chain head, so the registry's pointer moves with it.
            self.owners.live_record(owner_id).head = n;
        } else {
            self.own_next[p] = n;
        }
        if n != NIL {
            self.own_prev[n] = p;
        }
        self.own_prev[slot] = NIL;
        self.own_next[slot] = NIL;
    }
}

impl<K: Eq + Clone + Hash, V: Clone> Default for LruCache<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every expected byte number below is computed from
    // `LruCache::<CacheKey, Vec<u8>>::entry_charge()` plus `owner_charge()` —
    // the same two functions the implementation charges by — never a guessed
    // constant.
    type Diffish = LruCache<CacheKey, Vec<u8>>;

    /// The whole bookkeeping cost of one entry with zero external bytes. The
    /// tests budget in units of this so "a budget of exactly n entries" stays
    /// true when a slot also carries owner links.
    fn charge() -> usize {
        Diffish::entry_charge() + Diffish::owner_charge()
    }

    /// A budget of exactly `n` entries whose external bytes are zero — the
    /// smallest entry the type admits, so the entry count is exactly bounded.
    fn budget_of(n: usize) -> usize {
        n * charge()
    }

    /// Context width used by every key that has no opinion about it: the same
    /// value the compute side defaults to, so a test budget does not silently
    /// multiply entries by a context leg it never meant to vary.
    const CTX: usize = super::super::diff::DEFAULT_CONTEXT;

    /// Distinct keys walking the whole strategy enum so the strategy leg of
    /// the key is exercised by the recency tests, not only by its own test.
    fn key(tag: u8) -> CacheKey {
        CacheKey::new(
            Side::new(vec![b'o', tag], 10u64),
            Side::new(vec![b'n', tag], 20u64),
            WhitespaceStrategy::all()[usize::from(tag % 5)],
            CTX,
        )
    }

    /// The owner every test inserts under unless the test is about owners.
    const OWNER: &str = "repo-under-test";

    /// Every charge this module produces is strictly positive: the single
    /// fact the eviction loop's termination and the zero-budget semantics
    /// both rest on. Derived sizes cannot be zero (the `Option<(K, V)>` slot
    /// is at least one pointer's worth), but the assertion pins it against a
    /// future monomorphization change instead of assuming it.
    #[test]
    fn entry_charge_is_positive_and_pays_for_the_bookkeeping() {
        assert!(charge() > 0);
        assert!(charge() >= size_of::<(CacheKey, usize)>());
        assert!(charge() >= 3 * size_of::<usize>());
    }

    #[test]
    fn get_returns_clone_and_marks_entry_most_recent() {
        // Budget holds exactly a (3 external) + b (1 external). Touching `a`
        // must make `b` the eviction victim on the third insert, and `get`
        // must hand back a value equal to — but decoupled from — the one
        // inserted.
        let mut cache = Diffish::with_budget(budget_of(2) + 4);
        assert_eq!(
            cache.insert(key(0), vec![1, 2, 3], 3, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(
            cache.insert(key(1), vec![4], 1, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        let mut got = cache.get(&key(0)).expect("a is cached");
        got[0] = 9;
        assert_eq!(
            cache.get(&key(0)),
            Some(vec![1, 2, 3]),
            "get hands out clones"
        );
        assert_eq!(cache.hits(), 2);
        assert_eq!(cache.total_bytes(), budget_of(2) + 4);
        // c's charge + 1 external fits precisely once b's charge + 1 external
        // is back, so exactly one victim is needed.
        let report = cache.insert(key(2), vec![5], 1, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 1 });
        assert!(cache.get(&key(0)).is_some(), "touched entry survived");
        assert!(cache.get(&key(1)).is_none(), "untouched LRU was evicted");
    }

    #[test]
    fn eviction_follows_recency_not_arrival() {
        // The FIFO-killer: arrival order is a, b, c; a single `get(a)` makes
        // b the LRU. A FIFO implementation would evict `a` and this test
        // fails; an LRU cache evicts `b`.
        let mut cache = Diffish::with_budget(budget_of(3));
        for tag in 0..3u8 {
            assert_eq!(
                cache.insert(key(tag), Vec::new(), 0, OWNER),
                InsertReport::Stored { evicted: 0 }
            );
        }
        assert!(cache.get(&key(0)).is_some());
        let report = cache.insert(key(3), Vec::new(), 0, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 1 });
        assert!(cache.get(&key(0)).is_some(), "touched `a` survived");
        assert!(cache.get(&key(1)).is_none(), "untouched `b` was the victim");
        assert!(cache.get(&key(2)).is_some());
        assert!(cache.get(&key(3)).is_some());
    }

    #[test]
    fn eviction_can_cascade_and_reports_every_victim() {
        // Budget = 2 charges + 10 external bytes. Entries a (0 external) and
        // b (10) fill it exactly. Inserting c (10 external) overshoots; a
        // single charge-sized victim leaves the total still over (two charges
        // + 20 > two charges + 10 only after b's 10 external bytes also
        // return), so the loop must run past the first victim and the report
        // must count both.
        let mut cache = Diffish::with_budget(budget_of(2) + 10);
        assert_eq!(
            cache.insert(key(0), Vec::new(), 0, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(
            cache.insert(key(1), vec![0u8; 10], 10, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(cache.total_bytes(), budget_of(2) + 10, "filled exactly");
        let report = cache.insert(key(2), vec![0u8; 10], 10, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 2 });
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), charge() + 10);
    }

    #[test]
    fn insert_of_exactly_the_budget_succeeds() {
        // Boundary: charge == budget must be admitted (the reject test is
        // strict `>`). Reaching this at the real 64 MB budget means actually
        // holding a 64 MB payload once — the honest cost of pinning the
        // constant the design chose; `evicted: 1` then proves the full-budget
        // entry is ordinary LRU material afterwards, not a stuck permanent.
        let mut cache = Diffish::new();
        assert_eq!(cache.total_bytes(), 0);
        let payload = vec![0u8; DIFF_CACHE_BUDGET_BYTES - charge()];
        let key_big = key(0);
        let report = cache.insert(key_big, payload, DIFF_CACHE_BUDGET_BYTES - charge(), OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 0 });
        assert_eq!(cache.total_bytes(), DIFF_CACHE_BUDGET_BYTES);
        let report = cache.insert(key(1), Vec::new(), 0, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 1 });
        assert_eq!(cache.total_bytes(), charge());
    }

    #[test]
    fn fits_after_eviction_is_stored_not_rejected() {
        // The reject gate only compares the entry against the *whole* budget,
        // never against the remaining headroom: this entry does not fit what
        // is free, yet one eviction makes room, so it must be Stored — an
        // implementation rejecting on headroom would silently cache nothing
        // once the budget filled.
        let mut cache = Diffish::with_budget(budget_of(2));
        assert_eq!(
            cache.insert(key(0), vec![0u8; 3], 3, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        let report = cache.insert(key(1), vec![0u8; 3], 3, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 1 });
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), charge() + 3);
    }

    #[test]
    fn oversized_rejection_leaves_state_untouched() {
        // A one-charge budget cannot hold any entry with external bytes: the
        // reject names the exact charge that did not fit and nothing in the
        // cache moved — the caller can tell "stored" from "never cached"
        // without interrogating the cache.
        let mut cache = Diffish::with_budget(charge());
        assert_eq!(
            cache.insert(key(0), Vec::new(), 0, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        let report = cache.insert(key(1), vec![0u8; 3], 3, OWNER);
        assert_eq!(
            report,
            InsertReport::Rejected {
                entry_bytes: charge() + 3
            }
        );
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), charge());
        assert!(cache.get(&key(0)).is_some(), "pre-existing entry untouched");
        assert!(cache.get(&key(1)).is_none());
    }

    #[test]
    fn reinsert_of_same_key_reaccounts_instead_of_double_counting() {
        let mut cache = Diffish::with_budget(budget_of(3));
        assert_eq!(
            cache.insert(key(0), vec![0u8; 100], 100, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(cache.total_bytes(), charge() + 100);
        let report = cache.insert(key(0), vec![0u8; 40], 40, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 0 });
        assert_eq!(cache.len(), 1, "replacement does not add a slot");
        assert_eq!(
            cache.total_bytes(),
            charge() + 40,
            "old charge was refunded"
        );
    }

    #[test]
    fn zero_budget_stores_nothing_and_never_loops() {
        // Reaching the assertions at all *is* the termination proof: the
        // buggy implementation spins the eviction loop or panics instead of
        // returning.
        let mut cache = Diffish::with_budget(0);
        let report = cache.insert(key(0), Vec::new(), 0, OWNER);
        assert_eq!(
            report,
            InsertReport::Rejected {
                entry_bytes: charge()
            }
        );
        let report = cache.insert(key(1), vec![7], 1, OWNER);
        assert_eq!(
            report,
            InsertReport::Rejected {
                entry_bytes: charge() + 1
            }
        );
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
        assert!(cache.get(&key(0)).is_none());
        assert_eq!(cache.misses(), 1);
        assert_eq!(cache.hits(), 0);
    }

    #[test]
    fn zero_payload_entries_cannot_spin_eviction() {
        // Zero-byte values charge exactly `entry_charge` (> 0), so each
        // eviction round removes whole charge and the loop stops at budget —
        // an implementation that looped "while value bytes exceed budget"
        // would divide by zero or spin on these entries.
        let mut cache = Diffish::with_budget(budget_of(2));
        for tag in 0..5u8 {
            let report = cache.insert(key(tag), Vec::new(), 0, OWNER);
            assert!(matches!(report, InsertReport::Stored { .. }));
        }
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), budget_of(2));
        // Insert order == recency order here, so the last two arrivals live.
        assert!(cache.get(&key(4)).is_some());
        assert!(cache.get(&key(3)).is_some());
        assert!(cache.get(&key(2)).is_none());
    }

    #[test]
    fn counters_survive_clear_and_recycled_slots_stay_consistent() {
        let mut cache = Diffish::with_budget(budget_of(2));
        assert_eq!(
            cache.insert(key(0), Vec::new(), 0, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert!(cache.get(&key(0)).is_some());
        assert!(cache.get(&key(1)).is_none());
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
        // The hit/miss pair is lifetime evidence; clearing contents must not
        // launder the cache's track record.
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.misses(), 1);
        // `clear` drops the arena outright, so a re-inserted key cannot meet
        // stale slot state.
        let report = cache.insert(key(0), vec![9], 1, OWNER);
        assert_eq!(report, InsertReport::Stored { evicted: 0 });
        assert_eq!(cache.total_bytes(), charge() + 1);
        assert_eq!(cache.hits(), 1);
    }

    #[test]
    fn key_separates_strategy_recorded_length_and_context() {
        let sides = || {
            (
                Side::new("old-oid".as_bytes(), 10u64),
                Side::new("new-oid".as_bytes(), 20u64),
            )
        };
        let (old, new) = sides();
        let base = CacheKey::new(old, new, WhitespaceStrategy::DoNotIgnore, CTX);
        let (old, new) = sides();
        let other_strategy = CacheKey::new(old, new, WhitespaceStrategy::IgnoreWhitespaces, CTX);
        let (old, new) = sides();
        let other_length = CacheKey::new(
            Side::new(old.identity, 11u64),
            new,
            WhitespaceStrategy::DoNotIgnore,
            CTX,
        );
        let (old, new) = sides();
        let other_context = CacheKey::new(old, new, WhitespaceStrategy::DoNotIgnore, CTX + 1);
        let mut cache = Diffish::with_budget(budget_of(4));
        assert_eq!(
            cache.insert(base.clone(), vec![1], 1, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(cache.hits(), 0, "inserts do not count as hits");
        // Same sides, different strategy: a miss is the only safe answer —
        // serving 「Do not ignore」 hunks under 「Ignore whitespaces」 is a
        // wrong answer, not a cheap one. The context width has the identical
        // failure mode (the user widened the context in settings and the pane
        // keeps showing the narrow hunk), which is why it is a key leg at all.
        assert!(cache.get(&other_strategy).is_none());
        assert!(cache.get(&other_length).is_none());
        assert!(cache.get(&other_context).is_none());
        assert_eq!(cache.misses(), 3);
        assert!(cache.get(&base).is_some());
        assert_eq!(cache.len(), 1, "misses must not leave partial entries");
        // Two context widths are two entries, not one replacement: an entry is
        // superseded only by a key that is *equal*, so the hash leg cannot be
        // doing the separating on its own.
        assert_eq!(
            cache.insert(other_context.clone(), vec![2], 1, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&other_context), Some(vec![2]));
        assert_eq!(cache.get(&base), Some(vec![1]), "neither overwrote");
    }

    #[test]
    fn digest_named_sides_hit_on_content_and_miss_on_a_byte() {
        // The route the read path actually takes: both sides named by the
        // digest of bytes the caller is already holding. Equal content under a
        // freshly minted token must hit — that is the whole reason for digests —
        // and one changed byte must miss, because the cached hunks would be a
        // different answer.
        let content = b"fn main() {}\n".to_vec();
        let key_of = |bytes: &[u8]| {
            CacheKey::new(
                side_of(b"base content\n"),
                side_of(bytes),
                WhitespaceStrategy::DoNotIgnore,
                CTX,
            )
        };
        let mut cache = Diffish::with_budget(budget_of(3));
        let external = 2 * Digest::BYTES;
        assert_eq!(
            cache.insert(key_of(&content), vec![1], external, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(
            cache.total_bytes(),
            charge() + external,
            "a digest key charges exactly two digest widths, whatever the file size"
        );
        assert_eq!(key_of(&content).identity_bytes(), external);
        assert!(
            cache.get(&key_of(&content.to_vec())).is_some(),
            "a second read mints new allocations and still hits"
        );
        let mut edited = content.clone();
        edited[3] = b'X';
        assert!(
            cache.get(&key_of(&edited)).is_none(),
            "one byte changed: serving the old hunks would be wrong, not merely stale"
        );
        // Same content, different recorded length: the second discriminator
        // still separates, so a caller that knows a size without the bytes can
        // name the same side in two ways and get a miss rather than a guess.
        let mut by_length = key_of(&content);
        by_length.new.bytes += 1;
        assert!(cache.get(&by_length).is_none());
    }

    /// Convenience for the digest tests: the side a caller mints from content.
    fn side_of(bytes: &[u8]) -> Side {
        Side::from_digest(&super::super::digest::sha256(bytes), bytes.len() as u64)
    }

    #[test]
    fn release_owned_drops_only_its_own_repository() {
        // Two repositories share one process-wide budget. Closing one must
        // refund exactly what that repository stored — not one byte more (the
        // other's entries) and not one byte less (an orphan that keeps
        // occupying a share no live code can reach).
        let mut cache = Diffish::with_budget(budget_of(8));
        for tag in 0..3u8 {
            assert_eq!(
                cache.insert(key(tag), vec![1, 2], 2, "repo-a"),
                InsertReport::Stored { evicted: 0 }
            );
        }
        for tag in 3..6u8 {
            assert_eq!(
                cache.insert(key(tag), vec![1], 1, "repo-b"),
                InsertReport::Stored { evicted: 0 }
            );
        }
        assert_eq!(cache.len(), 6);
        assert_eq!(cache.total_bytes(), 6 * charge() + 9);
        assert_eq!(
            cache.release_owned("repo-a"),
            3,
            "one call releases every entry that repository stored"
        );
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.total_bytes(), 3 * (charge() + 1), "exact refund");
        for tag in 3..6u8 {
            assert!(cache.get(&key(tag)).is_some(), "repo-b kept its entries");
        }
        for tag in 0..3u8 {
            assert!(cache.get(&key(tag)).is_none(), "repo-a is gone");
        }
        // An unknown token is the ordinary answer, not an error, and asking it
        // changes nothing — including not allocating a registry record.
        assert_eq!(cache.release_owned("repo-c"), 0);
        assert_eq!(cache.total_bytes(), 3 * (charge() + 1));
        // Releasing the last owner empties the ledger without laundering the
        // counters' history.
        let before = cache.hits();
        assert_eq!(cache.release_owned("repo-b"), 3);
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
        assert!(before > 0, "the reads above are still on the record");
        assert_eq!(cache.hits(), before, "release is not a reset");
        // And the machinery still works afterwards: a re-opened repository
        // re-registers under the same token and recycles the freed slots.
        assert_eq!(
            cache.insert(key(0), Vec::new(), 0, "repo-a"),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(cache.get(&key(0)), Some(Vec::new()));
        assert_eq!(cache.release_owned("repo-a"), 1);
    }

    #[test]
    fn release_is_orthogonal_to_eviction_and_replacement() {
        // Entries leave by three doors — eviction, replacement, release — and
        // all three must agree about the ledger. Budget for two entries plus 20
        // external: fill with a/b, replace a (same key, no new slot), then push
        // a third entry in so the LRU is evicted while its owner is still open.
        let mut cache = Diffish::with_budget(budget_of(2) + 20);
        assert_eq!(
            cache.insert(key(0), vec![1, 2, 3], 3, "repo-a"),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(
            cache.insert(key(1), vec![4, 5], 2, "repo-a"),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(
            cache.insert(key(0), vec![7u8; 10], 10, "repo-a"),
            InsertReport::Stored { evicted: 0 },
            "a replacement is superseded, not evicted"
        );
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), budget_of(2) + 12);
        // The replacement re-entered `key(0)` as MRU, so `key(1)` is the victim;
        // evicting it must retract *that* slot's owner count, not the
        // replacement's — otherwise `release_owned` under-counts later.
        assert_eq!(
            cache.insert(key(2), vec![8u8; 10], 10, "repo-a"),
            InsertReport::Stored { evicted: 1 }
        );
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&key(1)).is_none());
        assert_eq!(cache.release_owned("repo-a"), 2, "both survivors");
        assert_eq!(cache.total_bytes(), 0);
        assert!(cache.get(&key(0)).is_none());
        assert!(cache.get(&key(2)).is_none());
    }

    #[test]
    fn eviction_of_one_owner_cannot_strand_another() {
        // The bug this guards: an eviction path that forgets to unlink a slot
        // from its owner's chain, or retracts the wrong owner, leaves a count
        // that never reaches zero — so `release_owned` for a *closed*
        // repository silently keeps entries alive for the rest of the session.
        // Interleave two owners under a two-entry budget: after eviction each
        // owner holds exactly one entry, and both releases must be reachable.
        let mut cache = Diffish::with_budget(budget_of(2));
        for (step, (tag, owner)) in [(0u8, "repo-a"), (1, "repo-b"), (2, "repo-a"), (3, "repo-b")]
            .into_iter()
            .enumerate()
        {
            // Two entries fit the budget exactly, so the first two inserts are
            // quiet and each one after that takes exactly one victim: the two
            // owners alternate through the whole arena.
            let expect = if step < 2 { 0 } else { 1 };
            assert_eq!(
                cache.insert(key(tag), Vec::new(), 0, owner),
                InsertReport::Stored { evicted: expect },
                "step {step}"
            );
        }
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), budget_of(2));
        assert_eq!(
            cache.release_owned("repo-a"),
            1,
            "the surviving entry of repo-a is reachable by token"
        );
        assert_eq!(cache.total_bytes(), charge());
        assert!(cache.get(&key(2)).is_none(), "repo-a's entry is gone");
        assert!(cache.get(&key(3)).is_some());
        assert_eq!(
            cache.release_owned("repo-b"),
            1,
            "and repo-b's is not stranded behind a stale count"
        );
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
    }

    #[test]
    fn observe_reports_once_per_window_with_a_consistent_snapshot() {
        // The period is this module's own constant, so the test walks to the
        // boundary from `OBSERVE_PERIOD` rather than a literal: changing the
        // constant moves the expectation with it, and only a deliberate change
        // to the *semantics* can break this.
        let mut cache = Diffish::with_budget(budget_of(4));
        assert_eq!(
            cache.insert(key(0), Vec::new(), 0, OWNER),
            InsertReport::Stored { evicted: 0 }
        );
        assert_eq!(cache.observe(), None, "no reads yet, nothing to say");
        for _ in 0..(OBSERVE_PERIOD - 1) {
            assert!(cache.get(&key(0)).is_some());
            assert_eq!(cache.observe(), None, "inside a window stays quiet");
        }
        assert!(cache.get(&key(0)).is_some(), "the read that closes it");
        let report = cache.observe().expect("boundary crossed");
        assert_eq!(report.reads, OBSERVE_PERIOD);
        assert_eq!(report.hits, OBSERVE_PERIOD);
        assert_eq!(report.misses, 0);
        assert_eq!(report.entries, 1);
        assert_eq!(report.used_bytes, charge());
        assert_eq!(report.budget, budget_of(4));
        assert_eq!(
            cache.observe(),
            None,
            "the same window is not reported twice"
        );
        // Misses count towards the window too, and the snapshot is what is true
        // at the moment of reporting — four separate getters could disagree
        // across an eviction that happened between them.
        for _ in 0..(OBSERVE_PERIOD - 2) {
            assert!(cache.get(&key(9)).is_none());
        }
        assert_eq!(cache.observe(), None);
        assert!(cache.get(&key(9)).is_none());
        assert!(cache.get(&key(0)).is_some());
        let second = cache.observe().expect("second window");
        assert_eq!(second.reads, 2 * OBSERVE_PERIOD);
        // One hit crossed into the second window (the read that closed it), so
        // the pair does not split evenly — and it must still sum to the reads,
        // which is the invariant a reader of the log actually relies on.
        assert_eq!(second.hits, OBSERVE_PERIOD + 1);
        assert_eq!(second.misses, OBSERVE_PERIOD - 1);
        assert_eq!(second.hits + second.misses, second.reads);
        assert_eq!(second.entries, 1);
        // Counters survive content loss, and the window bookkeeping must not
        // restart with them — a cache thrashing at the budget would otherwise
        // log on the first read after every close.
        cache.clear();
        assert!(cache.get(&key(0)).is_none());
        assert_eq!(
            cache.observe(),
            None,
            "a cleared cache does not reset the period"
        );
        for _ in 0..(OBSERVE_PERIOD - 1) {
            cache.get(&key(0));
        }
        let third = cache.observe().expect("third window");
        assert_eq!(third.reads, 3 * OBSERVE_PERIOD);
        assert_eq!(third.entries, 0);
        assert_eq!(third.used_bytes, 0);
    }

    #[test]
    fn churn_recycles_slots_and_keeps_the_ledger_exact() {
        // Long insert/get churn against an independent ground truth kept as
        // an ordered Vec of (key, external bytes) — recency at the back. At
        // every step the ledger must equal the ground truth exactly, which is
        // only possible if every removal path refunds exactly once. Also
        // exercises freelist recycling, replacement, and the unlink edges
        // (victim at list head, touched entry at both ends) on every parity.
        let mut cache = Diffish::with_budget(budget_of(4));
        let mut ground: Vec<(CacheKey, usize)> = Vec::new();
        for round in 0..64u16 {
            let tag = (round % 9) as u8;
            let external = usize::from(round % 3) * 7;
            let k = key(tag);
            let report = cache.insert(k.clone(), vec![1u8; external], external, OWNER);
            assert!(matches!(report, InsertReport::Stored { .. }));
            ground.retain(|(existing, _)| *existing != k);
            ground.push((k, external));
            if round % 4 == 1 {
                let touched = key(((round + 5) % 9) as u8);
                if cache.get(&touched).is_some() {
                    let pos = ground
                        .iter()
                        .position(|(existing, _)| *existing == touched)
                        .expect("a hit means the key is in the ground truth");
                    let entry = ground.remove(pos);
                    ground.push(entry);
                }
            }
            let mut want: usize = ground.iter().map(|(_, e)| charge() + e).sum();
            // Ground eviction: whole charges leave from the LRU (front) end,
            // exactly the semantics the cache promises, computed here from
            // the recorded externals rather than from the cache's own total.
            while want > cache.budget {
                let (_, external) = ground.remove(0);
                want -= charge() + external;
            }
            assert_eq!(cache.total_bytes(), want, "round {round}");
            assert_eq!(cache.len(), ground.len(), "round {round}");
            assert!(cache.total_bytes() <= cache.budget, "round {round}");
            for (existing, _) in &ground {
                assert!(cache.get(existing).is_some(), "round {round}");
            }
        }
    }
}
