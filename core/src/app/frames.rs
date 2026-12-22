//! The store behind 「单条消息上限 1MB，超出分块」 (DESIGN.md 4.10 「单条消息上限 1MB，超出分块」):
//! an over-cap answer is parked here while the UI pulls its chunks.
//!
//! # What is being bounded, and what is not
//!
//! The payload in a slot was just built by the engine in order to be serialized, so it is in
//! the process either way — this store does not create that peak, and refusing to hold one
//! would convert a working request into an error while freeing nothing. What the budget
//! actually bounds is *accumulation*: the answers that were parked and never finished reading,
//! because a tab was closed, a branch switched, or the user scrolled past a diff before its
//! chunks arrived. Those are the bytes that grow without bound in a long session, and they are
//! exactly what the budget reclaims — with the strongest of those causes reaped at its own
//! event rather than waiting for the budget, see below.
//!
//! # Why a byte budget with no timer
//!
//! Every retention policy in this app reaps at the cheapest point guaranteed to see the event
//! rather than from a clock — the same reasoning as `Router::reap_traces`. Here it is stronger
//! still: the budget is enforced at publish time, so the store cannot exceed it *between* two
//! reaps either. A timer would add a thread and a wake-up to enforce a bound that two
//! arithmetic checks already hold, and it would make the bound probabilistic.
//!
//! Eviction order is arrival order, not last-access. An assembly touches every chunk of its
//! entry inside one round-trip burst, so there is no recency signal to exploit; and a genuine
//! LRU would need a write per chunk pull, which is a lock contention added to the bulk path to
//! buy nothing.
//!
//! # Why an abandoned repository is reaped rather than evicted
//!
//! Arrival-order eviction reclaims bytes only when a *later* answer needs the room, so a
//! session that abandons one huge diff and then works on small ones holds those bytes until the
//! process ends. Closing the repository is the cheapest point guaranteed to see "every answer
//! about this repository is dead", which is why each transfer carries the repository it came
//! from and [`FrameVault::release_owned`] exists: reaping on that event is free, whereas waiting
//! for the budget to force it is a policy that only works under load.

use crate::api::frames::{
    encode_frame, frame_count, FrameHandoffDto, Outcome, FRAME_PAYLOAD_MAX_BYTES,
    IPC_MESSAGE_CAP_BYTES,
};
use crate::api::ApiError;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Bytes the store may hold: 8 MiB.
///
/// DESIGN.md 3 sets the 空闲内存 RSS row at `< 150MB`; the gate measures this build at
/// 141.8 MB, so the process already has 8.2 MB of measured headroom against the row it is
/// gated on. This budget is that headroom rounded down to the next power of two, which makes
/// the store provably unable to be the thing that breaks the memory row — even when full. It
/// is also deliberately the same size as [`crate::domain::trace::TRACE_TOTAL_MAX_BYTES`]: two
/// bounded byte-stores of one size is a smaller contract to keep than two arbitrary sizes, and
/// the two are never full at once (a trace is a task-centre pull, a frame is a diff pull).
pub const FRAME_VAULT_BUDGET_BYTES: usize = 8 * 1024 * 1024;

/// Entries the store may hold: [`FRAME_VAULT_BUDGET_BYTES`] / one message cap = 8.
///
/// Not an independent guess. Only an over-cap body is ever stored, so every entry is larger
/// than the cap by construction, and eight of them already spend the byte budget — this bound
/// is the byte bound expressed in the map's own unit, and it is what keeps the map bounded
/// even if an entry's recorded size were wrong.
pub const FRAME_VAULT_MAX_ENTRIES: usize =
    FRAME_VAULT_BUDGET_BYTES / crate::api::frames::IPC_MESSAGE_CAP_BYTES;

/// One parked answer, as its publisher needs to describe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferRef {
    /// Handle the UI pulls with. Opaque: never a path, oid, or anything that survives a
    /// restart, because a chunk request for an evicted id must simply fail.
    pub id: u64,
    /// Frames the body splits into — sent up front so the UI can size its buffers and
    /// detect a missing chunk instead of assembling a short body.
    pub chunks: u32,
    /// Exact length of the reassembled body, which is the UI's proof that the pieces it
    /// collected are neither short nor over.
    pub bytes: usize,
}

/// Why a chunk request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultError {
    /// The id is unknown — evicted, or never issued. The overwhelmingly common cause is a
    /// tab closed mid-assembly, so this is reported as a lost answer rather than as a fault.
    Unknown,
    /// The id exists but `seq` is past its last chunk. A request beyond the end cannot be
    /// answered from a truncated body, and answering it with an empty frame would let the UI
    /// assemble a silently short payload — the failure the whole codec exists to prevent.
    OutOfRange { seq: u32, chunks: u32 },
}

impl VaultError {
    /// The failure half of [`FrameVault::chunk`]: the id is unknown, so nothing distinguishes
    /// "evicted by the budget" from "never issued" from "reaped when its repository closed".
    ///
    /// Reported as a lost answer rather than a fault because the overwhelmingly common cause is
    /// the first and third — an abandoned assembly — and a message that blames a transport the
    /// user did not break sends them looking in the wrong place. The copy deliberately names
    /// only what the user can act on (the answer is gone, ask again) instead of guessing which
    /// of the three causes it was: guessing wrong is worse than being general, and the three
    /// have the same remedy. An out-of-range sequence gets a different sentence because it is a
    /// genuinely different fact — there the reply really is shorter than it claimed — so it
    /// shares [`crate::api::frames::FrameError::InconsistentCount`]'s.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Unknown => "frame.expired",
            Self::OutOfRange { .. } => "frame.count",
        }
    }

    /// The same refusal as an [`ApiError`], same code/key rule as
    /// [`crate::api::frames::FrameError::to_api_error`].
    ///
    /// `Unknown` carries no context: the three causes behind it are indistinguishable, and
    /// guessing one in the detail field would put a number on a sentence that deliberately
    /// refuses to. `OutOfRange` names the two counts, because there the mismatch is a fact the
    /// log can state.
    pub fn to_api_error(self) -> ApiError {
        let error = ApiError::new(self.message_key(), self.message_key());
        match self {
            Self::Unknown => error,
            Self::OutOfRange { seq, chunks } => {
                error.with_context(format!("seq {seq} of {chunks}"))
            }
        }
    }
}

struct Entry {
    body: Vec<u8>,
    /// The repository whose answer this is, so [`FrameVault::release_owned`] can reap a closed
    /// repository's transfers. Carried as the id the caller already holds rather than looked up
    /// per chunk pull: a chunk pull needs one hash lookup, and a reverse index per repo would be
    /// a second structure to keep in sync to save scanning eight entries.
    ///
    /// `None` is an answer that belongs to no repository — a repo list, a settings read, a
    /// clone's output. Those are reaped only by the byte budget or by the UI's own release,
    /// because there is no repository-closing event that proves them dead.
    owner: Option<String>,
}

struct Inner {
    entries: HashMap<u64, Entry>,
    /// Ids in arrival order. Kept beside the map because `HashMap` has no order and the
    /// eviction rule is arrival-based; entries are removed from both places together.
    order: VecDeque<u64>,
    held_bytes: usize,
    /// Publishes that had to evict live neighbours to make room, i.e. the workload is bigger
    /// than the budget. Counted rather than only logged: a diagnostic the task centre can
    /// show beats a log line nobody opens, and it is the number that would justify raising
    /// this constant with evidence instead of by feel.
    evictions: u64,
}

/// Publish-side store for chunked answers.
///
/// `Sync` by construction (one `Mutex` plus one counter), so the shell can hold it in
/// `AppState` next to the router and answer chunk pulls without touching a repo session: chunk
/// retrieval has no business taking a repository lock, and a large diff's chunks must stay
/// readable while that repo's status pass is running.
pub struct FrameVault {
    inner: Mutex<Inner>,
    next_id: AtomicU64,
}

/// The one error shared by every lane that has to measure an answer before sending it.
///
/// Lives here because this module is where "serialize, then look at the length" is the stated
/// duty, so the failure of that step belongs to it; `router.rs` imports this function instead of
/// keeping its own, which is what stops the code/key pair from drifting into two answers for one
/// fact — the dispatch lane serializes a DTO in the router and measures the same bytes here.
///
/// The message key is the generic internal one, not a `frame.*` key: nothing about the frame
/// protocol went wrong, the DTO itself refused to serialize, and a user-facing sentence about
/// chunked transfers would describe a mechanism they never triggered.
pub fn serialize_error(error: serde_json::Error) -> ApiError {
    ApiError::new("internal.serialization", "error.internal").with_context(error.to_string())
}

/// Serializes `answer` and hands the bytes to [`FrameVault::outcome`], which is what makes
/// 「单条消息上限 1MB，超出分块」 the *measured* length of the real wire payload.
///
/// The measurement is taken after serialization rather than from an estimate of the DTO's
/// in-memory size for one reason: serde escapes quotes, backslashes and control characters, so
/// any structural estimate is an *under*-estimate for the very payloads that matter (a diff of
/// source code is mostly quote-escaping and newlines). A cap enforced against an under-estimate
/// is a cap that is exceeded exactly when the payload is large — which is the only time the cap
/// is load-bearing.
///
/// `owner` is the repository id when the answer belongs to one, so closing that repository frees
/// the parked bytes; `None` is for answers tied to no repository (a settings read, a repo list),
/// which only the byte budget and the UI's own release can reclaim. `None` is an `Option` rather
/// than a sentinel id because a sentinel string would be a value that looks like a repository id
/// to every future reader — and one day someone would reap by it.
pub fn answer<T>(vault: &FrameVault, owner: Option<&str>, answer: &T) -> Result<Outcome, ApiError>
where
    T: serde::Serialize + ?Sized,
{
    let body = serde_json::to_vec(answer).map_err(serialize_error)?;
    Ok(vault.outcome(owner, body))
}

impl Default for FrameVault {
    fn default() -> Self {
        Self::new()
    }
}

/// The pull address as the UI holds it: decimal text, never a number.
///
/// Lives next to the code that produces the text ([`FrameVault::outcome`], through
/// [`TransferRef`]) rather than in the host, because the two halves of one format must not be
/// free to drift: a vault that started issuing hex, or a host that started accepting padded
/// decimal, would break every pull in silence.
///
/// Text rather than a number because the webview's `number` is a double and the token is
/// something the UI hands back untouched without reading — a string is the only form that
/// cannot be rounded on the way.
fn parse_token(token: &str) -> Result<u64, VaultError> {
    match token.parse::<u64>() {
        Ok(id) => Ok(id),
        Err(_) => {
            // Logged as the fault it is, then answered with the same refusal as an evicted id.
            // Not a fifth [`VaultError`] arm: the user's remedy is identical ("ask again"), the
            // `frame.*` copy is written for that remedy, and a new arm would add a sentence for
            // a case the user cannot tell apart from the ones that sentence already covers.
            // What *is* distinguishable is the cause, so the log carries it.
            tracing::warn!(token, "frame transfer token is not an issued address");
            Err(VaultError::Unknown)
        }
    }
}

impl FrameVault {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                entries: HashMap::new(),
                order: VecDeque::new(),
                held_bytes: 0,
                evictions: 0,
            }),
            next_id: AtomicU64::new(0),
        }
    }

    /// Parks `body` as the answer of repository `owner` and describes how to pull it back, or
    /// hands the bytes back unparked.
    ///
    /// `owner` is the session's repository id when the answer belongs to one, and `None` when it
    /// belongs to none — see [`Entry::owner`]. Taken because the caller always has it and because
    /// a transfer whose repository is gone can never be legitimately pulled again, which is what
    /// lets [`FrameVault::release_owned`] reap it instead of waiting for the byte budget.
    ///
    /// `Err(body)` rather than `Err(())` because the only reason to refuse is "this is not
    /// worth a slot", and the caller still has to do something with the payload — returning it
    /// keeps the decision total without a second copy and lets [`FrameVault::outcome`] inline
    /// the refusal instead of losing the answer.
    ///
    /// The refusal case is an empty body: a zero-chunk message has no encoding
    /// ([`crate::api::frames::frame_count`] says so), and inventing one would be a protocol arm
    /// nothing can consume.
    ///
    /// A body at or under one frame is still parked rather than inlined — the *caller* decides
    /// that through [`FrameVault::outcome`], because only the caller has measured it. This
    /// function's contract is "hold these bytes if they are worth holding".
    pub fn publish(&self, owner: Option<&str>, body: Vec<u8>) -> Result<TransferRef, Vec<u8>> {
        if body.is_empty() {
            return Err(body);
        }
        let chunks = frame_count(body.len()) as u32;
        let bytes = body.len();
        // The counter is process-wide and monotonic; `+ 1` keeps 0 unused so an id is always
        // truthy for the UI without a special case.
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let mut inner = match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        inner.held_bytes = inner.held_bytes.saturating_add(bytes);
        inner.entries.insert(
            id,
            Entry {
                body,
                owner: owner.map(str::to_owned),
            },
        );
        inner.order.push_back(id);
        while inner.held_bytes > FRAME_VAULT_BUDGET_BYTES
            || inner.entries.len() > FRAME_VAULT_MAX_ENTRIES
        {
            // Never evict the entry just published: it is the one being read right now, and
            // dropping it would make this call succeed and then fail the very next pull.
            let Some(victim) = inner.order.front().copied() else {
                break;
            };
            if victim == id {
                break;
            }
            let _ = inner.order.pop_front();
            if let Some(evicted) = inner.entries.remove(&victim) {
                inner.held_bytes = inner.held_bytes.saturating_sub(evicted.body.len());
                inner.evictions += 1;
                // One line per eviction, at `debug`: this is a sizing signal, not a fault,
                // and a user-facing log would be noise in exactly the heavy-diff sessions
                // where it fires most.
                tracing::debug!(
                    id = victim,
                    held = inner.held_bytes,
                    "frame transfer evicted"
                );
            }
        }
        if inner.held_bytes > FRAME_VAULT_BUDGET_BYTES {
            // Reachable only when this one body is itself larger than the budget, which the
            // loop above cannot fix without dropping the entry it just accepted. Kept, with a
            // warning that says so: see the module doc on what the budget bounds.
            tracing::warn!(
                bytes,
                budget = FRAME_VAULT_BUDGET_BYTES,
                "single frame transfer exceeds the vault budget"
            );
        }
        Ok(TransferRef { id, chunks, bytes })
    }

    /// Builds the frame carrying chunk `seq` of `id`, ready to hand to the transport.
    ///
    /// The frame is encoded here rather than stored: one body in the vault costs
    /// [`FRAME_PAYLOAD_MAX_BYTES`] × chunks of extra RAM held for a payload whose chunks are
    /// read once each, whereas encoding is a memcpy plus a CRC over bytes that are already
    /// hot in cache.
    pub fn chunk(&self, id: u64, seq: u32) -> Result<Vec<u8>, VaultError> {
        let inner = match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let entry = inner.entries.get(&id).ok_or(VaultError::Unknown)?;
        let chunks = frame_count(entry.body.len()) as u32;
        if seq >= chunks {
            return Err(VaultError::OutOfRange { seq, chunks });
        }
        let start = seq as usize * FRAME_PAYLOAD_MAX_BYTES;
        let end = ((seq as usize + 1) * FRAME_PAYLOAD_MAX_BYTES).min(entry.body.len());
        encode_frame(seq, chunks, seq + 1 == chunks, &entry.body[start..end])
            .ok_or(VaultError::OutOfRange { seq, chunks })
    }

    /// [`FrameVault::chunk`] addressed by the token the UI actually holds.
    ///
    /// A separate entry point rather than a `&str` overload of `chunk` because the numeric form
    /// is the one the tests and any in-process caller use, and because the unparsable token has
    /// to be answered — see [`parse_token`].
    pub fn pull(&self, token: &str, seq: u32) -> Result<Vec<u8>, VaultError> {
        self.chunk(parse_token(token)?, seq)
    }

    /// [`FrameVault::release`] addressed by the token the UI actually holds.
    ///
    /// An unparsable token reports `false` rather than a fault for the reason the numeric
    /// [`FrameVault::release`] already gives: releasing a gone id is a no-op with nothing left to
    /// free, and release is cleanup, not a query the UI branches on.
    pub fn release_token(&self, token: &str) -> bool {
        match parse_token(token) {
            Ok(id) => self.release(id),
            Err(_) => false,
        }
    }

    /// Drops a transfer once the UI has assembled it.
    ///
    /// The explicit call matters: the byte budget alone would also free the slot, but only
    /// when the next large answer arrives — and a session that shows one huge diff and then
    /// works on small ones would hold it until the app closes. This is the cheapest point
    /// guaranteed to see "finished".
    pub fn release(&self, id: u64) -> bool {
        let mut inner = match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let Some(removed) = inner.entries.remove(&id) else {
            return false;
        };
        // Linear in the entry count, which is ≤ [`FRAME_VAULT_MAX_ENTRIES`] + 1: a
        // reverse-index would be a second structure to keep in sync to save scanning eight.
        inner.order.retain(|live| *live != id);
        inner.held_bytes = inner.held_bytes.saturating_sub(removed.body.len());
        true
    }

    /// Frees every transfer belonging to `owner`, returning how many were dropped.
    ///
    /// The shell calls this when a repository closes — the one event that proves every parked
    /// answer about it is dead, because its id is never reused for a different repository. Without
    /// this call the bytes are reclaimed only by the byte budget, i.e. only when a *later* large
    /// answer happens to need the room; closing a repository is not a rare event in a working
    /// session, and holding its diffs until then charges the whole app for a tab the user already
    /// shut.
    ///
    /// Scans rather than indexes by owner: the map holds at most [`FRAME_VAULT_MAX_ENTRIES`] + 1
    /// entries, so a per-owner reverse index would be a second structure to keep in sync — and
    /// every other transfer, including the eviction order, would have to be updated in step with it.
    pub fn release_owned(&self, owner: &str) -> usize {
        let mut inner = match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let dead: Vec<u64> = inner
            .entries
            .iter()
            .filter(|(_, entry)| entry.owner.as_deref() == Some(owner))
            .map(|(id, _)| *id)
            .collect();
        for id in &dead {
            if let Some(removed) = inner.entries.remove(id) {
                inner.held_bytes = inner.held_bytes.saturating_sub(removed.body.len());
            }
        }
        if !dead.is_empty() {
            inner.order.retain(|live| !dead.contains(live));
        }
        dead.len()
    }

    /// Bytes currently held. Diagnostic surface for the task centre and the proof the tests
    /// assert against.
    pub fn held_bytes(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| inner.held_bytes)
            .unwrap_or_default()
    }

    pub fn evictions(&self) -> u64 {
        self.inner
            .lock()
            .map(|inner| inner.evictions)
            .unwrap_or_default()
    }

    /// Decides how `body` reaches the UI and, when it does not fit, parks it under `owner`
    /// (`None` when the answer belongs to no repository, see [`publish`](FrameVault::publish)).
    ///
    /// This lives on the vault rather than at each call site because the branch is a property
    /// of the byte count and the store, not of the lane: a lane that measures and then forgets
    /// to park is a lane that silently ships an over-cap message, and four lanes each carrying
    /// their own copy of that branch is four chances to get it wrong. A lane's whole duty is
    /// `let body = serde_json::to_vec(&answer)?; Ok(vault.outcome(owner, body))`.
    ///
    /// At-or-under the cap is inlined and *not* stored — the common case stays free of both a
    /// mutex and an id, which is why this is worth being the only entry point.
    pub fn outcome(&self, owner: Option<&str>, body: Vec<u8>) -> Outcome {
        if body.len() <= IPC_MESSAGE_CAP_BYTES {
            return Outcome::Inline(body);
        }
        match self.publish(owner, body) {
            Ok(transfer) => Outcome::Handoff(FrameHandoffDto {
                // Decimal text: the UI hands the token back untouched and never reads it, so
                // the transport keeps it exact without a number the webview could round.
                id: transfer.id.to_string(),
                chunks: transfer.chunks,
                bytes: transfer.bytes as u64,
            }),
            // Reachable only when `publish` hands the body back, which it does for one empty
            // body — and an empty body is under the cap, already returned above. Inlining is
            // the degenerate arm that keeps the answer reaching the user rather than turning a
            // working request into an error.
            Err(body) => Outcome::Inline(body),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::frames::{
        decode_frame, is_frame, FRAME_HEADER_BYTES, HANDOFF_FIELD, IPC_MESSAGE_CAP_BYTES,
    };

    fn body(len: usize) -> Vec<u8> {
        // A repeating-but-varying pattern: an all-zero body would survive a chunk swap or an
        // off-by-one slice boundary, which is precisely the class of bug these tests are for.
        (0..len).map(|index| (index % 251) as u8).collect()
    }

    // Two repository ids, because ownership is the only thing that distinguishes a transfer that
    // may be reaped early from one that may not, and one id cannot express the case that matters:
    // reaping the first repository must leave the second readable. The spelling is a fixture, not
    // a format claim — the vault compares ids and never parses them.
    const REPO_A: &str = "repo-a";
    const REPO_B: &str = "repo-b";

    fn assemble(vault: &FrameVault, id: u64, chunks: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for seq in 0..chunks {
            let frame = vault.chunk(id, seq).expect("chunk available");
            let (header, payload) = decode_frame(&frame).expect("frame decodes");
            assert_eq!(
                header.seq, seq,
                "chunk answers with the index it was asked for"
            );
            assert_eq!(header.chunks_total, chunks);
            assert_eq!(header.last, seq + 1 == chunks);
            out.extend_from_slice(payload);
        }
        out
    }

    #[test]
    fn a_parked_body_comes_back_byte_for_byte_through_its_frames() {
        let vault = FrameVault::new();
        // Two frames plus a partial tail: the boundary case and the ragged one at once.
        let source = body(FRAME_PAYLOAD_MAX_BYTES * 2 + 4_096);
        let transfer = vault
            .publish(Some(REPO_A), source.clone())
            .expect("non-empty");
        assert_eq!(transfer.bytes, source.len());
        assert_eq!(transfer.chunks, 3);
        assert_eq!(assemble(&vault, transfer.id, transfer.chunks), source);
    }

    #[test]
    fn ids_are_distinct_and_each_transfer_reads_only_its_own_body() {
        let vault = FrameVault::new();
        let first = body(1_000);
        let second = body(2_000);
        // Both are under the cap, so both would be inlined in production; the vault must still
        // keep them apart, because the vault does not choose which bodies it is given.
        let a = vault.publish(Some(REPO_A), first.clone()).expect("first");
        let b = vault.publish(Some(REPO_B), second.clone()).expect("second");
        assert_ne!(a.id, b.id);
        assert_eq!(assemble(&vault, a.id, a.chunks), first);
        assert_eq!(assemble(&vault, b.id, b.chunks), second);
    }

    #[test]
    fn an_empty_body_is_handed_back_rather_than_parked() {
        let vault = FrameVault::new();
        assert_eq!(vault.publish(Some(REPO_A), Vec::new()), Err(Vec::new()));
        assert_eq!(vault.held_bytes(), 0);
    }

    #[test]
    fn an_answer_at_the_cap_is_inlined_and_never_touches_the_store() {
        // The common case: a mutex and an id per answer would be paid by every diff in the app
        // to serve the rare one that is over cap.
        let vault = FrameVault::new();
        let answer = vec![b'x'; IPC_MESSAGE_CAP_BYTES];
        assert!(matches!(
            vault.outcome(Some(REPO_A), answer.clone()),
            Outcome::Inline(bytes) if bytes == answer
        ));
        assert_eq!(vault.held_bytes(), 0);
    }

    #[test]
    fn one_byte_over_the_cap_becomes_a_descriptor_and_a_parked_body() {
        let vault = FrameVault::new();
        let answer = vec![b'x'; IPC_MESSAGE_CAP_BYTES + 1];
        let Outcome::Handoff(handoff) = vault.outcome(Some(REPO_A), answer) else {
            panic!("one byte over the cap must not be inlined");
        };
        assert_eq!(handoff.bytes, (IPC_MESSAGE_CAP_BYTES + 1) as u64);
        assert_eq!(handoff.chunks, 2);
        // The id round-trips through text: what the UI holds is the string, and a pull with
        // anything else is a different request.
        let id: u64 = handoff.id.parse().expect("id crosses as decimal text");
        assert!(vault.held_bytes() > IPC_MESSAGE_CAP_BYTES);
        assert!(vault.chunk(id, 0).is_ok());
    }

    #[test]
    fn the_descriptor_carries_only_the_marker_and_the_pull_address() {
        let handoff = FrameHandoffDto {
            id: "7".into(),
            chunks: 3,
            bytes: 2_200_000,
        };
        let body = Outcome::Handoff(handoff.clone()).into_body();
        let text = String::from_utf8(body.clone()).expect("descriptor is UTF-8 by construction");
        assert!(
            text.starts_with(&format!(r#"{{"{HANDOFF_FIELD}":"#)),
            "the marker must be the first key so the reader can branch without parsing twice: {text}"
        );
        assert!(!is_frame(&body), "a descriptor is not a frame");
        assert!(
            body.len() < FRAME_HEADER_BYTES * 20,
            "a descriptor is a few scalars; if it grows this large, something is being smuggled: {}",
            body.len()
        );
        // And the bytes are what the hand-written TS signature promises, field for field.
        let value: serde_json::Value = serde_json::from_slice(&body).expect("valid JSON");
        let inner = value.get(HANDOFF_FIELD).expect("marker key");
        assert_eq!(inner["id"], "7");
        assert_eq!(inner["chunks"], 3);
        assert_eq!(inner["bytes"], 2_200_000);
    }

    #[test]
    fn an_inline_answer_is_the_answer_with_no_envelope_at_all() {
        // The reason no call site changes: an under-cap reply's bytes are byte-identical to
        // what the un-framed host sent, so an old UI and a new engine still agree.
        let vault = FrameVault::new();
        let answer = br#"{"hunks":[]}"#.to_vec();
        let Outcome::Inline(bytes) = vault.outcome(Some(REPO_A), answer.clone()) else {
            panic!("a tiny answer is inline");
        };
        assert_eq!(bytes, answer);
    }

    #[test]
    fn a_release_lets_the_next_large_answer_in_and_frees_the_bytes() {
        let vault = FrameVault::new();
        let mut ids = Vec::new();
        // Fill to exactly the entry bound. `+ 1` per publish because the budget is spent in
        // cap-sized units and one entry is held back by the never-evict-the-new-entry rule.
        for _ in 0..FRAME_VAULT_MAX_ENTRIES {
            let transfer = vault
                .publish(Some(REPO_A), body(IPC_MESSAGE_CAP_BYTES))
                .expect("parked");
            ids.push(transfer.id);
        }
        assert!(vault.held_bytes() <= FRAME_VAULT_BUDGET_BYTES + IPC_MESSAGE_CAP_BYTES);
        // Re-reading the oldest is still fine while it is inside the bound.
        assert!(vault.chunk(ids[0], 0).is_ok());
        assert!(vault.release(ids[0]));
        assert_eq!(vault.chunk(ids[0], 0), Err(VaultError::Unknown));
        // Releasing a gone id reports false rather than inventing a second semantic.
        assert!(!vault.release(ids[0]));
    }

    #[test]
    fn the_budget_reaps_oldest_first_and_never_the_transfer_just_issued() {
        let vault = FrameVault::new();
        let mut issued = Vec::new();
        // One body per round, two rounds over the bound, so eviction has to happen.
        for _ in 0..FRAME_VAULT_MAX_ENTRIES + 4 {
            let transfer = vault
                .publish(Some(REPO_A), body(IPC_MESSAGE_CAP_BYTES))
                .expect("parked");
            issued.push(transfer.id);
        }
        let newest = *issued.last().unwrap();
        // The newest is readable by construction; the oldest cannot be.
        assert!(vault.chunk(newest, 0).is_ok());
        assert_eq!(vault.chunk(issued[0], 0), Err(VaultError::Unknown));
        assert!(vault.evictions() >= 4);
        assert!(vault.held_bytes() <= FRAME_VAULT_BUDGET_BYTES);
    }

    #[test]
    fn one_body_larger_than_the_budget_is_kept_rather_than_refused() {
        // The deliberate exception (module doc): refusing it would fail a real request while
        // freeing bytes the response path already allocated.
        let vault = FrameVault::new();
        let huge = body(FRAME_VAULT_BUDGET_BYTES + 3 * IPC_MESSAGE_CAP_BYTES);
        let transfer = vault
            .publish(Some(REPO_A), huge.clone())
            .expect("accepted anyway");
        assert!(transfer.bytes > FRAME_VAULT_BUDGET_BYTES);
        let mut round_trip = Vec::new();
        for seq in 0..transfer.chunks {
            let frame = vault.chunk(transfer.id, seq).expect("every chunk readable");
            round_trip.extend_from_slice(decode_frame(&frame).expect("decodes").1);
        }
        assert_eq!(round_trip, huge);
    }

    #[test]
    fn every_frame_the_store_emits_fits_one_message() {
        // The point of the whole exercise, asserted at the store rather than only in the
        // codec: a slice arithmetic mistake would produce a frame over the cap while every
        // codec test stayed green.
        let vault = FrameVault::new();
        let transfer = vault
            .publish(Some(REPO_A), body(FRAME_PAYLOAD_MAX_BYTES * 3 + 77))
            .expect("parked");
        assert!(transfer.chunks >= 4);
        for seq in 0..transfer.chunks {
            let frame = vault.chunk(transfer.id, seq).expect("chunk available");
            assert!(
                frame.len() <= IPC_MESSAGE_CAP_BYTES,
                "chunk {seq} is {} bytes, over the cap",
                frame.len()
            );
            assert!(
                frame.len() > FRAME_HEADER_BYTES,
                "chunk {seq} carries no payload"
            );
        }
    }

    #[test]
    fn a_request_past_the_end_is_refused_instead_of_answered_empty() {
        let vault = FrameVault::new();
        let transfer = vault.publish(Some(REPO_A), body(10_000)).expect("parked");
        assert_eq!(transfer.chunks, 1);
        assert_eq!(
            vault.chunk(transfer.id, 1),
            Err(VaultError::OutOfRange { seq: 1, chunks: 1 })
        );
        assert_eq!(vault.chunk(9_999, 0), Err(VaultError::Unknown));
    }

    #[test]
    fn closing_a_repository_reaps_its_transfers_and_no_one_elses() {
        // The event the byte budget cannot substitute for: nothing about publishing a *later*
        // large answer proves this repository's parked diff is still wanted, whereas closing the
        // repository does.
        let vault = FrameVault::new();
        let kept = vault
            .publish(Some(REPO_A), body(IPC_MESSAGE_CAP_BYTES))
            .expect("parked");
        let doomed = vault
            .publish(Some(REPO_B), body(IPC_MESSAGE_CAP_BYTES))
            .expect("parked");
        let before = vault.held_bytes();
        assert_eq!(vault.release_owned(REPO_B), 1);
        assert_eq!(vault.chunk(doomed.id, 0), Err(VaultError::Unknown));
        let live = vault
            .chunk(kept.id, 0)
            .expect("the other repository survives");
        assert!(
            live.len() <= IPC_MESSAGE_CAP_BYTES,
            "the surviving transfer still answers inside one message: {}",
            live.len()
        );
        assert_eq!(vault.held_bytes(), before - IPC_MESSAGE_CAP_BYTES);
        // The eviction queue is pruned with the map: a stale id left there would make the next
        // eviction round pop an entry that no longer exists, free nothing, and spin.
        assert!(vault.order_matches_entries());
        // Reaping an unknown repository is a no-op, not an error — a repository that never
        // produced a large answer has nothing to reap and did nothing wrong.
        assert_eq!(vault.release_owned(REPO_B), 0);
    }

    #[test]
    fn an_answer_with_no_repository_survives_every_reap() {
        // The `None` owner arm is not a bug waiting to happen: a repo list or a settings read is
        // reaped by the budget or by the UI's release, never by a repository closing — and no
        // closing repository may take it with it.
        let vault = FrameVault::new();
        let orphan = vault
            .publish(None, body(IPC_MESSAGE_CAP_BYTES))
            .expect("parked");
        vault
            .publish(Some(REPO_A), body(IPC_MESSAGE_CAP_BYTES))
            .expect("parked");
        assert_eq!(vault.release_owned(REPO_A), 1);
        assert_eq!(vault.release_owned(REPO_B), 0);
        assert!(vault.chunk(orphan.id, 0).is_ok());
        assert_eq!(vault.held_bytes(), IPC_MESSAGE_CAP_BYTES);
    }

    #[test]
    fn the_answer_helper_measures_the_wire_bytes_not_the_value() {
        // The reason serialization comes before the comparison: escaping grows the payload, so a
        // payload whose *fields* fit under the cap can still be over it on the wire. A DTO of
        // 1_000 quoted characters serializes to 2_000 — inline by estimate, correctly chunked here.
        let vault = FrameVault::new();
        #[derive(serde::Serialize)]
        struct Noisy {
            text: String,
        }
        let quoted = "\"".repeat(IPC_MESSAGE_CAP_BYTES - 512);
        let Outcome::Handoff(handoff) =
            answer(&vault, Some(REPO_A), &Noisy { text: quoted }).expect("serializes")
        else {
            panic!("escaping pushed the wire bytes over the cap");
        };
        assert!(handoff.bytes as usize > IPC_MESSAGE_CAP_BYTES);
        // And the same helper still inlines the ordinary answer, unchanged on the wire.
        let small = Noisy {
            text: "hello".into(),
        };
        assert!(matches!(
            answer(&vault, Some(REPO_A), &small),
            Ok(Outcome::Inline(_))
        ));
    }

    #[test]
    fn the_entry_bound_follows_from_the_byte_bound_it_documents() {
        // Pins the derivation: this holds only while every stored body is over one message
        // cap. If framing ever starts accepting smaller bodies, the count bound must be
        // re-derived rather than left as a stale coincidence.
        assert_eq!(
            FRAME_VAULT_MAX_ENTRIES,
            FRAME_VAULT_BUDGET_BYTES / IPC_MESSAGE_CAP_BYTES
        );
        assert_eq!(FRAME_VAULT_MAX_ENTRIES, 8);
    }

    #[test]
    fn a_token_pulls_the_same_frames_as_the_id_it_was_issued_from() {
        // The host addresses transfers by the text the UI holds, so the two addressing forms
        // must agree byte for byte — and the descriptor's id is exactly that text.
        let vault = FrameVault::new();
        // Over the *message* cap, not merely over one frame's payload: a body between those two
        // numbers is two frames worth of content that still fits one message, and `outcome`
        // inlines it (correctly — the clause caps the message). `+ 12` keeps the second frame a
        // short tail, which is the shape a real assembly has.
        let source = body(IPC_MESSAGE_CAP_BYTES + 12);
        let Outcome::Handoff(handoff) = vault.outcome(Some(REPO_A), source.clone()) else {
            panic!("over cap");
        };
        assert_eq!(handoff.chunks, 2);
        let mut round_trip = Vec::new();
        for seq in 0..handoff.chunks {
            let frame = vault.pull(&handoff.id, seq).expect("token pull");
            round_trip.extend_from_slice(decode_frame(&frame).expect("decodes").1);
        }
        assert_eq!(round_trip, source);
        assert!(vault.release_token(&handoff.id));
        assert_eq!(vault.pull(&handoff.id, 0), Err(VaultError::Unknown));
    }

    #[test]
    fn a_token_that_was_never_issued_is_refused_rather_than_forgiven() {
        // A hand-written or corrupted token must reach the same refusal as an evicted id —
        // answering it with a successful empty frame would let the UI assemble nothing and call
        // it an answer.
        let vault = FrameVault::new();
        for token in [
            "",
            " 12",
            "12 ",
            "0x12",
            "-1",
            "1.5",
            "18446744073709551616",
            "id-7",
        ] {
            assert_eq!(
                vault.pull(token, 0),
                Err(VaultError::Unknown),
                "{token:?} is not an address this vault issued"
            );
            assert!(!vault.release_token(token), "{token:?} freed nothing");
        }
        // And a token that names a real-but-gone transfer is the same answer, which is the
        // point: the two cases are indistinguishable from the UI and share one remedy.
        let transfer = vault.publish(Some(REPO_A), body(4_096)).expect("parked");
        let token = transfer.id.to_string();
        assert!(vault.release_token(&token));
        assert_eq!(vault.pull(&token, 0), Err(VaultError::Unknown));
    }

    #[test]
    fn the_error_bridges_keep_the_copy_key_resolvable() {
        // The UI resolves `messageKey`, not `code`, so a bridge that swapped them would send a
        // sentence the i18n table cannot find — the same hazard the codec's own test pins.
        let lost = VaultError::Unknown.to_api_error();
        let short = VaultError::OutOfRange { seq: 4, chunks: 2 }.to_api_error();
        for error in [&lost, &short] {
            assert!(
                error.code.starts_with("frame."),
                "lane refusals key on the copy: {}",
                error.code
            );
            assert_eq!(error.code, error.message_key);
        }
        assert_eq!(lost.message_key, "frame.expired");
        assert_eq!(short.message_key, "frame.count");
        // Only the out-of-range arm carries context. The lost-answer arm states no counts
        // because it cannot say which of its three causes it was, and a number in the detail
        // field would read as an answer to that question.
        assert_eq!(lost.context, None);
        assert_eq!(short.context.as_deref(), Some("seq 4 of 2"));
    }

    impl FrameVault {
        /// Test-only view of the invariant the eviction loop depends on: every id in the arrival
        /// queue names an entry that still exists. A stale id makes the eviction loop pop a
        /// missing entry, free zero bytes, and loop again on the next stale id — bounded, but it
        /// stops reclaiming what it was asked to reclaim.
        fn order_matches_entries(&self) -> bool {
            self.inner
                .lock()
                .map(|inner| {
                    inner.order.len() == inner.entries.len()
                        && inner.order.iter().all(|id| inner.entries.contains_key(id))
                })
                .unwrap_or(false)
        }
    }
}
