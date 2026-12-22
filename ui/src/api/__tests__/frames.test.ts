import test from 'node:test';
import assert from 'node:assert/strict';

import { HANDOFF_FIELD, unwrapAnswer } from '../frames';

/**
 * Fixtures, not fictions.
 *
 * The three hex strings below are produced outside this repository (`zlib.crc32`) and are
 * asserted by `core/src/api/frames.rs::the_encoding_matches_vectors_computed_outside_this_codebase`
 * against the Rust encoder. So the decoder in `frames.ts` is checked against a third
 * implementation of CRC-32/ISO-HDLC rather than against a TypeScript copy of its own table —
 * which is the only way a mirrored codec can be tested at all, since a test that encoded with the
 * same table it decodes with would pass even if both were wrong.
 */
const VECTOR_FIRST = '47444631010000000000020000000145868d00ff47444631107f';
const VECTOR_LAST = '4744463101010100000002000000f50a2fde7461696c';
const VECTOR_SINGLE = '474446310101000000000100000070573d827b226f6b223a747275657d';

function fromHex(hex: string): Uint8Array {
  const bytes = new Uint8Array(hex.length / 2);
  for (let index = 0; index < bytes.length; index += 1) {
    bytes[index] = Number.parseInt(hex.slice(index * 2, index * 2 + 2), 16);
  }
  return bytes;
}

/** Header length, written out at the call sites rather than trusted from the module under test. */
const HEADER = 4 + 1 + 1 + 4 + 4 + 4;

/**
 * Frame builder for the multi-chunk cases, where committed vectors would be unreadable.
 *
 * Its first job is to prove *itself* against the vectors
 * ({@link the_builder_reproduces_the_committed_vectors}); only after that does the rest of the
 * file get to use it, so a builder that drifted fails one test loudly instead of quietly making
 * every assembly test agree with a broken decoder.
 */
function buildCrcTable(): Uint32Array {
  const built = new Uint32Array(256);
  for (let index = 0; index < 256; index += 1) {
    let value = index;
    for (let bit = 0; bit < 8; bit += 1) {
      value = value & 1 ? (value >>> 1) ^ 0xedb8_8320 : value >>> 1;
    }
    built[index] = value >>> 0;
  }
  return built;
}

const CRC_TABLE = buildCrcTable();

function crc(seed: number, bytes: Uint8Array): number {
  let crc = ~seed >>> 0;
  for (const byte of bytes) {
    crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  }
  return (~crc >>> 0) >>> 0;
}

function encode(seq: number, total: number, last: boolean, payload: Uint8Array): Uint8Array {
  const frame = new Uint8Array(HEADER + payload.length);
  frame.set([0x47, 0x44, 0x46, 0x31, 1, last ? 1 : 0], 0);
  const view = new DataView(frame.buffer);
  view.setUint32(6, seq, true);
  view.setUint32(10, total, true);
  const digest = crc(crc(0, frame.subarray(0, 14)), payload);
  view.setUint32(14, digest, true);
  frame.set(payload, HEADER);
  return frame;
}

/** The engine-shaped rejection `frames.ts` throws; `code` and `messageKey` are one string here. */
interface Refusal {
  code: string;
  messageKey: string;
  context?: string;
}

/** Runs `body` with every invoke routed to `handler`, restoring the seam afterwards. */
async function withInvoke(
  handler: (cmd: string, args: Record<string, unknown>) => unknown,
  body: () => Promise<void>,
): Promise<void> {
  // The bridge is read off `window` at call time, so the test replaces it rather than the module.
  // Node has no `window` at all — hence the create-and-restore below instead of a plain assignment,
  // and why this file never imports `@tauri-apps/api/core`'s helpers that assume a webview.
  const host = globalThis as unknown as { window?: Record<string, unknown> };
  const previous = host.window;
  const win: Record<string, unknown> = { ...(previous ?? {}) };
  win.__TAURI_INTERNALS__ = {
    invoke: (cmd: string, args?: Record<string, unknown>) => handler(cmd, args ?? {}),
  };
  host.window = win;
  try {
    await body();
  } finally {
    if (previous === undefined) delete host.window;
    else host.window = previous;
  }
}

/** Captures the refusal `promise` rejects with, asserting it is engine-shaped rather than an Error. */
async function refusalOf(promise: Promise<unknown>): Promise<Refusal> {
  try {
    await promise;
  } catch (error) {
    const refusal = error as Refusal;
    assert.equal(typeof refusal.code, 'string', 'refusal carries a code');
    assert.equal(
      refusal.messageKey,
      refusal.code,
      'a lane refusal uses code == messageKey, like every other refusal in the engine',
    );
    return refusal;
  }
  assert.fail('expected a refusal');
}

/** Splits `body` into `chunkSize` frames and answers `repo_frame_chunk` from the table. */
function parked(
  body: Uint8Array,
  chunkSize: number,
  overrides: { token?: string; mutate?: (frame: Uint8Array, seq: number) => void } = {},
): { id: string; chunks: number; bytes: number; frames: Uint8Array[] } {
  const chunks = Math.ceil(body.length / chunkSize);
  const frames: Uint8Array[] = [];
  for (let seq = 0; seq < chunks; seq += 1) {
    const payload = body.subarray(seq * chunkSize, Math.min((seq + 1) * chunkSize, body.length));
    const frame = encode(seq, chunks, seq === chunks - 1, payload);
    if (overrides.mutate) overrides.mutate(frame, seq);
    frames.push(frame);
  }
  return { id: overrides.token ?? '7', chunks, bytes: body.length, frames };
}

function descriptor(entry: { id: string; chunks: number; bytes: number }): Record<string, unknown> {
  return { [HANDOFF_FIELD]: { id: entry.id, chunks: entry.chunks, bytes: entry.bytes } };
}

test('the marker key is the one the engine writes', () => {
  // `core/src/api/frames.rs` renames the descriptor field through a serde attribute and pins it
  // to `HANDOFF_FIELD` on its side; this is the other half of that pin.
  assert.equal(HANDOFF_FIELD, '__frame');
  assert.equal(HEADER, 18);
});

test('the builder reproduces the committed vectors', () => {
  // Proves the file's own encoder before anything else is allowed to rely on it.
  assert.deepEqual(
    encode(0, 2, false, new Uint8Array([0x00, 0xff, 0x47, 0x44, 0x46, 0x31, 0x10, 0x7f])),
    fromHex(VECTOR_FIRST),
  );
  assert.deepEqual(encode(1, 2, true, new Uint8Array([0x74, 0x61, 0x69, 0x6c])), fromHex(VECTOR_LAST));
  assert.deepEqual(encode(0, 1, true, new TextEncoder().encode('{"ok":true}')), fromHex(VECTOR_SINGLE));
});

test('an ordinary answer comes back as the same object', async () => {
  // Identity, not just equality: the stores downstream compare object references, and a rebuild of
  // every reply would silently change when a component re-renders.
  const answer = { repoId: 'r', changes: [{ path: 'a', stage: 'staged' }] };
  await withInvoke(() => answer, async () => {
    assert.equal(await unwrapAnswer(answer), answer);
  });
});

test('a single-chunk answer encoded by the vectors decodes', async () => {
  await withInvoke(() => fromHex(VECTOR_SINGLE), async () => {
    const entry = { id: '1', chunks: 1, bytes: 11 };
    assert.deepEqual(await unwrapAnswer(descriptor(entry)), { ok: true });
  });
});

test('a parked answer reassembles and frees itself host-side', async () => {
  const source = new TextEncoder().encode(JSON.stringify({ rows: Array.from({ length: 40 }, (_, i) => i) }));
  const entry = parked(source, 32);
  assert.ok(entry.chunks > 2, 'fixture must actually need several frames');
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      assert.equal(cmd, 'repo_frame_chunk');
      assert.equal(args.token, entry.id);
      // Resolve asynchronously: a synchronous stub would let a bug in the ordering pass by accident.
      return Promise.resolve(entry.frames[Number(args.seq)]);
    },
    async () => {
      const answer = await unwrapAnswer<{ rows: number[] }>(descriptor(entry));
      assert.deepEqual(answer.rows, Array.from({ length: 40 }, (_, i) => i));
    },
  );
});

test('the release is a notification, not a second chance to fail', async () => {
  const source = new TextEncoder().encode('{"n":1}');
  const entry = parked(source, 4);
  let released: unknown = null;
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') {
        released = args.token;
        return Promise.reject(new Error('transport closed'));
      }
      return Promise.resolve(entry.frames[Number(args.seq)]);
    },
    async () => {
      // A failed housekeeping call must not replace a good answer with an error about housekeeping.
      assert.deepEqual(await unwrapAnswer(descriptor(entry)), { n: 1 });
      // Fire-and-forget means the rejection lands after the answer: give it a turn.
      await new Promise((resolve) => setTimeout(resolve, 0));
      assert.equal(released, entry.id);
    },
  );
});

test('a refused assembly still releases its bytes', async () => {
  // The retry that follows a refusal is the common case, and it must not compete with the bytes
  // the refusal just discarded.
  const source = new TextEncoder().encode('{"n":1}');
  const entry = parked(source, 4);
  const releases: unknown[] = [];
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') {
        releases.push(args.token);
        return null;
      }
      return Promise.reject({ code: 'frame.expired', messageKey: 'frame.expired' });
    },
    async () => {
      const refusal = await refusalOf(unwrapAnswer(descriptor(entry)));
      assert.equal(refusal.code, 'frame.expired', 'the engine refusal passes through unchanged');
      await new Promise((resolve) => setTimeout(resolve, 0));
      assert.deepEqual(releases, [entry.id]);
    },
  );
});

test('all three binary reply shapes are the same frame', async () => {
  // The text-only invoke path answers a `Vec<u8>` as a JSON array of numbers, so accepting only
  // `ArrayBuffer` would make the same build work on Windows and refuse on macOS.
  const source = new TextEncoder().encode('{"shape":"checked"}');
  const entry = parked(source, 5);
  const forms: Array<[string, (bytes: Uint8Array) => unknown]> = [
    ['ArrayBuffer', (bytes) => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)],
    ['ArrayBufferView', (bytes) => new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)],
    ['number[]', (bytes) => Array.from(bytes)],
  ];
  for (const [name, shape] of forms) {
    await withInvoke(
      (cmd, args) => {
        if (cmd === 'repo_frame_release') return null;
        return Promise.resolve(shape(entry.frames[Number(args.seq)]));
      },
      async () => {
        assert.deepEqual(await unwrapAnswer(descriptor(entry)), { shape: 'checked' }, name);
      },
    );
  }
});

test('a view into a larger buffer reads only its own bytes', async () => {
  // Proves the `byteOffset`/`byteLength` handling: without it, the frame would start at the
  // padding and read as the wrong magic.
  const source = new TextEncoder().encode('{"offset":true}');
  const entry = parked(source, 6);
  const padded = entry.frames.map((frame) => {
    const box = new Uint8Array(frame.length + 9);
    box.fill(0xa5);
    box.set(frame, 4);
    return new Uint8Array(box.buffer, 4, frame.length);
  });
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      return Promise.resolve(padded[Number(args.seq)]);
    },
    async () => {
      assert.deepEqual(await unwrapAnswer(descriptor(entry)), { offset: true });
    },
  );
});

test('a torn transfer is refused instead of rendered', async () => {
  // The descriptor promises more bytes than arrive. Length is checked before parsing, so the user
  // gets a retry rather than half a diff that looks like a whole one.
  const source = new TextEncoder().encode('{"a":1,"b":2}');
  const entry = parked(source, 6);
  entry.bytes += 4;
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      return Promise.resolve(entry.frames[Number(args.seq)]);
    },
    async () => {
      const refusal = await refusalOf(unwrapAnswer(descriptor(entry)));
      assert.equal(refusal.code, 'frame.truncated');
    },
  );
});

test('a damaged frame is refused on its checksum, not assembled', async () => {
  const source = new TextEncoder().encode('{"trust":"verify"}');
  const entry = parked(source, 6, {
    mutate: (frame, seq) => {
      if (seq === 1) frame[frame.length - 1] ^= 0xff;
    },
  });
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      return Promise.resolve(entry.frames[Number(args.seq)]);
    },
    async () => {
      const refusal = await refusalOf(unwrapAnswer(descriptor(entry)));
      assert.equal(refusal.code, 'frame.checksum');
    },
  );
});

test('a stub, a foreign body, and a newer format each name themselves', async () => {
  // The two refusals are different diagnoses with different fixes, so the order of the checks is
  // part of the contract: a body shorter than a header cannot be anything yet (truncated), while
  // one long enough to have a header that does not open with the magic is a different protocol
  // entirely (not_a_frame). The foreign fixture is therefore 26 bytes, not a short JSON snippet —
  // a short one *is* a stub, and asserting the other code for it would pin the wrong order.
  const cases: Array<[string, Uint8Array, string]> = [
    ['stub', new Uint8Array([0x47, 0x44, 0x46]), 'frame.truncated'],
    ['foreign', new TextEncoder().encode('{"ok":true,"padding":"x"}'), 'frame.not_a_frame'],
  ];
  for (const [name, bytes, code] of cases) {
    const entry = { id: '3', chunks: 1, bytes: 9 };
    await withInvoke(
      (cmd) => {
        if (cmd === 'repo_frame_release') return null;
        return Promise.resolve(bytes);
      },
      async () => {
        const refusal = await refusalOf(unwrapAnswer(descriptor(entry)));
        assert.equal(refusal.code, code, name);
      },
    );
  }
  const newer = fromHex(VECTOR_SINGLE);
  newer[4] = 2;
  const entry = { id: '3', chunks: 1, bytes: 11 };
  await withInvoke(
    (cmd) => {
      if (cmd === 'repo_frame_release') return null;
      return Promise.resolve(newer);
    },
    async () => {
      const refusal = await refusalOf(unwrapAnswer(descriptor(entry)));
      assert.equal(refusal.code, 'frame.version');
      assert.equal(refusal.context, '2');
    },
  );
});

test('a frame out of order or from another message is refused', async () => {
  // Assembly is index-addressed, so a hole stays a hole; a frame that answers a different `seq`
  // than it was asked for means the two ends are reading two different messages.
  const source = new TextEncoder().encode('{"order":"matters"}');
  const entry = parked(source, 6);
  const swapped = [entry.frames[1], entry.frames[0]];
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      return Promise.resolve(swapped[Number(args.seq)]);
    },
    async () => {
      const refusal = await refusalOf(unwrapAnswer(descriptor(entry)));
      assert.equal(refusal.code, 'frame.count');
    },
  );
});

test('a descriptor that cannot describe a transfer is refused, not treated as an answer', async () => {
  // Returning the object unchanged would hand a component `{ __frame: … }` as its diff.
  const broken: Array<[string, unknown]> = [
    ['no chunks', { [HANDOFF_FIELD]: { id: '1', bytes: 4 } }],
    ['zero chunks', { [HANDOFF_FIELD]: { id: '1', chunks: 0, bytes: 4 } }],
    ['negative length', { [HANDOFF_FIELD]: { id: '1', chunks: 1, bytes: -1 } }],
    ['numeric id', { [HANDOFF_FIELD]: { id: 7, chunks: 1, bytes: 4 } }],
    ['empty token', { [HANDOFF_FIELD]: { id: '', chunks: 1, bytes: 4 } }],
  ];
  for (const [name, reply] of broken) {
    await withInvoke(
      (cmd) => {
        if (cmd === 'repo_frame_release') return null;
        return Promise.resolve(new Uint8Array());
      },
      async () => {
        const refusal = await refusalOf(unwrapAnswer(reply));
        assert.ok(refusal.code.startsWith('frame.'), `${name}: ${refusal.code}`);
      },
    );
  }
});

test('one transfer keeps two pulls in flight and no more', async () => {
  // The width is a published design number (DESIGN.md 4.12.3), so a decoder that pulled all
  // 8 frames at once would be holding eight 1 MiB buffers for one answer the user reads once.
  // The body is JSON because a parked answer is a *serialized* answer (DESIGN.md 4.10): the host
  // measures bytes of text, so a fixture that is not text would test a lane that does not exist.
  const source = new TextEncoder().encode(JSON.stringify({ pad: 'x'.repeat(388) }));
  const entry = parked(source, 50);
  assert.equal(entry.chunks, 8);
  let live = 0;
  let peak = 0;
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      live += 1;
      peak = Math.max(peak, live);
      return new Promise((resolve) => {
        setTimeout(() => {
          live -= 1;
          resolve(entry.frames[Number(args.seq)]);
        }, 1);
      });
    },
    async () => {
      const answer = await unwrapAnswer<{ pad: string }>(descriptor(entry));
      assert.equal(answer.pad.length, 388);
      assert.equal(peak, 2);
    },
  );
});

test('two transfers share four window-wide pulls', async () => {
  // Per-transfer width alone would let N open panes demand 2N simultaneous frame copies in a host
  // that serializes them; the global ceiling is what the spec's 「全局读线程数」 clause is for.
  const body = JSON.stringify({ pad: 'y'.repeat(388) });
  const make = (token: string) => parked(new TextEncoder().encode(body), 50, { token });
  const first = make('11');
  const second = make('22');
  let live = 0;
  let peak = 0;
  await withInvoke(
    (cmd, args) => {
      if (cmd === 'repo_frame_release') return null;
      live += 1;
      peak = Math.max(peak, live);
      const frames = args.token === first.id ? first.frames : second.frames;
      return new Promise((resolve) => {
        setTimeout(() => {
          live -= 1;
          resolve(frames[Number(args.seq)]);
        }, 1);
      });
    },
    async () => {
      const [a, b] = await Promise.all([
        unwrapAnswer<{ pad: string }>(descriptor(first)),
        unwrapAnswer<{ pad: string }>(descriptor(second)),
      ]);
      assert.equal(a.pad.length, 388);
      assert.equal(b.pad.length, 388);
      assert.ok(peak <= 4, `global pulls in flight reached ${peak}`);
      // Both transfers kept their own share, so neither starved the other to zero.
      assert.ok(peak >= 2);
    },
  );
});
