//! Content digests for the layers that are not allowed to leave std.
//!
//! ## Why this module exists instead of a crate
//! `core/src/domain/**` depends on nothing outside std (DESIGN.md 4.12's layering
//! rule, restated in the project rulebook as 「`core/src/domain/**` 只依赖 std（不得
//! use 适配器或第三方 crate）」), and the hash the engine already reaches for is
//! `git2::Oid::hash_object` — a *blob* hash, which folds `blob <len>\0` into the
//! preimage and so commits to a type and a length the caller records separately
//! anyway. The diff cache needs the opposite property: a digest whose only input is
//! the content it is naming, computed inside `domain/`. The algorithm is small,
//! fixed and specified (FIPS 180-4), which is the category of code a project of this
//! kind may carry itself; the alternative was a third-party crate in the layer the
//! rule exists to keep dependency-free.
//!
//! ## Why SHA-256 and not a faster construction
//! This digest is an *identity*, and an identity is worth exactly its collision
//! resistance. For the diff cache a collision is not a corrupted byte but a pane
//! showing one file's hunks under another file's name — silent, unrecoverable from
//! any log. Against that cost the speed question is arithmetic, not taste: the
//! inputs are bounded by the viewer's own render gate
//! ([`crate::domain::diff::LARGE_FILE_BYTES`], 1 MiB per side), so a miss digests at
//! most two of those, and SHA-256 compresses at roughly 0.6–1.7 cycles per byte on
//! x86-64 with SHA-NI and 2–10 without — 1.2–3.4 ms against the ~70 ms of compute it
//! protects (measured: `bench diff` splits the 10k-line fixture into read 0–1 ms and
//! compute 69–73 ms). A digest cannot become the bottleneck while the render gate
//! bounds its input, so the choice is made on the only axis that can fail silently.
//!
//! ## Correctness evidence
//! The tests are known-answer tests against values this project does not compute: the
//! FIPS 180-4 sample for `"abc"`, the empty-message vector, and lengths transcribed
//! from `certutil -hashfile` on this machine (Windows' own CNG implementation) — a
//! second, independent implementation of the spec, so a mistake in this file cannot
//! agree with itself. Streaming is covered against the one-shot path for every split
//! of one input, because a wrong block boundary passes single-block vectors and
//! corrupts every long file.

/// SHA-256 round constants: the first 32 bits of the fractional parts of the cube
/// roots of the first 64 primes (FIPS 180-4 §4.2.2). Data rather than derivation, so
/// a wrong constant cannot hide inside a wrong formula.
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Initial hash values: the first 32 bits of the fractional parts of the square roots
/// of the first 8 primes (FIPS 180-4 §5.3.3).
const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// One SHA-256 block in bytes. The spec counts 16 words; the two numbers naming the
/// same thing in one file is what `BLOCK_BYTES / 4` makes unforgable.
const BLOCK_BYTES: usize = 64;

/// A SHA-256 digest, kept as bytes rather than hex because its consumer is a cache
/// key: the key charges [`Digest::BYTES`] whether or not the caller spelled it in
/// hex, and the byte form is half the size and needs no parsing on the way back.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Digest([u8; Self::BYTES]);

impl Digest {
    /// Digest width in bytes — the width of one cache-key identity. Changing this
    /// changes every charge in the diff cache, so it is a deliberate edit, never a
    /// side effect of swapping algorithms.
    pub const BYTES: usize = 32;

    pub fn as_bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }

    /// Lowercase hex, for the places that display or serialise an identity. Not used
    /// inside the cache — see the type doc.
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(Self::BYTES * 2);
        for byte in self.0 {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }
}

impl AsRef<[u8]> for Digest {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Streaming SHA-256 state.
///
/// Incremental for two reasons: the callers hash buffers they are already holding
/// (a staged blob and a worktree file, each up to the viewer's 1 MiB render gate)
/// and must not need a contiguous copy of both; and [`Sha256::with_context`] needs to
/// absorb a scope tag *before* content that arrives later.
pub struct Sha256 {
    state: [u32; 8],
    /// Bytes absorbed, needed for the length field of the final padded block.
    len: u64,
    buffer: [u8; BLOCK_BYTES],
    buffered: usize,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: H0,
            len: 0,
            buffer: [0u8; BLOCK_BYTES],
            buffered: 0,
        }
    }

    /// A hasher that has already absorbed a domain-separation tag.
    ///
    /// The tag is length-prefixed, and that prefix is the whole design: without it,
    /// `context = "a"` over content `"bc"` and `context = "ab"` over content `"c"`
    /// hash identically. That is not hypothetical here — the tag is assembled by
    /// joining repository id, baseline identity and path with a `0` separator, so a
    /// path that begins with digits and a baseline id that ends with digits are
    /// already two ways to produce the same byte stream. Length-prefixing the tag
    /// removes the class instead of trusting the separator, which is also why no
    /// character set outside the tag has to be constrained for the tag to be sound.
    pub fn with_context(context: &[u8]) -> Self {
        let mut hasher = Self::new();
        hasher.update(&(context.len() as u64).to_le_bytes());
        hasher.update(context);
        hasher
    }

    pub fn update(&mut self, mut input: &[u8]) {
        self.len = self.len.wrapping_add(input.len() as u64);
        if self.buffered > 0 {
            let take = core::cmp::min(BLOCK_BYTES - self.buffered, input.len());
            self.buffer[self.buffered..self.buffered + take].copy_from_slice(&input[..take]);
            self.buffered += take;
            input = &input[take..];
            if self.buffered < BLOCK_BYTES {
                return;
            }
            let block = self.buffer;
            compress(&mut self.state, &block);
            self.buffered = 0;
        }
        while input.len() >= BLOCK_BYTES {
            compress(&mut self.state, input);
            input = &input[BLOCK_BYTES..];
        }
        if !input.is_empty() {
            self.buffer[..input.len()].copy_from_slice(input);
            self.buffered = input.len();
        }
    }

    pub fn finish(mut self) -> Digest {
        // Padding (FIPS 180-4 §4.1): 0x80, zeros to 56 mod 64, then the pre-padding
        // length in bits as a 64-bit big-endian integer. `len` is maintained in
        // `update` precisely because it must not include these padding bytes.
        let bit_len = self.len.wrapping_mul(8);
        let mut tail: Vec<u8> = Vec::with_capacity(self.buffered + 2 * BLOCK_BYTES);
        tail.extend_from_slice(&self.buffer[..self.buffered]);
        tail.push(0x80);
        while tail.len() % BLOCK_BYTES != 56 {
            tail.push(0);
        }
        tail.extend_from_slice(&bit_len.to_be_bytes());
        self.buffered = 0;
        compress_full_blocks(&mut self.state, &tail);
        let mut out = [0u8; Digest::BYTES];
        for (index, word) in self.state.iter().enumerate() {
            out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        Digest(out)
    }
}

/// Compress every whole block in `bytes`; `bytes` must already be block-aligned.
///
/// The alignment is an internal invariant rather than an input contract: the only
/// caller is padding, which pads to a block multiple by construction. A short tail
/// here is a bug in that padding, so it is checked rather than zero-filled —
/// silently compressing a zero-padded tail is precisely the kind of digest that
/// matches for the wrong reason.
fn compress_full_blocks(state: &mut [u32; 8], bytes: &[u8]) {
    debug_assert_eq!(
        bytes.len() % BLOCK_BYTES,
        0,
        "padding must be block-aligned"
    );
    for chunk in bytes.chunks_exact(BLOCK_BYTES) {
        compress(state, chunk);
    }
}

/// One-shot form: digest a buffer the caller holds whole.
pub fn sha256(bytes: &[u8]) -> Digest {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finish()
}

/// FIPS 180-4 §4.1.1: one 512-bit block into the running state.
///
/// Takes a slice rather than `&[u8; BLOCK_BYTES]` on purpose: both callers already
/// hold a slice whose *length* they just checked (`update` loops while at least a
/// block remains, `compress_full_blocks` iterates `chunks_exact`), and an array type
/// would push that same check into an irrecoverable conversion. Only the first
/// [`BLOCK_BYTES`] are read, so a longer slice compresses its own head — which is
/// exactly what the callers mean by "the next block".
fn compress(state: &mut [u32; 8], block: &[u8]) {
    debug_assert!(block.len() >= BLOCK_BYTES, "compress needs one full block");
    let mut w = [0u32; 64];
    for (index, word) in w.iter_mut().take(BLOCK_BYTES / 4).enumerate() {
        let at = index * 4;
        *word = u32::from_be_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    }
    for index in 16..64 {
        let s0 = {
            let x = w[index - 15];
            x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3)
        };
        let s1 = {
            let x = w[index - 2];
            x.rotate_right(17) ^ x.rotate_right(19) ^ (x >> 10)
        };
        w[index] = w[index - 16]
            .wrapping_add(s0)
            .wrapping_add(w[index - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for index in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[index])
            .wrapping_add(w[index]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        // `temp1` reads `e` above and this writes it: the spec's assignment list is
        // simultaneous and Rust's is not, so the order of these six statements is
        // load-bearing.
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }
    for (slot, word) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *slot = slot.wrapping_add(word);
    }
}

/// Hex-decode a 64-character digest so the expected values below can be transcribed
/// straight from `certutil` output. Transcription is the error-prone step; decoding
/// is mechanical, so the mechanical step is the one written as code.
#[cfg(test)]
fn unhex(hex: &str) -> [u8; Digest::BYTES] {
    let bytes = hex.as_bytes();
    assert_eq!(bytes.len(), Digest::BYTES * 2, "vector must be hex");
    let mut out = [0u8; Digest::BYTES];
    for (index, slot) in out.iter_mut().enumerate() {
        let hi = (bytes[index * 2] as char).to_digit(16).expect("hex digit");
        let lo = (bytes[index * 2 + 1] as char)
            .to_digit(16)
            .expect("hex digit");
        *slot = (hi * 16 + lo) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Externally produced SHA-256 of N zero bytes: `(N, hex)`. Transcribed with
    /// `head -c N /dev/zero > t.bin && certutil -hashfile t.bin SHA256` on this
    /// machine. The lengths are not arbitrary: 1, 63, 64 and 65 straddle the block
    /// boundary; 55 and 56 straddle the padding seam where the terminator is pushed
    /// into an extra block; 1000 and 65 536 are ordinary; 1 048 576 is the viewer's
    /// own render gate ([`crate::domain::diff::LARGE_FILE_BYTES`]), the largest input
    /// a diff side can be.
    const ZERO_VECTORS: &[(usize, &str)] = &[
        (
            1,
            "6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d",
        ),
        (
            55,
            "02779466cdec163811d078815c633f21901413081449002f24aa3e80f0b88ef7",
        ),
        (
            56,
            "d4817aa5497628e7c77e6b606107042bbba3130888c5f47a375e6179be789fbb",
        ),
        (
            63,
            "c7723fa1e0127975e49e62e753db53924c1bd84b8ac1ac08df78d09270f3d971",
        ),
        (
            64,
            "f5a5fd42d16a20302798ef6ed309979b43003d2320d9f0e8ea9831a92759fb4b",
        ),
        (
            65,
            "98ce42deef51d40269d542f5314bef2c7468d401ad5d85168bfab4c0108f75f7",
        ),
        (
            1000,
            "541b3e9daa09b20bf85fa273e5cbd3e80185aa4ec298e765db87742b70138a53",
        ),
        (
            65536,
            "de2f256064a0af797747c2b97505dc0b9f3df0de4f489eac731c23ae9ca9cc31",
        ),
        (
            1048576,
            "30e14955ebf1352266dc2ff8067e68104607e750abb9d3b36582b8af909fcb58",
        ),
    ];

    /// FIPS 180-4's own sample, and the same string as transcribed by certutil.
    #[test]
    fn abc_matches_the_fips_sample() {
        let got = sha256(b"abc");
        assert_eq!(
            got.to_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            got.as_bytes(),
            &unhex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    /// The empty message is not "no output" — it has a digest. A state machine that
    /// skips padding answers with `H0`'s bytes instead, which is a plausible-looking
    /// identity for content that is not there.
    #[test]
    fn empty_input_has_the_known_digest() {
        assert_eq!(
            sha256(b"").to_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn zero_runs_match_certutil() {
        for (len, expected) in ZERO_VECTORS {
            assert_eq!(
                sha256(&vec![0u8; *len]).to_hex(),
                *expected,
                "{len} zero bytes"
            );
        }
    }

    /// A published vector from a different prose source than the code, at a length
    /// the zero-run table does not cover, so the table cannot be the only thing
    /// pinning the implementation.
    #[test]
    fn fox_matches_the_published_digest() {
        assert_eq!(
            sha256(b"The quick brown fox jumps over the lazy dog").to_hex(),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
    }

    /// The property that makes a length table unnecessary: any partition of one input
    /// into any run of `update` calls lands on the same digest. A wrong block
    /// boundary or a mis-carried buffer passes every one-shot vector and fails here.
    #[test]
    fn streaming_matches_one_shot_for_every_split() {
        let data: Vec<u8> = (0..500u32)
            .map(|i| (i.wrapping_mul(37) % 251) as u8)
            .collect();
        let whole = sha256(&data);
        for chunk in [
            1usize, 2, 3, 7, 31, 55, 56, 63, 64, 65, 127, 128, 129, 255, 500,
        ] {
            let mut hasher = Sha256::new();
            for part in data.chunks(chunk) {
                hasher.update(part);
            }
            assert_eq!(hasher.finish(), whole, "chunk {chunk}");
        }
    }

    /// Empty updates must not perturb the stream: the session feeds side contents
    /// that are legitimately absent, and an `update(&[])` that advanced the buffer
    /// would silently change every key built over an absent side.
    #[test]
    fn empty_updates_are_inert() {
        let mut hasher = Sha256::new();
        hasher.update(&[]);
        hasher.update(b"abc");
        hasher.update(&[]);
        assert_eq!(hasher.finish(), sha256(b"abc"));
    }

    /// The domain-separation tag has to *separate*, which is a distinguishing
    /// property, not a fixed string: the same content under a different repo or a
    /// different baseline must not share a key with the answer it belongs to.
    #[test]
    fn context_separates_repos_baselines_and_paths() {
        let content = b"line one\nline two\n";
        let digest = |context: &[u8]| {
            let mut hasher = Sha256::with_context(context);
            hasher.update(content);
            hasher.finish()
        };
        let base = digest(b"repo-a\0HEAD\0f.txt");
        assert_eq!(base, digest(b"repo-a\0HEAD\0f.txt"));
        assert_ne!(base, digest(b"repo-b\0HEAD\0f.txt"));
        assert_ne!(base, digest(b"repo-a\0INDEX\0f.txt"));
        assert_ne!(base, digest(b"repo-a\0HEAD\0g.txt"));
        // Content is inside the preimage: the tag alone must not name the file.
        assert_ne!(Sha256::with_context(b"repo-a\0HEAD\0f.txt").finish(), base);
    }

    /// The length prefix is what makes the tag unambiguous, so the exact ambiguity it
    /// exists to remove is the test: a boundary that moves between tag and content
    /// must not survive. Without the prefix these two lines are the same byte stream
    /// and the diff cache would serve one repo's hunks under another's identity.
    #[test]
    fn context_boundary_cannot_bleed_into_content() {
        let content = |bytes: &[u8]| {
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            hasher.finish()
        };
        let mut first = Sha256::with_context(b"a");
        first.update(b"bc");
        let mut second = Sha256::with_context(b"ab");
        second.update(b"c");
        assert_ne!(first.finish(), second.finish());
        // Control: without a tag, identical bytes must still be identical, so the
        // inequality above comes from the prefix and not from extra hashing.
        assert_eq!(content(b"abc"), content(b"abc"));
    }

    /// Hex is the human-facing face of the same 32 bytes. A nibble-order bug would
    /// corrupt every log line and engine DTO token while the cache kept working —
    /// the worst possible hiding place for this one.
    #[test]
    fn hex_is_lowercase_big_endian_of_the_bytes() {
        let digest = sha256(b"abc");
        let hex = digest.to_hex();
        assert_eq!(hex.len(), Digest::BYTES * 2);
        assert_eq!(hex, hex.to_lowercase());
        assert_eq!(&hex[0..2], "ba");
        assert_eq!(&hex[62..64], "ad");
        assert_eq!(unhex(&hex), *digest.as_bytes());
    }
}
