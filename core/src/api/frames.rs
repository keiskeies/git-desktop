//! The 「单条消息上限 1MB，超出分块」 frame codec (DESIGN.md 4.10 「单条消息上限 1MB，超出分块」).
//!
//! # Why this file exists at all
//!
//! The clause is a published contract, and one lane demonstrably broke it before this codec
//! existed. A diff answers with the line text of **both** sides, and the size each side is
//! allowed to have is [`crate::domain::diff::LARGE_FILE_BYTES`] — also 1 MiB. Two sides at
//! the accepted maximum, most of their lines changed, put roughly 2 MiB of text plus JSON
//! escaping into one `repo_diff` response: the cap was not a limit the engine respected, it
//! was a number in a document. [`crate::api::trace`] had already solved this for its own lane
//! by *truncating* (defensible there: a trace is a pull answer, and dropping the middle of a
//! transcript and saying so is honest). Truncation is not available to a diff or a file body:
//! a diff missing half its hunks is a wrong answer, and half a file handed to the inline
//! editor is a file that gets saved back corrupted.
//!
//! # Why the chunk is pulled and not pushed
//!
//! The spec says 「超出分块」 without choosing a delivery shape. Pull was chosen over the
//! event channel for three reasons, all of them about failure:
//!
//! * A push needs the assembler to survive reordering, duplication and a gap. A pull is
//!   addressed by index, so the assembler asks for chunk 3 and gets chunk 3 or an error.
//! * A push holds a channel open for the whole payload, which couples a large answer to the
//!   window's single event sink and its epoch rules ([`crate::api`] has no business knowing
//!   about tab epochs). A pull is one request per chunk with no state on the transport.
//! * Abandoning a pull needs no protocol: the UI stops asking, and the vault's byte budget
//!   reaps the remainder. Abandoning a push needs a cancel message.
//!
//! # The header, field by field
//!
//! Every field exists to catch a specific failure; nothing is padding to a round number.
//!
//! * `magic` (4 B) — a frame body and a plain JSON body arrive through the same command
//!   name, so the first four bytes say which one this is. Without it, a body that happens to
//!   begin with `{` and a frame are distinguished only by the caller remembering.
//! * `version` (1 B) — an old UI meeting a new engine, or the reverse, must fail as
//!   「这条消息看不懂」 rather than as a decode error in the middle of a payload.
//! * `flags` (1 B) — only bit 0 is defined ([`FLAG_LAST`]). The last chunk is a property of
//!   the frame, not of the count in the header, so an assembler that has the tail in hand can
//!   finish without having seen every frame.
//! * `seq` (4 B, LE) — position in the message. `u32` addresses 4 294 967 296 chunks; at
//!   [`FRAME_PAYLOAD_MAX_BYTES`] each, that is ~4.5 PiB per message, while the largest
//!   payload this engine can build is bounded by the per-side caps above. A wider field would
//!   name nothing.
//! * `chunks_total` (4 B, LE) — lets the assembler notice a missing middle chunk instead of
//!   assembling a short payload and calling it complete. This is the failure the codec exists
//!   to make impossible, so it gets its own field rather than being inferred from `seq`.
//! * `crc32` (4 B, LE) — over every preceding byte plus the payload. CRC-32 (IEEE 802.3,
//!   reflected) is chosen because the threat is *our own assembly*, not an attacker: a wrong
//!   id served, a chunk torn in transit, a stale entry reassembled with a fresh one. Four
//!   bytes catch those with overwhelming probability; a cryptographic digest would add cost
//!   and a dependency to buy an assurance the peer cannot use (it is the same process).
//!
//! The header is therefore 18 bytes because that is what the fields add up to. Rounding to 16
//! would drop a field; rounding to 20 or 32 would add bytes that assert nothing.
//!
//! # Why the cap is spent on the frame, not the payload
//!
//! [`FRAME_PAYLOAD_MAX_BYTES`] is the cap *minus* the header. The contract is about the
//! message on the wire; a payload of exactly 1 MiB plus an 18-byte header is a message of
//! 1 MiB + 18 B, which violates the clause it implements.
//!
//! # Retention
//!
//! Chunk bodies live in [`crate::app::frames::FrameVault`] between the two ends of an
//! assembly. There is no expiry timer, deliberately: every policy in this app reaps at the
//! cheapest point guaranteed to see the event rather than from a clock (see
//! `Router::reap_traces`), and a vault whose budget is enforced at publish time cannot grow
//! past that budget no matter how long the process runs.

use super::ApiError;
use std::sync::OnceLock;

/// The IPC message cap: DESIGN.md 4.10 「单条消息上限 1MB，超出分块」 = 1 MiB.
///
/// This is the **one** definition of that number in the engine. [`crate::api::trace`]'s
/// budget reads it rather than restating it, because two constants citing one clause are two
/// constants that can disagree — and the day they disagree, one lane is silently over a
/// published cap while its tests stay green.
pub const IPC_MESSAGE_CAP_BYTES: usize = 1 << 20;

/// `GDF1` — Git Desktop Frame, format 1.
const FRAME_MAGIC: [u8; 4] = [b'G', b'D', b'F', b'1'];

/// The only frame layout this build understands.
pub const FRAME_FORMAT_VERSION: u8 = 1;

/// `flags` bit 0: this frame is the last of its message.
pub const FLAG_LAST: u8 = 0b0000_0001;

/// `magic` 4 + `version` 1 + `flags` 1 + `seq` 4 + `chunks_total` 4 + `crc32` 4.
pub const FRAME_HEADER_BYTES: usize = 4 + 1 + 1 + 4 + 4 + 4;

/// Largest payload that fits a frame *with* its header inside [`IPC_MESSAGE_CAP_BYTES`].
pub const FRAME_PAYLOAD_MAX_BYTES: usize = IPC_MESSAGE_CAP_BYTES - FRAME_HEADER_BYTES;

/// How many frames a payload of `total_bytes` splits into.
///
/// A payload at or under the cap produces one frame — the same answer the encoder would give
/// — because "chunked, in exactly one chunk" is not a special case worth a second protocol
/// round; the caller decides whether to inline it before calling this.
pub fn frame_count(total_bytes: usize) -> usize {
    if total_bytes == 0 {
        return 0;
    }
    total_bytes.div_ceil(FRAME_PAYLOAD_MAX_BYTES)
}

/// Why a byte slice is not a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Fewer bytes than the header. Reported separately from a bad magic because "the
    /// transport handed me a stub" and "this is not our format" are different bugs.
    Truncated,
    /// The body is not a frame — most likely a plain JSON body on a framed path.
    NotAFrame,
    /// A frame from a newer format. Carries the number it saw so the message can name it.
    UnsupportedVersion(u8),
    /// `chunks_total` disagrees with `seq`, or is zero. A message with zero chunks cannot be
    /// the one this frame came from, so the whole payload is refused rather than assembled
    /// from a header that already contradicts itself.
    InconsistentCount { seq: u32, chunks_total: u32 },
    /// The body is longer than cap, or the declared layout does not match the length.
    OverCap { length: usize },
    /// The stored digest does not match the bytes. The one error that means "do not show
    /// these bytes to the user" rather than "you are holding the wrong thing".
    Checksum,
}

impl FrameError {
    /// Engine copy key; the sentence belongs to the UI's message table like every other
    /// engine-side refusal.
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Truncated => "frame.truncated",
            Self::NotAFrame => "frame.not_a_frame",
            Self::UnsupportedVersion(_) => "frame.version",
            Self::InconsistentCount { .. } => "frame.count",
            Self::OverCap { .. } => "frame.over_cap",
            Self::Checksum => "frame.checksum",
        }
    }

    /// The number this error can name without changing the copy table's shape. `None` for the
    /// arms whose sentence reads better without one.
    pub fn detail(self) -> Option<String> {
        match self {
            Self::UnsupportedVersion(version) => Some(version.to_string()),
            Self::InconsistentCount { seq, chunks_total } => {
                Some(format!("seq {seq} of {chunks_total}"))
            }
            Self::OverCap { length } => Some(length.to_string()),
            Self::Truncated | Self::NotAFrame | Self::Checksum => None,
        }
    }

    /// The same refusal as an [`ApiError`], for a host command whose whole job is to hand back
    /// one frame.
    ///
    /// Code and message key are the same string, following the lane refusals already in the
    /// engine (`image.missing_side`, `diff.not_changed`) rather than the `internal.*` pair where
    /// the code and the copy key deliberately name different things. The copy for every one of
    /// these keys exists in the UI's engine table, so nothing here invents a sentence.
    ///
    /// A frame failure is normally *not* displayed through a call site's `catch` — the user asked
    /// for a diff, not for a frame — it surfaces through the assembler. It still arrives as an
    /// `ApiError` rather than as a special case, because `toApiError()` in `commands.ts` is the
    /// one normaliser and a second rejection shape would fork every error surface in the app.
    pub fn to_api_error(self) -> ApiError {
        let error = ApiError::new(self.message_key(), self.message_key());
        match self.detail() {
            Some(detail) => error.with_context(detail),
            None => error,
        }
    }
}

/// CRC-32 table (IEEE 802.3 reflected polynomial `0xEDB88320`).
///
/// Built on first use rather than written out: the values are a function of the polynomial,
/// and a committed table is 256 numbers nobody can check by eye. Built once per process
/// because the alternative — eight bit-iterations per byte — costs about four milliseconds
/// per frame at [`FRAME_PAYLOAD_MAX_BYTES`], which is a real slice of the frame's own budget
/// for a payload the user is waiting on.
fn crc_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (index, slot) in table.iter_mut().enumerate() {
            let mut value = index as u32;
            for _ in 0..8 {
                value = if value & 1 != 0 {
                    (value >> 1) ^ 0xEDB8_8320
                } else {
                    value >> 1
                };
            }
            *slot = value;
        }
        table
    })
}

/// Running CRC-32 over `bytes`, starting from `seed` (pass `0` to start fresh).
fn crc32_update(seed: u32, bytes: &[u8]) -> u32 {
    let table = crc_table();
    let mut crc = !seed;
    for byte in bytes {
        crc = table[((crc ^ *byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// One frame's header, as decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameHeader {
    /// Position of this frame's payload in the message.
    pub seq: u32,
    /// Every chunk the message was planned into; the assembler's proof that it has them all.
    pub chunks_total: u32,
    /// [`FLAG_LAST`] was set.
    pub last: bool,
    /// Format version, already checked against [`FRAME_FORMAT_VERSION`] by [`decode_frame`].
    pub version: u8,
}

/// Wraps `payload` as one frame.
///
/// `chunks_total` is the caller's plan, not something this function may invent: a frame that
/// claims to be 1 of 3 *is* 1 of 3 as far as the assembler knows, so the count comes from
/// [`frame_count`] at the site that planned the split.
///
/// Returns `None` when the payload exceeds [`FRAME_PAYLOAD_MAX_BYTES`] — a frame over cap is
/// the exact defect this module exists to prevent, so the encoder refuses it rather than
/// producing a slightly-too-long message and leaving detection to the receiver.
pub fn encode_frame(seq: u32, chunks_total: u32, last: bool, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() > FRAME_PAYLOAD_MAX_BYTES {
        return None;
    }
    if chunks_total == 0 || seq >= chunks_total {
        return None;
    }
    let mut frame = Vec::with_capacity(FRAME_HEADER_BYTES + payload.len());
    frame.extend_from_slice(&FRAME_MAGIC);
    frame.push(FRAME_FORMAT_VERSION);
    frame.push(if last { FLAG_LAST } else { 0 });
    frame.extend_from_slice(&seq.to_le_bytes());
    frame.extend_from_slice(&chunks_total.to_le_bytes());
    let mut crc = crc32_update(0, &frame);
    crc = crc32_update(crc, payload);
    frame.extend_from_slice(&crc.to_le_bytes());
    frame.extend_from_slice(payload);
    Some(frame)
}

/// Reads and validates a frame, returning its header and payload.
///
/// The length check runs before the checksum so an over-cap body is reported as the contract
/// violation it is rather than as a decode failure — the two have different fixes.
pub fn decode_frame(bytes: &[u8]) -> Result<(FrameHeader, &[u8]), FrameError> {
    if bytes.len() < FRAME_HEADER_BYTES {
        return Err(FrameError::Truncated);
    }
    if bytes.len() > IPC_MESSAGE_CAP_BYTES {
        return Err(FrameError::OverCap {
            length: bytes.len(),
        });
    }
    if bytes[0..4] != FRAME_MAGIC {
        return Err(FrameError::NotAFrame);
    }
    let version = bytes[4];
    if version != FRAME_FORMAT_VERSION {
        return Err(FrameError::UnsupportedVersion(version));
    }
    let flags = bytes[5];
    let seq = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
    let chunks_total = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
    let crc = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    if chunks_total == 0 || seq >= chunks_total {
        return Err(FrameError::InconsistentCount { seq, chunks_total });
    }
    let payload = &bytes[FRAME_HEADER_BYTES..];
    let mut expected = crc32_update(0, &bytes[0..14]);
    expected = crc32_update(expected, payload);
    if expected != crc {
        return Err(FrameError::Checksum);
    }
    Ok((
        FrameHeader {
            seq,
            chunks_total,
            last: flags & FLAG_LAST != 0,
            version,
        },
        payload,
    ))
}

/// True when a body is a frame rather than a plain payload.
///
/// Only the magic is checked. This is the dispatcher's branch predicate, and a branch
/// predicate must not fail — a body whose *format* is wrong still has to be reported as
/// "we tried to read this and could not", which is what [`decode_frame`] is for.
pub fn is_frame(bytes: &[u8]) -> bool {
    bytes.len() >= FRAME_MAGIC.len() && bytes[0..FRAME_MAGIC.len()] == FRAME_MAGIC
}

/// The one field name a handoff descriptor is recognised by: `__frame`.
///
/// A double underscore because every DTO in [`crate::api`] is camelCase and pinned field by
/// field by `ui/scripts/check-bindings.mjs`, so a field outside that namespace cannot collide
/// with a real answer — the marker is asking "is this a handoff?", and the answer must never
/// be a false positive on a diff. Mirrored verbatim in `ui/src/api/frames.ts`.
pub const HANDOFF_FIELD: &str = "__frame";

/// How a large answer reaches the UI, decided by the host after measuring the bytes it is
/// about to send (DESIGN.md 4.10 「单条消息上限 1MB，超出分块」).
pub enum Outcome {
    /// The answer fits one message and is sent as itself, byte for byte.
    Inline(Vec<u8>),
    /// The answer is parked; this descriptor says how many pieces to come back for.
    Handoff(FrameHandoffDto),
}

impl Outcome {
    /// The bytes the host hands the transport. An inline answer's bytes are the answer; a
    /// handoff's are the descriptor JSON, which is a few dozen bytes and cannot itself need
    /// chunking.
    pub fn into_body(self) -> Vec<u8> {
        match self {
            Self::Inline(bytes) => bytes,
            // Three scalars cannot fail to serialize; an error arm here would be a branch with
            // no error behind it, so the fall-through is the empty body the UI already treats
            // as "no answer" rather than a second protocol.
            Self::Handoff(handoff) => {
                serde_json::to_vec(&Descriptor { handoff }).unwrap_or_default()
            }
        }
    }
}

/// Wire wrapper that puts a [`FrameHandoffDto`] under the marker key.
///
/// The rename is written as the literal `__frame` because a derive attribute needs a literal;
/// `the_descriptor_carries_only_the_marker_and_the_pull_address` (in the `#[cfg(test)] mod tests`
/// of `crate::app::frames`) pins it to [`HANDOFF_FIELD`] so the two cannot drift apart, which is
/// the same reason the marker exists in one place at all.
#[derive(serde::Serialize)]
struct Descriptor {
    #[serde(rename = "__frame")]
    handoff: FrameHandoffDto,
}

/// The pull address of a chunked answer.
///
/// Deliberately *not* `#[derive(specta::Type)]`: like [`crate::api`]'s image-bytes lane, this
/// crosses as raw bytes built by the host, so there is nothing for `specta::Command` to
/// describe and the hand-written signature in `ui/src/api/frames.ts` is the signature of
/// record. Keeping it out of the registry is also what keeps a transport type out of the
/// domain surface the bindings gate checks field by field.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameHandoffDto {
    /// Vault handle, as decimal text. A string rather than a number because the repo rule is
    /// that no bare 64-bit integer crosses the wire, and the UI never does arithmetic with it —
    /// it is an opaque token it hands back, which is exactly what a string is for.
    pub id: String,
    /// Pieces to fetch. The UI's proof of completeness, sent up front so a missing piece is
    /// detectable before the payload is shown.
    pub chunks: u32,
    /// Exact reassembled length, so a short assembly fails instead of rendering.
    ///
    /// `u64` rather than `u32` because the cap that motivated framing belongs to the *message*,
    /// not the payload: nothing here promises a reassembled body stays under 4 GiB. It crosses
    /// as a JSON number rather than text because the UI compares it against the length of the
    /// bytes it collected — a comparison, never a sum — and no payload this engine can build
    /// approaches the 2^53 the webview's number can hold exactly.
    pub bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u32, total: u32, payload: &[u8]) -> Vec<u8> {
        encode_frame(seq, total, seq + 1 == total, payload).expect("fits")
    }

    #[test]
    fn the_header_is_eighteen_bytes_of_named_fields() {
        // Pins the derivation: if a field is added or the layout changes, this number moves
        // and the module doc's "the fields add up to 18" has to be re-derived rather than
        // quietly left behind.
        assert_eq!(FRAME_HEADER_BYTES, 4 + 1 + 1 + 4 + 4 + 4);
        let bytes = frame(0, 1, b"hi");
        assert_eq!(bytes.len(), FRAME_HEADER_BYTES + 2);
        assert_eq!(&bytes[0..4], b"GDF1");
        assert_eq!(bytes[4], FRAME_FORMAT_VERSION);
        assert_eq!(bytes[5] & FLAG_LAST, FLAG_LAST);
    }

    #[test]
    fn a_frame_fits_inside_the_cap_it_implements() {
        let payload = vec![b'x'; FRAME_PAYLOAD_MAX_BYTES];
        let bytes = frame(0, 1, &payload);
        assert!(
            bytes.len() <= IPC_MESSAGE_CAP_BYTES,
            "a full frame must not exceed the message cap it exists to honour"
        );
        assert_eq!(bytes.len(), IPC_MESSAGE_CAP_BYTES);
    }

    #[test]
    fn the_encoding_matches_vectors_computed_outside_this_codebase() {
        // The UI's decoder (`ui/src/api/frames.ts`) is handed these same three frames as committed
        // hex, so both ends are pinned to a third implementation rather than to each other: the
        // digests below were produced by `zlib.crc32`, which implements CRC-32/ISO-HDLC and has
        // no line in common with this module. Without this, a Rust encoder and a TypeScript
        // decoder could agree with each other forever while both drifting from the standard the
        // module doc names — the failure mode a mirrored codec actually has.
        //
        // Byte layout is written out rather than constructed, so a header field that moves is a
        // diff here rather than a test that follows it.
        let first = encode_frame(
            0,
            2,
            false,
            &[0x00, 0xFF, 0x47, 0x44, 0x46, 0x31, 0x10, 0x7F],
        )
        .expect("fits");
        assert_eq!(
            first.as_slice(),
            b"GDF1\x01\x00\x00\x00\x00\x00\x02\x00\x00\x00\x01\x45\x86\x8d\x00\xFF\x47\x44\x46\x31\x10\x7F"
        );
        let last = encode_frame(1, 2, true, b"tail").expect("fits");
        assert_eq!(
            last.as_slice(),
            b"GDF1\x01\x01\x01\x00\x00\x00\x02\x00\x00\x00\xF5\x0A\x2F\xDEtail"
        );
        let single = encode_frame(0, 1, true, br#"{"ok":true}"#).expect("fits");
        assert_eq!(
            single.as_slice(),
            b"GDF1\x01\x01\x00\x00\x00\x00\x01\x00\x00\x00\x70\x57\x3D\x82{\"ok\":true}"
        );
    }

    #[test]
    fn a_payload_over_the_frame_budget_is_refused_not_emitted() {
        let payload = vec![b'x'; FRAME_PAYLOAD_MAX_BYTES + 1];
        assert!(encode_frame(0, 1, true, &payload).is_none());
    }

    #[test]
    fn round_trip_keeps_position_total_and_tail_flag() {
        let first = frame(0, 3, b"alpha");
        let middle = frame(1, 3, b"beta");
        let last = frame(2, 3, b"gamma");

        let (header, payload) = decode_frame(&first).expect("first decodes");
        assert_eq!(
            (header.seq, header.chunks_total, header.last),
            (0, 3, false)
        );
        assert_eq!(payload, b"alpha");

        let (header, payload) = decode_frame(&middle).expect("middle decodes");
        assert_eq!(
            (header.seq, header.chunks_total, header.last),
            (1, 3, false)
        );
        assert_eq!(payload, b"beta");

        let (header, payload) = decode_frame(&last).expect("last decodes");
        assert_eq!((header.seq, header.chunks_total, header.last), (2, 3, true));
        assert_eq!(payload, b"gamma");
    }

    #[test]
    fn the_frame_count_is_the_ceiling_of_the_payload_split() {
        assert_eq!(frame_count(0), 0);
        assert_eq!(frame_count(1), 1);
        assert_eq!(frame_count(FRAME_PAYLOAD_MAX_BYTES), 1);
        assert_eq!(frame_count(FRAME_PAYLOAD_MAX_BYTES + 1), 2);
        // The measured shape of the defect that motivated this module: two 1 MiB diff sides.
        let both_sides = 2 * crate::domain::diff::LARGE_FILE_BYTES;
        assert!(frame_count(both_sides) >= 2);
        assert!(frame_count(both_sides) * FRAME_PAYLOAD_MAX_BYTES >= both_sides);
    }

    #[test]
    fn the_checksum_catches_a_torn_or_mismatched_chunk() {
        let mut bytes = frame(0, 2, b"keep the deletion");
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        assert_eq!(decode_frame(&bytes), Err(FrameError::Checksum));

        // Swapping two frames' payloads without re-encoding is the assembly bug the digest
        // is here for: each looks individually well-formed.
        let mut a = frame(0, 2, b"aaaa");
        let b = frame(1, 2, b"bbbb");
        let tail = FRAME_HEADER_BYTES + 4;
        a[FRAME_HEADER_BYTES..tail].copy_from_slice(&b[FRAME_HEADER_BYTES..tail]);
        assert_eq!(decode_frame(&a), Err(FrameError::Checksum));
    }

    #[test]
    fn a_body_that_is_not_ours_says_so_instead_of_failing_to_decode() {
        // Two different "not a frame" shapes, because a caller branches on them differently:
        // a body shorter than the header cannot be a frame at any version, while a long body
        // with the wrong first four bytes is the realistic case — a plain JSON diff arriving
        // on a framed path, which is a wiring bug and reads as one.
        let short = br#"{"hunks":[]}"#;
        assert!(short.len() < FRAME_HEADER_BYTES);
        assert!(!is_frame(short));
        assert_eq!(decode_frame(short), Err(FrameError::Truncated));

        let json = br#"{"status":"modified","hunks":[{"header":"@@ -1,4000 +1,4000 @@"}]}"#;
        assert!(json.len() > FRAME_HEADER_BYTES);
        assert!(!is_frame(json));
        assert_eq!(decode_frame(json), Err(FrameError::NotAFrame));

        assert_eq!(decode_frame(b"GDF"), Err(FrameError::Truncated));
        assert_eq!(decode_frame(&[]), Err(FrameError::Truncated));
    }

    #[test]
    fn a_newer_format_is_refused_before_anything_reads_the_payload() {
        let mut bytes = frame(0, 1, b"x");
        bytes[4] = FRAME_FORMAT_VERSION + 1;
        assert_eq!(
            decode_frame(&bytes),
            Err(FrameError::UnsupportedVersion(FRAME_FORMAT_VERSION + 1))
        );
    }

    #[test]
    fn a_header_that_contradicts_itself_refuses_the_whole_message() {
        // seq beyond total cannot be assembled by anything, so the encoder declines it and the
        // decoder refuses it: both ends refuse rather than one end inventing an answer.
        assert!(encode_frame(3, 2, false, b"x").is_none());
        assert!(encode_frame(0, 0, true, b"x").is_none());
        let forged = {
            let mut bytes = frame(1, 2, b"x");
            bytes[10..14].copy_from_slice(&1u32.to_le_bytes());
            let payload = &bytes[FRAME_HEADER_BYTES..];
            let mut crc = crc32_update(0, &bytes[0..14]);
            crc = crc32_update(crc, payload);
            bytes[14..18].copy_from_slice(&crc.to_le_bytes());
            bytes
        };
        assert_eq!(
            decode_frame(&forged),
            Err(FrameError::InconsistentCount {
                seq: 1,
                chunks_total: 1
            })
        );
    }

    #[test]
    fn an_over_cap_body_is_named_as_a_cap_violation() {
        // A frame-shaped body over cap: the length test runs before the checksum so the error
        // points at the contract, not at a corrupt digest.
        let mut bytes = frame(0, 1, b"seed");
        bytes.resize(IPC_MESSAGE_CAP_BYTES + 1, 0);
        assert_eq!(
            decode_frame(&bytes),
            Err(FrameError::OverCap {
                length: IPC_MESSAGE_CAP_BYTES + 1
            })
        );
    }

    #[test]
    fn the_digest_matches_the_reference_vector_for_its_polynomial() {
        // The published CRC-32/ISO-HDLC check value for "123456789". If the table or the
        // reflect/invert order drifts, the digest silently stops matching the standard the
        // module doc names, and nothing else would notice.
        assert_eq!(crc32_update(0, b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn an_error_names_itself_without_becoming_prose() {
        for error in [
            FrameError::Truncated,
            FrameError::NotAFrame,
            FrameError::UnsupportedVersion(2),
            FrameError::InconsistentCount {
                seq: 3,
                chunks_total: 2,
            },
            FrameError::OverCap { length: 9 },
            FrameError::Checksum,
        ] {
            assert!(
                error.message_key().starts_with("frame."),
                "{error:?} must carry a UI-resolvable key"
            );
        }
        assert_eq!(
            FrameError::UnsupportedVersion(2).detail().as_deref(),
            Some("2")
        );
        assert_eq!(FrameError::Checksum.detail(), None);
    }
}
