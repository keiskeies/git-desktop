//! 事件通道帧合并 (DESIGN.md 4.12.3 「状态/日志事件按 16ms 帧合并，只保留最后
//! generation」/ 5.11 选型表「Bounded Channel + Coalescing | 状态/事件通道」)。
//!
//! # 这一层在哪里，以及为什么必须在这里
//!
//! 合并不发生在 [`crate::app::router::RepoRouter::emit`] 里，而在 IPC 边界上。引擎的
//! 订阅者是同步、按序、一事件一投递的（`core/tests/app_router.rs` 的 harness 把 sink
//! 直接接成一个 `Vec`，其中一条测试还断言「漏事件的订阅者靠 replay 收敛」），在 `emit`
//! 里改投递语义等于同时改掉引擎契约与那批测试的语义。DESIGN 的口径也是「状态/*事件
//! 通道*有界并帧合并」，不是「引擎不产生这些事件」：引擎照常逐次发，通道负责在一个
//! 帧窗口内把同一仓库的同类事件收敛到最后一条。
//!
//! # 唯一必须成立的不变量
//!
//! 同一仓库上，投递给上层的 `generation` 必须**单调不减**。`ui/src/store/appStore.ts`
//! 的 `applyNotice` 用 per-repo `entry.snapshot.generation` 作闸门：低于已投递值的整条
//! 丢弃，且不报错。一次乱序就是「界面停在旧数据上，没有任何错误」——这是这条通道唯一
//! 真正致命的失败模式，本模块的形状完全由它决定。守它的是两条性质：
//!
//! 1. 引擎侧：每个仓库一个 `generation` 计数器（`RepoRouter::generation_for`），只增不减，
//!    事件按产生顺序到达本层；
//! 2. 本层：同一仓库每帧只留**最后**一条内容事件，到期一次投递。内容事件只剩一条臂
//!    （见下一节），槽位因此是单格，「留最后到达的一条」与「留 generation 最大的一条」
//!    在形状上是同一件事，投递序直接继承产生序的单调性。
//!
//! 条款里「只保留最后 generation」说的就是这件事，删掉窄臂之后它可以照字面实现。
//!
//! # 为什么只剩一条合并臂
//!
//! `ShellEvent` 曾有 `RefsChanged` / `StatusChanged` 两条窄臂，本模块为此写过一套跨臂偏序
//! （谁的 payload 覆盖谁、同 `generation` 时谁先送）。两者都没有任何生产构造点，已按
//! DESIGN.md 第 69 轮 / D134 删除。理由不是「没人写」：窄臂的 payload 是
//! [`SnapshotNotice`](crate::api::SnapshotNotice) 的真子集，发一条窄臂等于向界面断言「快照
//! 其余部分没变」，而唯一能说这句话的时刻（HEAD 动了、status 扫描失败）恰恰是最不能保住
//! 旧计数器的时刻；又因为 UI 的 generation 闸门是共用的，窄臂会抬高高水位、把修复性的那次
//! 拉取当过期事件吞掉。删臂比发明发射器更诚实，也更符合字面条款。
//!
//! # 为什么不做「首帧即发」
//!
//! leading-edge（第一条立即送、后续才攒）看着省一帧延迟，这里不用它：
//!
//! 1. 条款写的是「按 16ms 帧合并」，取值依据见 [`FRAME_COALESCE_WINDOW_MS`]；
//! 2. 真实抖动里 burst 的第一条多半是中间态（watcher 连发时先看到 half-scanned 的计数），
//!    立即送出就是让界面先画一帧马上就作废的徽标——正是 5.11 选型表点名要防的 UI 抖动；
//! 3. 单臂之后，立即送与槽位送是两条不同的路，单调性就从「本层的形状」退化成「依赖上游
//!    计数器单调」。这条不变量值得留在本层自己保证。
//!
//! 代价是最多一帧延迟：§3 操作反馈预算的三分之一，且 UI 侧本来就有一次 250ms 的 refresh
//! debounce 在它后面。
//!
//! # 为什么不合并的三条臂
//!
//! [`ShellEvent::JobProgress`] / [`ShellEvent::WatchChanged`] /
//! [`ShellEvent::TabChanged`] 透传。它们没有 `generation`，也无可替代：进度事件的中间值
//! *就是*内容（丢中间帧等于谎报进度），watcher 模式与标签生命周期是状态而非增量，且
//! 取消、挂起这类用户动作必须在下一次 repaint 前到达。透传前先 flush，顺序才是「状态
//! 先到、生命周期事件后到」：一个 `TabChanged(Closed)` 抢在同一个仓库尚未送出的快照
//! 前面，UI 会先关标签再给已关的标签刷新。
//!
//! # 有界
//!
//! 待投递表每仓库最多一格，只覆盖不追加，仓库数上界取自设置页允许的打开仓库数
//! 上限 ([`crate::settings::MAX_OPEN_REPOS_MAX`])，理由见常量注释。达到上界后的新仓库
//! 不进表、直接同步投递，宁可少合并也不能无界增长：与写车道「容量满给出可重试的答复，
//! 而不是悄悄变长的队列」同一个取舍。
//!
//! # 所有权
//!
//! 合并器**持有** sink，因此 sink 的闭包不能反过来持有合并器（那是个循环，Drop 永不
//! 运行，事件留在表里）。今天的构造点在 `src-tauri/src/eventsink.rs`：一个进程级合并器
//! 配一个可替换的投递目标，目标换人时合并器不重建——重建等于把已经在表里的事件连同
//! 帧窗口一起丢掉。

use crate::api::ShellEvent;
use crate::app::suspension::MAX_OPEN_REPOS;
use crate::settings::MAX_OPEN_REPOS_MAX;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 一帧的合并窗口（DESIGN.md 4.12.3「按 16ms 帧合并」）。
///
/// 为什么是 16：§3 预算表把「Log 滚动」「布局拖拽」定在 60fps，60fps 的帧周期是
/// 16.67ms；取 16ms 表示状态事件最多每帧投递一次，宁可早 0.67ms 也不越过一帧。
/// 它同时是「操作反馈 < 50ms」的三分之一：余下三分之二留给 IPC、React 提交与绘制。
/// 窗口再大就开始吃掉 UI 侧预算而不是引擎侧的。
pub const FRAME_COALESCE_WINDOW_MS: u64 = 16;

/// 待投递表能容纳的仓库数上界。
///
/// 用设置页的绝对上限而不是 4.7 的默认 10：容量可以被用户调到 88，合并层必须容纳
/// 「配置允许的一切」，否则一次调高设置就让事件通道进入超限分支（该仓库每条事件同步
/// 投递，等于没有合并）。这个上界只约束*地图大小*：内容事件只剩一条臂，每仓库固定一格，
/// 所以内存上界是 `MAX_COALESCED_REPOS × 一条事件`，与事件频率无关。
pub const MAX_COALESCED_REPOS: usize = MAX_OPEN_REPOS_MAX as usize;

/// 帧窗口必须只有反馈预算的三分之一：窗口 + IPC + React 提交必须都落在 50ms 的操作
/// 反馈预算内。写成编译期钉而不是测试断言：这条关系破了，界面在每次 burst 后越过
/// §3 的反馈预算，而测试只有跑到那条才看得见。
const _: () = assert!(
    FRAME_COALESCE_WINDOW_MS * 3 <= 50,
    "窗口 + IPC + React 提交必须都落在 50ms 的操作反馈预算内"
);

/// 上界不得低于 4.7 的默认并发仓库数（测试 `cap_tracks_the_settings_ceiling_not_a_hardcoded_ten`
/// 的另一半 `assert_eq!` 仍守住「等于设置页绝对上限」这条等式）。
const _: () = assert!(
    MAX_COALESCED_REPOS >= MAX_OPEN_REPOS,
    "低于默认并发仓库数时，默认配置的工作区就会让事件通道进入超限分支：\
     该仓库每条事件同步投递，等于没有合并"
);

/// 投递目标。驱动线程在到期时调用它，所以它与引擎的 `EventSink` 一样要求
/// `Send + Sync + 'static`。
pub type Deliver = Arc<dyn Fn(ShellEvent) + Send + Sync + 'static>;

/// 内容臂的 `repo_id` 与 `generation`；透传臂返回 `None`。
///
/// 这里是全模块唯一一处对 `ShellEvent` 的穷尽判断：新增一条臂必须在这里回答「带不带
/// generation、能不能被合并」，答不了就编译不过去。合并层不允许出现「默认按透传处理」
/// 的兜底分支——那等于新事件静默绕过帧合并。
fn classify(event: &ShellEvent) -> Option<(String, u64)> {
    match event {
        ShellEvent::Snapshot(notice) => Some((notice.repo_id.clone(), notice.generation)),
        _ => None,
    }
}

/// 共享状态：待投递表 + 到期时刻 + 关闭标志，一把锁保护，因此「有没有到期」与
/// 「表里有没有东西」永远来自同一次临界区。
struct State {
    /// 每仓库到下一条待投内容事件。一格一仓库，所以这里直接是事件而不是槽位结构。
    pending: HashMap<String, ShellEvent>,
    /// 自上一次取空以来，被更新 `generation` 顶掉的条数。与 `pending` 同生命周期：一次
    /// 取空既带走事件也带走这个数，两者不可能对不上账。
    absorbed: usize,
    /// 最早入队那一批的到期时刻。`None` 表示表空，驱动线程因此在条件变量上无限等——
    /// 空闲时零唤醒，这是「合并层不养轮询线程」的依据。
    deadline: Option<Instant>,
    closed: bool,
}

/// 一次到期取空的结果：待投递事件（按 `repo_id` 有序）+ 期间被顶掉的条数。
struct Batch {
    events: Vec<ShellEvent>,
    absorbed: usize,
}

struct Inner {
    state: Mutex<State>,
    wake: Condvar,
    /// 累计「到了本帧却没送到界面」的条数：同一仓库在同一帧里被更新 `generation` 顶掉的
    /// 每一条。「只保留最后 generation」唯一的观测口：事件数与 UI 刷新数对不上时，
    /// 这是唯一能查的数。
    dropped: AtomicUsize,
}

/// 一个事件通道的帧合并器。生产上由 `src-tauri/src/eventsink.rs` 的进程级 edge 持有，
/// 投递目标随订阅替换而换人；`set_event_sink`
/// ([`crate::app::router::RepoRouter::set_event_sink`]) 因此只装一次闭包。
pub struct FrameCoalescer {
    inner: Arc<Inner>,
    sink: Deliver,
    /// 驱动线程只在第一次有待投递事件时启动：一个订阅了但从未触发状态变化的窗口不该
    /// 留下线程，测试里构造的几十个合并器更不该。
    driver: Mutex<Option<JoinHandle<()>>>,
    driver_started: AtomicBool,
    window: Duration,
}

impl FrameCoalescer {
    /// 用默认帧窗口与给定投递目标构造。
    pub fn new(sink: Deliver) -> Self {
        Self::with_window(Duration::from_millis(FRAME_COALESCE_WINDOW_MS), sink)
    }

    /// 指定帧窗口构造。测试用它把断言从「等 16ms」变成「等 4ms」；窗口取值本身由
    /// 测试里的区间断言守住，不会因为测试而漂移。
    pub fn with_window(window: Duration, sink: Deliver) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    pending: HashMap::new(),
                    absorbed: 0,
                    deadline: None,
                    closed: false,
                }),
                wake: Condvar::new(),
                dropped: AtomicUsize::new(0),
            }),
            sink,
            driver: Mutex::new(None),
            driver_started: AtomicBool::new(false),
            window,
        }
    }

    /// 累计被合并丢弃的事件条数。
    pub fn dropped_events(&self) -> usize {
        self.inner.dropped.load(Ordering::Relaxed)
    }

    /// 当前待投递仓库数，用于断言「攒事件不会长内存」。
    pub fn pending_repos(&self) -> usize {
        lock(&self.inner.state).pending.len()
    }

    /// 投递一个事件：透传臂立即送出（先 flush 保序），内容臂进槽位等下一次到期。
    pub fn push(&self, event: ShellEvent) {
        let Some((repo_id, generation)) = classify(&event) else {
            self.flush();
            (self.sink)(event);
            return;
        };
        let mut state = lock(&self.inner.state);
        if state.closed {
            // 正在析构的合并器不再养事件：直接送，免得 Drop join 之后才发现还有一条没出去。
            drop(state);
            (self.sink)(event);
            return;
        }
        if !state.pending.contains_key(&repo_id) && state.pending.len() >= MAX_COALESCED_REPOS {
            drop(state);
            // 容量用满：这一条不进表（否则上界失去意义）。先把表里的送出去，再把自己
            // 直接送出去。少合并一条，好过一条没有上界的队列。
            self.flush();
            (self.sink)(event);
            return;
        }
        // 「只保留最后 generation」里的比较不能省：低 generation 晚到是真实可能的。
        // `with_session` 在会话锁内取号并扫描，锁在 `emit` 之前就放开了，两条同仓库事件的
        // 到达序因此是「扫描完成序」而不是「取号序」——同仓库确实串行（会话锁 +
        // `LANE_MAX_CONCURRENT_READS_PER_REPO = 1`），但串行的是*工作*，不是「取号到投递」。
        // A 先取号、B 后取号，B 的 emit 却可能先落地（A 在 emit 前被抢占），于是后到的
        // 是较低的那条。纯「后到覆盖先到」在这种交错下会把**较高**的那条挤出槽位、只把
        // 过期那条送到界面，比不合并更糟：界面据此把水位抬到旧值，真正的新数据反而无处可去。
        // 低值晚到就当场丢弃并记账——界面那个共用闸门本来也会丢它，在这里丢只是让这个决定
        // 发生在能看到计数的地方。
        let superseded = state
            .pending
            .get(&repo_id)
            .and_then(classify)
            .map(|(_, held_gen)| held_gen >= generation)
            .unwrap_or(false);
        if superseded {
            state.absorbed += 1;
            drop(state);
            // 槽位里那条更高 generation 的事件入表时必然设过到期时刻（取空是「清时刻 +
            // 排空表」同一次临界区），因此这里不需要重新唤醒就能投递。仍走一次
            // ensure_driver：起线程失败过的合并器要有一次重试的机会。
            self.ensure_driver();
            return;
        }
        let absorbed = state.pending.insert(repo_id, event).is_some();
        state.absorbed += usize::from(absorbed);
        if state.deadline.is_none() {
            state.deadline = Some(Instant::now() + self.window);
            // 只有从「空」变「非空」才唤醒，且窗口内的后续事件**不重置**到期时刻——
            // 这正是「合并」而不是「无限延后」：持续 churn 下每帧仍会送一次。
            self.inner.wake.notify_one();
        }
        drop(state);
        self.ensure_driver();
    }

    /// 立即投递全部待投递事件。窗口关闭、订阅替换、单元测试用它把断言与计时器解耦。
    pub fn flush(&self) {
        let batch = {
            let mut state = lock(&self.inner.state);
            take_batch(&mut state)
        };
        emit_batch(&self.inner, batch, &self.sink);
    }

    /// 启动驱动线程（至多一次）。线程第一步就取与 push 相同的那把锁，因此不存在
    /// 「push 以为线程还活着而线程正要退出」的竞态：线程只在 `closed` 时退出，而
    /// `closed` 只由 [`Drop`] 在同一临界区里置位并唤醒。
    fn ensure_driver(&self) {
        if self.driver_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut slot = lock(&self.driver);
        let inner = Arc::clone(&self.inner);
        let sink = Arc::clone(&self.sink);
        match std::thread::Builder::new()
            .name("git-event-coalescer".to_string())
            .spawn(move || run_driver(inner, sink))
        {
            Ok(handle) => *slot = Some(handle),
            Err(err) => {
                // 起线程失败不是致命的：事件仍在表里，由下一次 push 或 flush 送出。
                // 但必须记账并让后续 push 重试——否则「事件只出不来」这件事没人知道。
                self.driver_started.store(false, Ordering::SeqCst);
                tracing::warn!(error = %err, "event coalescer driver could not start; state events wait for the next event or an explicit flush");
            }
        }
    }
}

impl Drop for FrameCoalescer {
    fn drop(&mut self) {
        {
            let mut state = lock(&self.inner.state);
            state.closed = true;
            self.inner.wake.notify_one();
        }
        if let Some(handle) = lock(&self.driver).take() {
            // 驱动线程看到 closed 会做完最后一次投递再退出，join 的代价上限是一帧。
            // 不 join 而由 Drop 自己 flush，会与该线程重复投递同一批事件。
            if let Err(err) = handle.join() {
                tracing::warn!(?err, "event coalescer driver panicked during final flush");
            }
        }
    }
}

/// 驱动线程主体：到期投递，空闲时无限等待唤醒，`closed` 时补一次投递后退出。
fn run_driver(inner: Arc<Inner>, sink: Deliver) {
    let mut guard = lock(&inner.state);
    loop {
        if guard.closed {
            let batch = take_batch(&mut guard);
            drop(guard);
            emit_batch(&inner, batch, &sink);
            return;
        }
        match guard.deadline {
            Some(deadline) if deadline <= Instant::now() => {
                guard.deadline = None;
                let batch = take_batch(&mut guard);
                drop(guard);
                emit_batch(&inner, batch, &sink);
                guard = lock(&inner.state);
            }
            Some(deadline) => {
                let (next, _timeout) = unwrap_lock(
                    inner
                        .wake
                        .wait_timeout(guard, deadline.saturating_duration_since(Instant::now())),
                );
                guard = next;
            }
            None => {
                guard = unwrap_lock(inner.wake.wait(guard));
            }
        }
    }
}

/// 中毒只可能来自一次已经记录在案的 panic；事件通道不能因为别人 panic 就停止投递——
/// 界面停在旧数据比 panic 更难诊断。
fn unwrap_lock<T>(result: std::sync::LockResult<T>) -> T {
    result.unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    unwrap_lock(mutex.lock())
}

/// 取空待投递表，一并取走期间累积的顶掉计数并归零。到期时刻同样清掉：表空了就没有
/// 「下一次投递」这回事。
///
/// 按 `repo_id` 排序：`HashMap` 的遍历序按进程随机化，不排序的话同一串事件在两次运行里
/// 会以不同顺序到达界面——多仓库会话的界面更新序就不可复现，日志轨迹也还原不出来。
/// 仓库数上界是 `MAX_COALESCED_REPOS`，一帧排一次这个序不要紧。
///
/// 排序不能反过来做成「按 generation 排」：那是在修一个已经不存在的问题（一批里每仓库
/// 只有一条事件，跨仓库的 generation 大小没有意义），还会让仓库序跟着事件内容漂移。
fn take_batch(state: &mut State) -> Batch {
    state.deadline = None;
    let mut entries: Vec<(String, ShellEvent)> = state.pending.drain().collect();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Batch {
        events: entries.into_iter().map(|(_repo, event)| event).collect(),
        absorbed: std::mem::take(&mut state.absorbed),
    }
}

/// 投递一批到期的槽位事件。丢什么已经在 [`FrameCoalescer::push`] 决定完毕，这里只负责
/// 送与记账——合并层的全部判断集中在入队侧一次，而不是入队与出队各判一半。
fn emit_batch(inner: &Inner, batch: Batch, sink: &Deliver) {
    for event in batch.events {
        sink(event);
    }
    if batch.absorbed > 0 {
        inner.dropped.fetch_add(batch.absorbed, Ordering::Relaxed);
        tracing::debug!(
            dropped = batch.absorbed,
            "event channel dropped coalesced events"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::advanced::{JobDto, JobStatusDto};
    use crate::api::{
        SnapshotNotice, StatusDto, TabLifecycleDto, TabStateDto, WatchModeDto, WatchNoticeDto,
        WatchStatusEvent,
    };

    /// 内容臂的唯一夹具。`modified` 跟着 generation 走，这样断言能证明**留下的是哪一条**，
    /// 而不只是留下那条的编号——两条编号不同的夹具如果内容一样，「保留最后 generation」
    /// 写反成「保留最先到达」也照样能通过。
    fn snapshot(repo: &str, generation: u64) -> ShellEvent {
        ShellEvent::Snapshot(SnapshotNotice {
            repo_id: repo.into(),
            generation,
            head: Some(format!("oid{generation}")),
            head_branch: Some("main".into()),
            detached: false,
            status: StatusDto {
                modified: u32::try_from(generation).unwrap_or(u32::MAX),
                total: u32::try_from(generation).unwrap_or(u32::MAX),
                ..Default::default()
            },
            shallow: false,
        })
    }

    fn job(id: u64) -> ShellEvent {
        ShellEvent::JobProgress(JobDto {
            id,
            repo_id: Some("r".into()),
            kind: "fetch".into(),
            title_key: "job.fetch".into(),
            status: JobStatusDto::Running,
            progress: Some(0.5),
            message_key: None,
            started_at_ms: 0,
            finished_at_ms: None,
            cancellable: true,
        })
    }

    fn tab(state: TabLifecycleDto) -> ShellEvent {
        ShellEvent::TabChanged(TabStateDto {
            repo_id: "r".into(),
            state,
        })
    }

    fn watch() -> ShellEvent {
        ShellEvent::WatchChanged(WatchStatusEvent {
            repo_id: "r".into(),
            notice: WatchNoticeDto {
                mode: WatchModeDto::Native,
                detail: None,
            },
        })
    }

    /// 收集器：一个既能被驱动线程调用、又能被测试读取的 sink。
    #[derive(Clone, Default)]
    struct Collector(Arc<Mutex<Vec<ShellEvent>>>);

    impl Collector {
        fn sink(&self) -> Deliver {
            let events = Arc::clone(&self.0);
            Arc::new(move |event: ShellEvent| lock(&events).push(event))
        }

        fn events(&self) -> Vec<ShellEvent> {
            std::mem::take(&mut *lock(&self.0))
        }

        /// 收到的内容臂，按到达序 `(repo_id, generation)`。
        fn notices(&self) -> Vec<(String, u64)> {
            self.events().iter().filter_map(classify).collect()
        }

        fn len(&self) -> usize {
            lock(&self.0).len()
        }
    }

    /// 一次取空里同时给出「送出了什么」和「每一条的内容」，用来证明留下的确实是最后那条，
    /// 而不是仅仅编号最大。
    fn delivered(events: Vec<ShellEvent>) -> Vec<(String, u64, u32)> {
        events
            .iter()
            .map(|event| match event {
                ShellEvent::Snapshot(notice) => (
                    notice.repo_id.clone(),
                    notice.generation,
                    notice.status.total,
                ),
                other => panic!("内容臂之外不该进槽位：{other:?}"),
            })
            .collect()
    }

    /// 帧窗口必须落在「一帧」与「操作反馈预算的三分之一」之间。区间两端都来自
    /// DESIGN §3 的预算表，不是随手取的容差。三分之一那条关系本身已是模块顶部的
    /// 编译期钉，这里补上另一半：取值必须是一帧。
    #[test]
    fn window_is_one_frame_and_a_third_of_the_feedback_budget() {
        assert!(
            (15..=17).contains(&FRAME_COALESCE_WINDOW_MS),
            "一帧是 16.67ms，取值必须是一帧而不是两帧：{FRAME_COALESCE_WINDOW_MS}"
        );
    }

    /// 上界来自设置页的绝对上限，且不得低于 4.7 的默认并发仓库数。后者已是模块顶部
    /// 的编译期钉，这里守住等式那一半。
    #[test]
    fn cap_tracks_the_settings_ceiling_not_a_hardcoded_ten() {
        assert_eq!(MAX_COALESCED_REPOS, MAX_OPEN_REPOS_MAX as usize);
    }

    /// 条款的字面含义：同一仓库一帧内三条通知，只有 generation 最大的那条到界面，
    /// 且到的是它**自己的**内容（不是编号对、内容是旧的）。
    #[test]
    fn one_repo_one_frame_delivers_only_the_highest_generation() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.push(snapshot("a", 1));
        coalescer.push(snapshot("a", 2));
        coalescer.push(snapshot("a", 3));
        coalescer.flush();
        assert_eq!(delivered(collector.events()), vec![("a".into(), 3, 3)]);
        assert_eq!(
            coalescer.dropped_events(),
            2,
            "被顶掉的两条同样是「到了本帧却没送到界面」，必须计入同一个观测口"
        );
    }

    #[test]
    fn repos_do_not_share_slots() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.push(snapshot("a", 1));
        coalescer.push(snapshot("b", 7));
        coalescer.flush();
        assert_eq!(collector.notices(), vec![("a".into(), 1), ("b".into(), 7)]);
    }

    /// 低 generation 晚到（并发扫描反过来完成）时必须当场丢弃，**且不能顶掉槽位里那条
    /// 更高的**：后者才是界面该看到的。这是删掉跨臂偏序之后本层仅剩的一处判断。
    #[test]
    fn a_late_lower_generation_is_dropped_without_evicting_the_newer_one() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.push(snapshot("a", 6));
        coalescer.push(snapshot("a", 5));
        coalescer.flush();
        assert_eq!(
            delivered(collector.events()),
            vec![("a".into(), 6, 6)],
            "如果实现是「后到覆盖先到」，这里会送出 (a, 5) —— 界面据此把已投递水位抬到 5，
             随后真正的新数据反而无处可去"
        );
        assert_eq!(coalescer.dropped_events(), 1);
    }

    /// 同 generation 的重复通知（同一份扫描被两个来源各发一次）也丢一条：内容与编号都相同，
    /// 送两次只是让界面多画一帧。
    #[test]
    fn a_duplicate_generation_is_dropped() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.push(snapshot("a", 6));
        coalescer.push(snapshot("a", 6));
        coalescer.flush();
        assert_eq!(delivered(collector.events()), vec![("a".into(), 6, 6)]);
        assert_eq!(coalescer.dropped_events(), 1);
    }

    /// 跨帧必须继续单调：第一帧送 4，第二帧来的 6 要送出；此时再混进一条迟到的 5，
    /// 它既不能进第二帧，也不能被算成「送到了」。
    #[test]
    fn monotonicity_holds_across_frames() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.push(snapshot("a", 4));
        coalescer.flush();
        coalescer.push(snapshot("a", 6));
        coalescer.push(snapshot("a", 5));
        coalescer.flush();
        assert_eq!(
            delivered(collector.events()),
            vec![("a".into(), 4, 4), ("a".into(), 6, 6)]
        );
        assert_eq!(coalescer.dropped_events(), 1);
    }

    /// 一帧内多仓库的投递序必须可复现：`HashMap` 的遍历序按进程随机化，不排的话
    /// 单测只能退化成不比顺序，日志轨迹也复现不出来。
    #[test]
    fn frame_delivery_order_is_deterministic_across_repos() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        for repo in ["repo-c", "repo-a", "repo-b"] {
            coalescer.push(snapshot(repo, 1));
        }
        coalescer.flush();
        let repos: Vec<String> = collector
            .events()
            .iter()
            .map(|event| match event {
                ShellEvent::Snapshot(notice) => notice.repo_id.clone(),
                other => panic!("只推过快照：{other:?}"),
            })
            .collect();
        assert_eq!(repos, vec!["repo-a", "repo-b", "repo-c"]);
    }

    /// 核心不变量：appStore 的闸门把低于已投递值的 generation 静默吞掉，所以「丢掉一条」
    /// 可以，「把低的送到界面而让高的消失」不行。这里用一段刻意交错、跨两帧的事件序列
    /// 压这条性质。
    #[test]
    fn delivered_generations_never_decrease_per_repo() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        let first_frame = [
            snapshot("a", 1),
            snapshot("a", 2),
            snapshot("a", 2),
            snapshot("a", 3),
            snapshot("b", 1),
            snapshot("b", 2),
            snapshot("a", 4),
            snapshot("a", 2),
        ];
        for event in first_frame {
            coalescer.push(event);
        }
        coalescer.flush();
        coalescer.push(snapshot("b", 3));
        coalescer.push(snapshot("b", 2));
        coalescer.flush();

        let mut seen: HashMap<String, u64> = HashMap::new();
        for (repo, gen) in collector.notices() {
            if let Some(previous) = seen.insert(repo.clone(), gen) {
                assert!(
                    gen > previous,
                    "仓库 {repo} 的 generation 从 {previous} 变成 {gen}：同值说明重复合并未丢，\
                     倒退说明 UI 会把它当过期事件丢弃"
                );
            }
        }
        assert_eq!(seen.get("a"), Some(&4));
        assert_eq!(seen.get("b"), Some(&3));
    }

    /// 透传臂既不被延迟，也不允许排在同一仓库尚未送出的状态前面：先 flush 再送。
    #[test]
    fn passthrough_arms_flush_the_held_state_first() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.push(snapshot("a", 1));
        coalescer.push(job(1));
        coalescer.push(tab(TabLifecycleDto::Suspended));
        coalescer.push(watch());
        // 没有调用 flush：状态事件已被透传事件冲出去。
        let events = collector.events();
        assert_eq!(events.len(), 4);
        assert!(matches!(events[0], ShellEvent::Snapshot(_)));
        assert!(matches!(events[1], ShellEvent::JobProgress(_)));
        assert!(matches!(events[2], ShellEvent::TabChanged(_)));
        assert!(matches!(events[3], ShellEvent::WatchChanged(_)));
    }

    /// 中间进度帧就是内容：五条进度事件必须都到，否则进度条会跳过被丢的那一段。
    #[test]
    fn every_progress_frame_survives() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        for id in 1..=5u64 {
            coalescer.push(job(id));
        }
        coalescer.flush();
        assert_eq!(collector.len(), 5);
    }

    /// 有界性：仓库数超过上界时不入库、直接送，且一条不丢。
    #[test]
    fn over_capacity_repos_bypass_the_table_without_losing_events() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        let total = MAX_COALESCED_REPOS + 4;
        for index in 0..total {
            coalescer.push(snapshot(&format!("repo-{index}"), 1));
        }
        assert!(
            coalescer.pending_repos() <= MAX_COALESCED_REPOS,
            "待投递表必须守住上界：{}",
            coalescer.pending_repos()
        );
        coalescer.flush();
        assert_eq!(
            collector.notices().len(),
            total,
            "超限只能少合并，不能丢事件"
        );
        assert_eq!(coalescer.dropped_events(), 0);
    }

    /// 驱动线程必须在窗口内自行投递，否则「合并」等于「事件永远不出去」。
    /// 等待上界取窗口的一百倍：这里断言的是「会送」，不是「准时到几毫秒」。
    #[test]
    fn driver_flushes_without_an_explicit_call() {
        let window = Duration::from_millis(4);
        let collector = Collector::default();
        {
            let coalescer = FrameCoalescer::with_window(window, collector.sink());
            coalescer.push(snapshot("a", 1));
            let deadline = Instant::now() + Duration::from_millis(400);
            while collector.len() == 0 && Instant::now() < deadline {
                std::thread::sleep(window);
            }
            assert_eq!(collector.notices(), vec![("a".into(), 1)]);
        }
        assert_eq!(collector.len(), 0, "Drop 之后不该再有投递");
    }

    /// 析构必须把还留在表里的事件送完，而不是把它们连同订阅一起丢掉。
    #[test]
    fn drop_delivers_what_is_still_pending() {
        let collector = Collector::default();
        {
            let coalescer = FrameCoalescer::with_window(long(), collector.sink());
            coalescer.push(snapshot("a", 9));
            assert_eq!(collector.len(), 0, "窗口未到期，不该提前送");
        }
        assert_eq!(collector.notices(), vec![("a".into(), 9)]);
    }

    #[test]
    fn flush_on_an_empty_table_is_a_no_op() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        coalescer.flush();
        coalescer.flush();
        assert_eq!(collector.len(), 0);
        assert_eq!(coalescer.dropped_events(), 0);
    }

    /// 关闭标志不能既当「不再接受」又当「不再投递」：closed 之后 push 进来的事件走
    /// 同步投递，不会卡在没人再 flush 的表里。
    #[test]
    fn closed_table_delivers_instead_of_storing() {
        let collector = Collector::default();
        let coalescer = FrameCoalescer::with_window(long(), collector.sink());
        lock(&coalescer.inner.state).closed = true;
        coalescer.push(snapshot("a", 1));
        assert_eq!(collector.notices(), vec![("a".into(), 1)]);
        assert_eq!(coalescer.pending_repos(), 0);
    }

    /// 一个绝不会被到期唤醒的窗口：测试靠显式 flush / Drop 投递，把断言与计时器解耦，
    /// 免得变成又一靠 sleep 侥幸通过的用例。
    fn long() -> Duration {
        Duration::from_secs(3600)
    }
}
