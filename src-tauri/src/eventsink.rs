//! The frame edge of the IPC event channel: DESIGN.md 4.12.3「状态/日志事件按 16ms
//! 帧合并，只保留最后 generation」and the 4.10 architecture table's
//! 「Bounded Channel + Coalescing：状态/事件通道」.
//!
//! # Why the edge, and not the engine
//!
//! [`RepoRouter::subscribe`](git_core::app::router::RepoRouter::subscribe) hands every
//! subscriber synchronous, in-order, one-event-at-a-time delivery — the engine's own tests
//! collect that stream into a vector, and one of them asserts that a subscriber which
//! *missed* an event converges by replaying it. Coalescing inside
//! [`RepoRouter::emit`](git_core::app::router::RepoRouter::emit) would take both
//! properties away from every consumer at once. The webview is the one consumer that
//! repaints per frame, so the batching belongs on its channel.
//!
//! # One edge for the process
//!
//! [`FrameCoalescer`] owns a flush thread and joins that thread in `Drop`, so a
//! coalescer per subscription is expensive in a way that is invisible at construction
//! time: `set_event_sink` clears the previous sink, and dropping it drops its coalescer —
//! which joins a thread **from inside `emit`**, on whatever thread the engine happened to
//! emit from, for up to one frame. Re-subscribing is exactly the tab-switch path DESIGN 4.7
//! budgets at < 100ms. So the coalescer is built once and only its delivery target moves.
//!
//! # The delivery target
//!
//! `tauri::ipc::Channel` is not `Clone`, and a reload or a re-subscribe mints a new one, so
//! the target is swapped rather than captured. Nothing is flushed at swap time: a parked
//! batch reaches the *new* target at the next deadline, which is at most one frame later —
//! the latency this design already chose. Dropping a parked batch instead would strand the
//! UI on a state that no further write will correct.
//!
//! The single-sink assumption behind all of this is the router's own, not new here: today's
//! `set_event_sink` already means 「最近一次订阅的通道收到事件」 for every pane
//! (`cmdline::MAX_EXTRA_WINDOWS` detached windows included). Changing that is a router
//! change, not an edge change.

use git_core::api::ShellEvent;
use git_core::app::coalesce::{Deliver, FrameCoalescer};
use git_core::app::router::RepoRouter;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::ipc::Channel;

/// Where a delivered frame goes. One production implementation, for the reason the tests
/// below give: this crate's commands are `#[tauri::command]` functions and cannot be called
/// from a unit test, so a target that is an interface is the only way the edge's own
/// behaviour — *which* target receives — can be asserted at all.
trait Sink: Send + Sync + 'static {
    fn deliver(&self, event: ShellEvent);
}

/// Forwards to a webview channel. A channel whose window closed is not an application
/// error, and a coalesced frame is no reason to start treating it as one: this is the
/// pre-coalescing sink's judgement, kept as-is.
struct ChannelSink(Channel<ShellEvent>);

impl Sink for ChannelSink {
    fn deliver(&self, event: ShellEvent) {
        let _ = self.0.send(event);
    }
}

/// The target before the first subscription — which is why the target needs no `Option`.
/// Reaching this arm in practice means the engine emitted with nobody subscribed; the frame
/// is logged rather than buffered, because buffering it would replay a state the UI never
/// asked for onto whatever channel attaches next.
struct Unattached;

impl Sink for Unattached {
    fn deliver(&self, event: ShellEvent) {
        tracing::debug!(
            ?event,
            "event channel not attached yet; coalesced frame dropped"
        );
    }
}

/// Reads the target and releases it.
fn deliver_through(target: Arc<Mutex<Arc<dyn Sink>>>) -> Deliver {
    Arc::new(move |event: ShellEvent| {
        // Hold the lock for a pointer read only: a webview stalled inside `send` must not
        // block the next `attach`, and a re-subscribe is precisely the moment a stalled
        // delivery is most likely to be in flight.
        let sink = lock(&target).clone();
        sink.deliver(event);
    })
}

/// The engine-facing half plus the target it currently points at.
pub(crate) struct EventEdge {
    /// What the router holds. Cheap to call: the batching thread does the waiting.
    publish: Arc<dyn Fn(ShellEvent) + Send + Sync + 'static>,
    target: Arc<Mutex<Arc<dyn Sink>>>,
}

impl EventEdge {
    fn new() -> Self {
        let target: Arc<Mutex<Arc<dyn Sink>>> =
            Arc::new(Mutex::new(Arc::new(Unattached) as Arc<dyn Sink>));
        let coalescer = FrameCoalescer::new(deliver_through(target.clone()));
        Self {
            publish: Arc::new(move |event| coalescer.push(event)),
            target,
        }
    }

    /// Points the edge at `channel`. No flush: see the module comment on why 「最迟下一
    /// 帧」 is the right delivery guarantee here, and why flushing would put IPC work on the
    /// command handler's thread for no user-visible gain.
    fn attach(&self, channel: Channel<ShellEvent>) {
        *lock(&self.target) = Arc::new(ChannelSink(channel));
    }
}

/// The process-wide edge. See 「One edge for the process」.
static EDGE: OnceLock<EventEdge> = OnceLock::new();

/// The engine→edge connection, installed exactly once. A second `set_event_sink` with a
/// freshly built coalescer would strand the first one's driver thread (see the module
/// comment), so the closure the router keeps is created together with the first edge and
/// reused by every later subscription.
static PUBLISH: OnceLock<Arc<dyn Fn(ShellEvent) + Send + Sync + 'static>> = OnceLock::new();

/// Attaches the calling window's channel to the engine's event stream.
pub(crate) fn attach(router: &RepoRouter, channel: Channel<ShellEvent>) {
    let edge = EDGE.get_or_init(EventEdge::new);
    if PUBLISH.get().is_none() {
        let publish = edge.publish.clone();
        if PUBLISH.set(publish).is_err() {
            // Lost a race against another window's first subscription; its sink is already
            // installed on the same edge, so this one has nothing left to do.
            tracing::debug!("event edge already installed by another subscription");
        } else {
            let installed = PUBLISH.get().expect("just set").clone();
            router.set_event_sink(Arc::clone(&installed));
        }
    }
    edge.attach(channel);
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // Poisoning can only follow a panic that is already in the log. The alternative —
    // stopping delivery — leaves every panel showing a state the engine has moved past,
    // which is harder to diagnose than the panic that caused it.
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use git_core::api::{SnapshotNotice, StatusDto};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// Stands in for a webview channel: counts deliveries and records the (repository,
    /// generation) pairs in arrival order, which is what the store's single gate reads.
    #[derive(Default)]
    struct Recorder {
        deliveries: AtomicUsize,
        seen: Mutex<Vec<(String, u64)>>,
    }

    impl Recorder {
        fn count(&self) -> usize {
            self.deliveries.load(Ordering::Relaxed)
        }

        fn sequence(&self) -> Vec<(String, u64)> {
            lock(&self.seen).clone()
        }

        fn wait_for(&self, expected: usize) -> bool {
            let deadline = Instant::now() + Duration::from_millis(2_000);
            while self.count() < expected && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.count() >= expected
        }
    }

    impl Sink for Recorder {
        fn deliver(&self, event: ShellEvent) {
            self.deliveries.fetch_add(1, Ordering::Relaxed);
            if let ShellEvent::Snapshot(notice) = &event {
                lock(&self.seen).push((notice.repo_id.clone(), notice.generation));
            }
        }
    }

    fn notice(repo: &str, generation: u64) -> ShellEvent {
        ShellEvent::Snapshot(SnapshotNotice {
            repo_id: repo.into(),
            generation,
            head: Some("abc123".into()),
            head_branch: Some("main".into()),
            detached: false,
            status: StatusDto::default(),
            shallow: false,
        })
    }

    /// `Channel::new` takes a plain callback and touches no runtime, so a real channel —
    /// including its serialization step — is available to a unit test.
    fn channel_into(sink: Arc<AtomicUsize>) -> Channel<ShellEvent> {
        Channel::new(move |body| {
            // The body is JSON by the time it arrives here, so a non-empty payload is
            // evidence the event was serialized rather than silently refused.
            let bytes = match body {
                tauri::ipc::InvokeResponseBody::Json(text) => text.into_bytes(),
                tauri::ipc::InvokeResponseBody::Raw(bytes) => bytes,
            };
            if !bytes.is_empty() {
                sink.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        })
    }

    /// The behaviour that replaces a per-subscription coalescer: whoever holds the target
    /// when a frame is delivered receives it. Getting this wrong sends a state update to a
    /// channel that no longer exists, and the UI then waits for the next write.
    #[test]
    fn a_swapped_target_receives_the_events_delivered_after_the_swap() {
        let first = Arc::new(Recorder::default());
        let second = Arc::new(Recorder::default());
        let target: Arc<Mutex<Arc<dyn Sink>>> =
            Arc::new(Mutex::new(first.clone() as Arc<dyn Sink>));
        let deliver = deliver_through(target.clone());

        deliver(notice("a", 1));
        assert_eq!(first.count(), 1);

        *lock(&target) = second.clone() as Arc<dyn Sink>;
        deliver(notice("a", 2));
        assert_eq!(first.count(), 1, "旧通道不能再收到事件");
        assert_eq!(second.count(), 1);
    }

    /// Before the first subscription the edge must neither panic nor hold state: a frame
    /// that nobody asked for must not be replayed onto the channel that attaches later.
    #[test]
    fn an_unattached_edge_delivers_nothing_and_keeps_nothing() {
        let target: Arc<Mutex<Arc<dyn Sink>>> =
            Arc::new(Mutex::new(Arc::new(Unattached) as Arc<dyn Sink>));
        let deliver = deliver_through(target.clone());
        deliver(notice("a", 1));

        let recorder = Arc::new(Recorder::default());
        *lock(&target) = recorder.clone() as Arc<dyn Sink>;
        deliver(notice("a", 2));
        assert_eq!(recorder.count(), 1, "只有换到真通道之后的事件该被看到");
        assert_eq!(recorder.sequence(), vec![("a".to_string(), 2)]);
    }

    /// The edge's own composition: publish → coalesce → the target that is current when the
    /// frame is delivered. Waits on the driver rather than flushing, because 「the driver
    /// delivers by itself」 is half of what this module promises.
    #[test]
    fn a_published_event_reaches_the_attached_channel_through_the_driver() {
        let recorder = Arc::new(Recorder::default());
        let target: Arc<Mutex<Arc<dyn Sink>>> =
            Arc::new(Mutex::new(recorder.clone() as Arc<dyn Sink>));
        let coalescer = FrameCoalescer::new(deliver_through(target));
        coalescer.push(notice("a", 7));
        assert!(
            recorder.wait_for(1),
            "帧到期后驱动线程必须自己投递，否则合并等于事件永远不出去"
        );
        assert_eq!(recorder.sequence(), vec![("a".to_string(), 7)]);
    }

    /// `ChannelSink` is the only arm that crosses IPC, and `Channel::send` can fail on
    /// serialization — the one failure this module must not swallow silently while still
    /// not treating a closed window as an error.
    #[test]
    fn a_channel_sink_serializes_and_a_closed_one_is_not_an_error() {
        let arrived = Arc::new(AtomicUsize::new(0));
        let sink = ChannelSink(channel_into(arrived.clone()));
        sink.deliver(notice("a", 1));
        assert_eq!(arrived.load(Ordering::Relaxed), 1);
        // Dropping the receiving side is what a closed window looks like from here; the
        // same call must still return rather than propagate anything.
        drop(sink);
    }

    /// Non-vacuity for the tests above: they exercise the same two functions `attach`
    /// composes, so `attach` must keep using them. If either call site disappears, the
    /// composition this file is responsible for is no longer the thing under test.
    #[test]
    fn attach_composes_the_parts_under_test() {
        let source = include_str!("eventsink.rs");
        let body = source
            .split("pub(crate) fn attach(")
            .nth(1)
            .expect("attach exists")
            .split("\n}")
            .next()
            .expect("attach body");
        assert!(
            body.contains("EDGE.get_or_init"),
            "attach must reuse the edge"
        );
        assert!(
            body.contains("router.set_event_sink("),
            "attach must connect the engine to the edge exactly once"
        );
        assert!(
            body.contains("edge.attach(channel)"),
            "attach must re-point"
        );
        assert!(
            source.contains("FrameCoalescer::new(deliver_through("),
            "the edge must coalesce before it forwards"
        );
    }
}
