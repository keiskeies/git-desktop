import { invoke } from '@tauri-apps/api/core';

/**
 * The UI half of 「单条消息上限 1MB，超出分块」 (DESIGN.md 4.10).
 *
 * The host measures every answer it sends and, when one does not fit a single message, parks the
 * bytes and replies with a small descriptor instead (DESIGN.md 4.12.4). This module is the only
 * place that knows a descriptor exists: `api/commands.ts` runs every reply through
 * {@link unwrapAnswer}, so a call site resolves to the DTO it asked for and no component, store
 * or test in the app has to mention chunking. Keeping the branch in one function is also what
 * makes it safe — a handoff that leaked to a call site would arrive as an object with one field
 * the DTO does not have, which is exactly the kind of shape error that surfaces as an empty pane
 * three steps later instead of a thrown refusal here.
 *
 * # The codec is a mirror, not a second implementation
 *
 * `core/src/api/frames.rs` is the encoder; the header layout, magic, version, flag, checksum
 * polynomial and the meaning of every refusal below are copied from it and pinned against it by
 * `src/api/__tests__/frames.test.ts`, which decodes frames produced by the Rust encoder through a
 * committed byte vector rather than a re-implementation of the encoder in TypeScript. A mirror
 * can drift, so it is not allowed to: the test's fixtures come out of the Rust side.
 *
 * # Why the UI verifies what the host just computed
 *
 * The host checks nothing on the way out beyond the frame length, and the checksum is over the
 * bytes it wrote. That is not redundancy for its own sake: the two ends disagree about what a
 * defect *means*. On the host, a torn buffer would be a bug in this process. On the UI, the same
 * defect means "the reply you are about to render is not the reply the engine produced", and the
 * only remedy a client has is to refuse and re-ask — which is why every refusal here carries a
 * `frame.*` copy key whose sentence says "try again" (the framed lanes are all idempotent pulls,
 * so that instruction is honest in a way it would not be on a write lane).
 */

/**
 * The marker key a parked answer is recognised by, mirroring `HANDOFF_FIELD` in
 * `core/src/api/frames.rs`.
 *
 * Mirrored as a literal because the Rust side writes it through a serde `rename`, which needs a
 * literal; the two are pinned together by `the marker key is the one the engine writes` in
 * `src/api/__tests__/frames.test.ts` and, engine-side, by
 * `the_descriptor_carries_only_the_marker_and_the_pull_address` in `core/src/app/frames.rs`. A
 * double underscore because every DTO field on the wire is camelCase, so no real answer can carry
 * this name — a false positive here would silently replace a user's diff with a re-fetch.
 */
export const HANDOFF_FIELD = '__frame';

/** `GDF1` — Git Desktop Frame, format 1. Mirrors `FRAME_MAGIC`. */
const FRAME_MAGIC = [0x47, 0x44, 0x46, 0x31];

/** The only frame version this build reads. Mirrors `FRAME_FORMAT_VERSION`. */
const FRAME_FORMAT_VERSION = 1;

/** `flags` bit 0: last frame of its message. Mirrors `FLAG_LAST`. */
const FLAG_LAST = 0b0000_0001;

/**
 * `magic` 4 + `version` 1 + `flags` 1 + `seq` 4 + `chunks_total` 4 + `crc32` 4 = 18.
 * Mirrors `FRAME_HEADER_BYTES`; the sum is written out in the test so a layout change moves a
 * number nobody can miss rather than silently shifting every field read below.
 */
const FRAME_HEADER_BYTES = 4 + 1 + 1 + 4 + 4 + 4;

/**
 * Pulls in flight across the whole window. The host answers a pull by copying up to one frame out
 * of a mutex, so a pull *is* a read of host memory, and DESIGN.md 4.12.3 publishes the width this
 * app uses for those: 「全局读线程数 `min(4, 核数)`」. The UI cannot see the core count, and does
 * not need to: the clause's own ceiling is 4, so 4 is the number the spec already committed to
 * regardless of how many cores the machine has, and it is also the number beyond which extra
 * 1 MiB buffers in the webview stop buying throughput — the mutex serializes the copies anyway.
 */
const GLOBAL_PULL_WIDTH = 4;

/**
 * Pulls in flight for one transfer. Two, so the next frame is already on the wire while the
 * current one is being checked and copied; more than two cannot finish the assembly sooner (the
 * host serializes the copies) and would only raise the peak number of unreleased 1 MiB buffers
 * the webview holds. Paired with {@link GLOBAL_PULL_WIDTH} rather than redundant with it:
 * without a per-transfer share, one large transfer would take all four slots and every other
 * pane's answer would wait behind it.
 */
const PER_TRANSFER_PULL_WIDTH = 2;

/** Why an answer was refused, as an engine-shaped rejection. */
interface FrameRefusal {
  code: string;
  messageKey: string;
  context?: string;
}

/**
 * Throws the way the engine throws.
 *
 * Deliberately a *throw of a plain object* rather than an `Error`: `toApiError()` in
 * `commands.ts` is the app's single normaliser and every error surface already feeds it one
 * shape. An `Error` subclass would fall into its `message` branch and produce `E_UNKNOWN`, which
 * is how a checksum failure would end up rendered as an untranslated code instead of the
 * 「A reply arrived damaged in transit」 sentence the copy table already has for it.
 */
function refuse(code: string, context?: string): never {
  const refusal: FrameRefusal = { code, messageKey: code };
  if (context !== undefined) refusal.context = context;
  throw refusal;
}

/** CRC-32 table (IEEE 802.3 reflected polynomial `0xEDB88320`), same construction as the engine. */
let crcTable: Uint32Array | null = null;
function table(): Uint32Array {
  if (crcTable !== null) return crcTable;
  const built = new Uint32Array(256);
  for (let index = 0; index < 256; index += 1) {
    let value = index;
    for (let bit = 0; bit < 8; bit += 1) {
      value = value & 1 ? (value >>> 1) ^ 0xedb8_8320 : value >>> 1;
    }
    built[index] = value >>> 0;
  }
  crcTable = built;
  return built;
}

/**
 * Running CRC-32 from `seed` (pass `0` to start fresh), matching `crc32_update`'s reflect/invert
 * order exactly. The published check value for `"123456789"` is asserted in the test file, which
 * is what tells the two implementations apart from two dialects of the same idea.
 */
function crc32(seed: number, bytes: Uint8Array): number {
  const lookup = table();
  let crc = ~seed >>> 0;
  for (let index = 0; index < bytes.length; index += 1) {
    crc = (lookup[(crc ^ bytes[index]) & 0xff] >>> 0) ^ (crc >>> 8);
  }
  return (~crc >>> 0) as number;
}

/**
 * The three shapes a binary IPC reply can take, and why there are three.
 *
 * `ArrayBuffer` is the one the docs promise: `InvokeResponseBody::Raw` is answered as
 * `application/octet-stream` and the injected bridge hands back `response.arrayBuffer()`.
 * `ArrayBufferView` is accepted because a runtime is free to hand the same bytes as a view over a
 * larger buffer, and only `byteOffset … byteLength` describes *this* response.
 * `number[]` is the fallback a text-only invoke path produces, because `Vec<u8>` serialized to
 * JSON is an array of numbers — a real shape on the platforms whose reply channel carries text
 * rather than binary (tauri 2.13.0 `ipc/protocol.rs`, the `InvokeResponseBody::Raw` arm).
 * Accepting all three costs four lines; picking one would make the same code work on one
 * operating system and hand the user a `frame.truncated` refusal on another.
 */
function toBytes(value: unknown, what: string): Uint8Array {
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    const view = value as ArrayBufferView;
    return new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
  }
  if (Array.isArray(value)) {
    // The text-transport shape. Checked element by element because the array is the whole
    // payload: one `null` from a truncated transfer must fail as a refusal, not as a `NaN`
    // byte that then fails the checksum and blames the wire.
    const bytes = new Uint8Array(value.length);
    for (let index = 0; index < value.length; index += 1) {
      const byte = value[index];
      if (typeof byte !== 'number' || !Number.isInteger(byte) || byte < 0 || byte > 255) {
        refuse('frame.truncated', what);
      }
      bytes[index] = byte as number;
    }
    return bytes;
  }
  return refuse('frame.not_a_frame', what);
}

/** One decoded frame's plan, as the assembler needs it. */
interface DecodedFrame {
  seq: number;
  chunksTotal: number;
  last: boolean;
  payload: Uint8Array;
}

/**
 * Reads and validates one frame. Field order follows the encoder's, and the length checks run
 * before the checksum so a stub reads as "cut short" rather than as corruption — the two have
 * different fixes, which is the same reason the engine splits them.
 */
function decodeFrame(bytes: Uint8Array): DecodedFrame {
  if (bytes.length < FRAME_HEADER_BYTES) refuse('frame.truncated');
  for (let index = 0; index < FRAME_MAGIC.length; index += 1) {
    if (bytes[index] !== FRAME_MAGIC[index]) refuse('frame.not_a_frame');
  }
  if (bytes[4] !== FRAME_FORMAT_VERSION) refuse('frame.version', String(bytes[4]));
  const flags = bytes[5];
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const seq = view.getUint32(6, true);
  const chunksTotal = view.getUint32(10, true);
  const crc = view.getUint32(14, true);
  if (chunksTotal === 0 || seq >= chunksTotal) {
    refuse('frame.count', `seq ${seq} of ${chunksTotal}`);
  }
  const payload = bytes.subarray(FRAME_HEADER_BYTES);
  // The digest covers the first 14 header bytes plus the payload — the 4 CRC bytes themselves are
  // excluded, which is why the slice stops at 14 and not at 18.
  const expected = crc32(0, bytes.subarray(0, 14));
  const actual = crc32(expected, payload);
  if (actual !== crc) refuse('frame.checksum');
  return { seq, chunksTotal, last: (flags & FLAG_LAST) !== 0, payload };
}

/** The descriptor the host sends in place of an over-cap answer. */
interface Handoff {
  id: string;
  chunks: number;
  bytes: number;
}

/**
 * Narrows a reply to a handoff, or `null` for an ordinary answer.
 *
 * Only the marker is required, and nothing else is repaired: a descriptor whose `chunks` is a
 * string or whose `id` is missing is a *broken* handoff, not a non-handoff, and returning `null`
 * would let the caller hand that object to a component as the answer. So the marker's presence
 * commits to the handoff path and the shape is then enforced by refusal.
 */
function handoffOf(value: unknown): Handoff | null {
  if (typeof value !== 'object' || value === null) return null;
  const raw = (value as Record<string, unknown>)[HANDOFF_FIELD];
  if (raw === undefined) return null;
  if (typeof raw !== 'object' || raw === null) refuse('frame.not_a_frame', HANDOFF_FIELD);
  const body = raw as Record<string, unknown>;
  if (typeof body.id !== 'string' || body.id.length === 0) refuse('frame.not_a_frame', 'id');
  if (typeof body.chunks !== 'number' || !Number.isInteger(body.chunks) || body.chunks <= 0) {
    refuse('frame.count', 'descriptor');
  }
  if (typeof body.bytes !== 'number' || !Number.isInteger(body.bytes) || body.bytes < 0) {
    refuse('frame.count', 'descriptor');
  }
  return { id: body.id as string, chunks: body.chunks as number, bytes: body.bytes as number };
}

/**
 * A counted permit with a queue, used twice over: once for the whole window
 * ({@link GLOBAL_PULL_WIDTH}) and once per transfer ({@link PER_TRANSFER_PULL_WIDTH}).
 *
 * A queue rather than a poll-until-there-room loop because a pull is waiting on real IPC: a loop
 * that re-checked the counter would burn a core at 100% for the whole duration of a frame fetch
 * on the one machine where large answers are common enough to notice. Waking the next waiter when
 * a permit is returned costs one function call and cannot miss a release.
 */
class Slots {
  private live = 0;
  private readonly waiting: Array<() => void> = [];

  constructor(private readonly capacity: number) {}

  /** Takes a permit, resolving when one is free. */
  take(): Promise<void> {
    if (this.live < this.capacity) {
      this.live += 1;
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      this.waiting.push(() => {
        this.live += 1;
        resolve();
      });
    });
  }

  /** Returns a permit and hands it to whoever has been waiting longest. */
  give(): void {
    this.live -= 1;
    const next = this.waiting.shift();
    if (next) next();
  }
}

/** Window-wide pulls in flight; see {@link GLOBAL_PULL_WIDTH}. */
const globalPulls = new Slots(GLOBAL_PULL_WIDTH);

/** Pulls in flight for one parked answer; see {@link PER_TRANSFER_PULL_WIDTH}. */
type TransferSlots = { slots: Slots };

/**
 * Pulls one frame holding both permits for its whole duration.
 *
 * The transfer's own permit is taken *first* on purpose. A job that holds a global permit while
 * waiting for its transfer's share would park two of the four window-wide slots on work that has
 * not started, and every other pane's answer would queue behind a transfer that is throttling
 * itself. In the order written here, a job waiting on anything is waiting while holding only its
 * per-transfer permit — so a permit held against the global budget is always one that is actively
 * in flight and will return, which is also what makes the pair deadlock-free.
 */
async function pullFrame(
  token: string,
  seq: number,
  transfer: TransferSlots,
): Promise<Uint8Array> {
  await transfer.slots.take();
  try {
    await globalPulls.take();
    try {
      const reply = await invoke<unknown>('repo_frame_chunk', { token, seq });
      return toBytes(reply, `frame ${seq}`);
    } finally {
      globalPulls.give();
    }
  } finally {
    transfer.slots.give();
  }
}

/**
 * Reassembles a parked answer and frees it host-side.
 *
 * Every chunk is pulled, then the length is checked against the descriptor before a single byte
 * is parsed: a short assembly that happens to be valid JSON would otherwise render half a diff
 * and look like a correct answer about the wrong content, which is a worse failure than an error
 * card the user can retry.
 *
 * The release runs in `finally`, including on the refusal paths. It is the only thing standing
 * between a discarded payload and the vault's byte budget, and a refusal is exactly the case
 * where the user is about to retry — leaving the old body parked would let a retry of the same
 * large answer compete with bytes nobody will read again.
 */
async function assemble(handoff: Handoff): Promise<Uint8Array> {
  const transfer: TransferSlots = { slots: new Slots(PER_TRANSFER_PULL_WIDTH) };
  const frames = new Array<Uint8Array | undefined>(handoff.chunks);
  try {
    // Index-addressed, not pushed: arrival order is not sequence order, and the completeness
    // check below is only meaningful if a hole stays a hole rather than becoming two frames in
    // the wrong order that happen to concatenate to the right length.
    const jobs = Array.from({ length: handoff.chunks }, async (_unused, seq) => {
      const bytes = await pullFrame(handoff.id, seq, transfer);
      const frame = decodeFrame(bytes);
      if (frame.seq !== seq) refuse('frame.count', `sent ${seq}, got ${frame.seq}`);
      if (frame.chunksTotal !== handoff.chunks) {
        refuse('frame.count', `says ${frame.chunksTotal}, descriptor says ${handoff.chunks}`);
      }
      const expectLast = seq === handoff.chunks - 1;
      if (frame.last !== expectLast) {
        // The flag is redundant with `seq`, which is why a disagreement is worth refusing over:
        // it means two fields of one header describe two different messages.
        refuse('frame.count', `last flag at ${seq} of ${handoff.chunks}`);
      }
      frames[seq] = frame.payload;
    });
    await Promise.all(jobs);
    const body = new Uint8Array(handoff.bytes);
    let offset = 0;
    for (const payload of frames) {
      if (payload === undefined) refuse('frame.count', `missing at ${offset}`);
      body.set(payload, offset);
      offset += payload.length;
    }
    if (offset !== handoff.bytes) {
      refuse('frame.truncated', `${offset} of ${handoff.bytes}`);
    }
    return body;
  } finally {
    // Best-effort and fire-and-forget by design: the host's release always answers `Ok`, and a
    // failed *notification* must not replace the answer (or the real refusal) with an error about
    // housekeeping. The bytes are still reclaimed by the byte budget or by closing the repository.
    void invoke('repo_frame_release', { token: handoff.id }).catch(() => undefined);
  }
}

/**
 * Turns whatever the transport delivered into the value the call site declared.
 *
 * An ordinary answer is returned untouched — same object, no clone, no re-parse — because every
 * DTO in the app is consumed by identity-preserving code (`zustand` replaces whole objects, and a
 * structural clone here would also turn `undefined` fields into absent ones). Only a descriptor
 * takes the slow path.
 *
 * Answers are UTF-8 JSON text rather than arbitrary bytes: the host frames the *serialized*
 * answer, so reassembly ends at `JSON.parse` rather than at a binary hand-off. That is also why
 * the byte length is checked before decoding — a truncated UTF-8 sequence would otherwise be
 * repaired by the decoder into replacement characters and reach the parser as different text.
 */
export async function unwrapAnswer<T>(reply: unknown): Promise<T> {
  const handoff = handoffOf(reply);
  if (handoff === null) return reply as T;
  const body = await assemble(handoff);
  return JSON.parse(new TextDecoder().decode(body)) as T;
}
