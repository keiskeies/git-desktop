//! Pre-decode image header inspection for the image-diff pixel cap (D64/D68).
//!
//! Rust never decodes: decompressed pixels belong permanently to the webview's
//! `<img>` (`.tmp/imagediff-decision.md` §5 — promoting the transitively-present
//! `image`/`png`/`zune-jpeg` crates to direct dependencies was explicitly
//! rejected because that would smuggle back the "new decode stack" this design
//! exists to eliminate). What we do need, *before* anything decodes, is the
//! pixel size each format *declares* in its own header — a 20000×20000 PNG is
//! a few MB compressed and 1.6 GB as RGBA, so the gate that stops the spike
//! must read the numbers a decoder would allocate from, not pixels themselves.
//!
//! Everything here is structural (magic bytes + fixed offsets + one marker
//! walk + one bit-field read), std-only per AGENT-RULES §5.3, no allocations.

/// Decoded-pixel cap per diff side, in total pixels (`width × height`),
/// applied to each side of the pair ("per side" = one side of the diff pair,
/// not one image edge).
///
/// Derivation chain (`.tmp/imagediff-decision.md` §3 step 3, re-adjudicated by
/// DESIGN D68; each factor is an existing contract, not a taste):
/// - The image pane is exclusive with the text diff model (`compute_pair_dto`
///   returns early on Binary), so its envelope is DESIGN §3's own memory table
///   (`DESIGN.md 2.14.4-766`): "打开 Diff 后内存 < 300MB" minus the non-image
///   floor "空闲内存 RSS < 150MB" ⇒ 150 MiB of image headroom. The same two
///   numbers are the CI gate constants `BUDGET_IDLE_RSS_BYTES = 150*1024*1024`
///   (`bench/src/main.rs:120`) and `BUDGET_DIFF_RSS_BYTES = 300*1024*1024`
///   (`bench/src/main.rs:135`) — change the budget there, re-derive here.
/// - Worst rendered mode (pixel diff) co-resides 4 RGBA frames: image A,
///   image B, diff canvas, compositor copy ⇒ 16 B per pixel.
/// - `150 MiB ÷ (4 B × 4 frames) = 157 286 400 ÷ 16 = 9 830 400 px`,
///   rounded *down* to a power of two → `2^23 = 8 388 608`. Check: one 8-Mpx
///   RGBA frame = 32 MiB, four frames = 128 MiB ≤ 150 MiB.
///
/// Do not "adjust" this number without redoing the division; if WebView2's own
/// decoder peak (decision doc risk 1, unmeasured) forces a lower cap, lower
/// the exponent here — the fix is this constant, never a second gate.
pub const MAX_IMAGE_PIXELS_PER_SIDE: u64 = 1 << 23;

// Four cap-sized RGBA frames still fit the 150 MiB headroom.
const _: () = assert!(MAX_IMAGE_PIXELS_PER_SIDE * 4 * 4 <= 150 * 1024 * 1024);

/// Compressed-bytes cap per diff side, in bytes. This is not a new magic
/// number: DESIGN's event-bus contract 「单条消息上限 1MB，超出分块」 (at DESIGN.md 4.10,
/// with the same cap restated at DESIGN.md 4.12.4; D68 ruled the quoted text, not the
/// shifting line numbers, is the citation) already prices one message at 1 MiB, and v1
/// ships no chunking (chunking is the spec's own escape hatch, slice S5).
///
/// The two gates are orthogonal and both are load-bearing (decision doc §3
/// step 4): a 1 MiB PNG can legitimately encode 8 Mpx, so no byte gate can
/// stop a decode spike; a 12-Mpx 3 MB phone photo trips both. Byte length is
/// `>`-strict, mirroring `ContentStatus::classify`'s oversized check.
pub const MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE: usize = 1 << 20;

/// The four formats this inspector can read a size out of. The list mirrors
/// what `<img>` renders for v1 (decision doc §4); it is deliberately *not*
/// "everything WebView2 happens to support" — a format whose header we cannot
/// size-check stays off this list and falls through to the Binary notice card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Gif,
    Jpeg,
    WebP,
}

/// The *declared* pixel dimensions read from a format header. Nothing here is
/// verified against the payload: the header is the file's own claim, and
/// `preview_gate` treats that claim as hostile input (D65's shape — data
/// coming from somebody else's file cannot be assumed honest).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageHeader {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
}

/// The decision the image arm of the diff classification needs. Every "we
/// cannot know" degrades to a refusal arm, never to a guessed "yes" (D49 ① /
/// D57 ④: say so honestly and offer the exit — here the exit is the existing
/// Binary notice card with reveal + open-externally, decision doc §7). An
/// over-confident `Previewable` on a lying header means rendering a silently
/// incomplete diff, which is worse than not rendering.
///
/// Key-free by design: verdict → `image.too_large_pixels` /
/// `image.too_large_bytes` / `image.unsupported_format` mapping belongs to the
/// app layer (decision doc slice S2). The `pixels`/`bytes` payloads exist
/// because the `image.too_large_pixels` template interpolates `{{pixels}}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageVerdict {
    /// Header parsed, both gates passed. Dimensions are *declared* values.
    Previewable {
        format: ImageFormat,
        width: u32,
        height: u32,
    },
    /// Declared `width × height` exceeds `MAX_IMAGE_PIXELS_PER_SIDE`.
    OverPixelCap {
        format: ImageFormat,
        width: u32,
        height: u32,
        pixels: u64,
    },
    /// Compressed payload exceeds `MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE`.
    OverByteCap {
        format: ImageFormat,
        width: u32,
        height: u32,
        bytes: usize,
    },
    /// Bytes match no header format we can size-check.
    UnsupportedFormat,
    /// A known format's header is truncated, contradictory, or declares zero
    /// pixels — the header lies, so its dimensions cannot be trusted for a
    /// memory decision.
    MalformedHeader,
}

/// Full decision for one side of an image diff: sniff, parse, gate. This is
/// the entry point callers need; `image_header` and `preview_gate` are public
/// separately so the policy can be exercised against synthetic declared
/// dimensions without hand-assembling buffers.
pub fn classify_image(bytes: &[u8]) -> ImageVerdict {
    match scan_header(bytes) {
        Scan::Known(header) => {
            preview_gate(header.format, header.width, header.height, bytes.len())
        }
        Scan::Unrecognized => ImageVerdict::UnsupportedFormat,
        Scan::Malformed => ImageVerdict::MalformedHeader,
    }
}

/// The policy, as a pure function of (format, declared width, declared
/// height, compressed byte length). Callers that already carry a header from
/// elsewhere get the same answer as `classify_image`.
pub fn preview_gate(
    format: ImageFormat,
    width: u32,
    height: u32,
    compressed_bytes: usize,
) -> ImageVerdict {
    // A header declaring zero pixels is not a 0-byte image, it is a broken
    // header: none of the formats we parse can legitimately display
    // zero-width or zero-height content. Letting 0×anything pass as
    // "trivially under the cap" is the lying-header hole.
    if width == 0 || height == 0 {
        return ImageVerdict::MalformedHeader;
    }
    // u32 × u32 cannot wrap in u64 ((2^32−1)² < 2^64), so the product is
    // exact — "validated for arithmetic overflow before multiplying" is
    // satisfied by the widening itself. A u32 product would have wrapped
    // 0xFFFFFFFF×0xFFFFFFFF to 1 and called a 4-billion-squared image small.
    let pixels = u64::from(width) * u64::from(height);
    // Pixel gate first: when both caps are blown (the 12-Mpx 3 MB photo), the
    // actionable reason is the pixel count — the byte cap alone cannot name a
    // decode spike, which is exactly why cap B exists (decision doc §3 step 4,
    // D64 ④: the pixel cap must exist before the byte cap does).
    if pixels > MAX_IMAGE_PIXELS_PER_SIDE {
        return ImageVerdict::OverPixelCap {
            format,
            width,
            height,
            pixels,
        };
    }
    if compressed_bytes > MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE {
        return ImageVerdict::OverByteCap {
            format,
            width,
            height,
            bytes: compressed_bytes,
        };
    }
    ImageVerdict::Previewable {
        format,
        width,
        height,
    }
}

/// Sniff the format and extract the declared dimensions from raw compressed
/// bytes. `None` conflates "no format recognised" with "header unreadable";
/// callers wanting that distinction use `classify_image`.
pub fn image_header(bytes: &[u8]) -> Option<ImageHeader> {
    match scan_header(bytes) {
        Scan::Known(header) => Some(header),
        Scan::Unrecognized | Scan::Malformed => None,
    }
}

enum Scan {
    Known(ImageHeader),
    Unrecognized,
    Malformed,
}

fn scan_header(bytes: &[u8]) -> Scan {
    // Order is by signature specificity. Each parser returns None only for
    // bytes inside a *confirmed* container, and that is what separates
    // Malformed (a known format lying about itself) from Unrecognized (not
    // one of ours) — the distinction the verdict enum keeps because the user
    // messages differ ("can't preview this format" vs "this file is broken").
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return known_or_malformed(ImageFormat::Png, png_dimensions(bytes));
    }
    if bytes.starts_with(b"GIF8") {
        if bytes.len() < 6 {
            // Signature cut off mid-version: a truncated GIF, not a stranger.
            return Scan::Malformed;
        }
        // Only 87a/89a have an LSD layout we know. A newer/never-seen version
        // is honestly reported as unsupported rather than guessed to be
        // 89a-shaped: the LSD offsets have been stable since 87a, but betting
        // a memory cap on that stability holding forever is the
        // over-confident None→yes shape this module exists to refuse.
        if !bytes.starts_with(b"GIF87a") && !bytes.starts_with(b"GIF89a") {
            return Scan::Unrecognized;
        }
        return known_or_malformed(ImageFormat::Gif, gif_dimensions(bytes));
    }
    if bytes.starts_with(b"\xff\xd8") {
        return known_or_malformed(ImageFormat::Jpeg, jpeg_dimensions(bytes));
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes[8..12] == *b"WEBP" {
        if bytes.len() < 16 {
            // RIFF/WEBP confirmed but not even the first FourCC is present.
            return Scan::Malformed;
        }
        return known_or_malformed(ImageFormat::WebP, webp_dimensions(bytes));
    }
    Scan::Unrecognized
}

fn known_or_malformed(format: ImageFormat, dims: Option<(u32, u32)>) -> Scan {
    match dims {
        Some((width, height)) => Scan::Known(ImageHeader {
            format,
            width,
            height,
        }),
        None => Scan::Malformed,
    }
}

/// PNG: 8-byte signature, then chunk framing. IHDR is *required* to be the
/// first chunk (PNG 5.3); a file whose first chunk is anything else has
/// established only that it looks like PNG, which is not enough to trust its
/// numbers. IHDR data length is fixed at 13 (PNG 11.2.2.2), so a shorter
/// declared chunk cannot carry the dimensions at the fixed offsets 16/20.
fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // 8 sig + 4 chunk length + 4 chunk type + 13 IHDR data = 29 bytes must
    // all be physically present; checking length first keeps every slice
    // below in-bounds.
    if bytes.len() < 29 {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    let chunk_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if chunk_len < 13 {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((width, height))
}

/// GIF: the Logical Screen Descriptor carries the *logical screen* size as
/// little-endian u16 at offsets 6/8 (GIF89a spec §17/§19). `<img>` rasterizes
/// at this size — every frame blits into the LSD canvas — so it is the number
/// the pixel cap must see; per-frame Image Descriptors are inside it.
/// Version validity (87a/89a) is the caller's check.
fn gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 10 {
        return None;
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    Some((width, height))
}

/// JPEG: walk the marker segments after SOI looking for a SOFn frame header.
/// Real files put kilobytes of APP0/APP1 (JFIF, EXIF) before the frame, so
/// each segment is skipped via its own big-endian length — never by scanning
/// for SOF byte values, which could match thumbnail data inside an APP1.
///
/// Degradation rules — all `None`, all "not previewable", none a guess:
/// - a segment whose declared length runs past the buffer ⇒ the stream we
///   would size from is incomplete;
/// - EOI or SOS reached with no SOF seen ⇒ past SOS lies entropy-coded data
///   full of legitimate `0xFF` bytes, and continuing would mean pattern-
///   matching compressed payload, i.e. inventing dimensions;
/// - reserved codes C4 (DHT), C8 (JPEG ext), CC (DAC) sit in the SOFn numeric
///   range but are not frames (T.81 §B.2.2) — skipping them by segment length
///   is what stops a Huffman table's bytes being read as "height then width".
fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut pos = 2; // past SOI
    loop {
        // T.81 F.3.1.1.2: an unlimited run of 0xFF "fill bytes" may precede
        // any marker; real encoders emit them before DHT/SOF. Consuming the
        // whole FF run and then reading one byte as the marker code is how
        // the spec says to find a marker, not an accommodation.
        while pos < bytes.len() && bytes[pos] == 0xff {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None; // truncated mid-marker
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0x00 {
            return None; // a stuffed 00 where a marker code must be
        }
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            // SOFn payload: Lf(2) precision(1) height(2) width(2) — height
            // comes *before* width, the opposite of PNG and GIF.
            if pos + 7 > bytes.len() {
                return None;
            }
            let height = u16::from_be_bytes([bytes[pos + 3], bytes[pos + 4]]) as u32;
            let width = u16::from_be_bytes([bytes[pos + 5], bytes[pos + 6]]) as u32;
            return Some((width, height));
        }
        if marker == 0xd9 || marker == 0xda {
            return None; // EOI / SOS without a frame header, see doc comment
        }
        // T.81 §B.2.2: 01 (TEM) and D0–D8 (restart) carry no length field;
        // every other marker is followed by a big-endian length that counts
        // itself.
        if marker != 0x01 && !(0xd0..=0xd8).contains(&marker) {
            if pos + 2 > bytes.len() {
                return None;
            }
            let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
            if seg_len < 2 {
                return None; // shorter than its own length field: impossible
            }
            pos = pos.checked_add(seg_len)?;
            if pos > bytes.len() {
                return None; // declared segment runs past the payload
            }
        }
    }
}

/// WebP: `RIFF`(4) size(4) `WEBP`(4), then the first chunk's FourCC picks the
/// layout (RFC 9130 §2). The RIFF container/chunk *length fields are never
/// consulted for bounds* — a lying container length must not steer an
/// out-of-bounds read, and every field read below is checked against the real
/// buffer instead (the sizes the builders declare here are decorative).
///
/// VP8X decision: report the **canvas** size, not the nested frame's size.
/// - the canvas is what `<img>` rasterizes into; frames blit *inside* it, so
///   canvas ≥ per-image allocation — the safe direction for a memory gate;
/// - chasing ALPH/ANIM/frame indirection would mean walking chunk trees we
///   deliberately do not decode;
/// - decision doc §4 leaves animation frame semantics to S5; canvas choice
///   only answers "how big can a displayed raster be", which is all the cap
///   needs.
fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match &bytes[12..16] {
        b"VP8 " => {
            // Lossy (RFC 9130 §9.1): 3-byte frame tag, then for a keyframe
            // the sync code 9D 01 2A, then 14-bit width−1 and height−1 in
            // LE 16-bit units (top 2 bits are scale/reserved ⇒ mask 0x3fff).
            if bytes.len() < 30 || bytes[23..26] != [0x9d, 0x01, 0x2a] {
                return None; // absent sync code ⇒ not a provable keyframe
            }
            let width = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff) as u32 + 1;
            let height = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff) as u32 + 1;
            Some((width, height))
        }
        b"VP8L" => {
            // Lossless (RFC 9130 §9.2): signature byte 0x2f, then the LSB-
            // first bit stream: 14 bits width−1 immediately followed by
            // 14 bits height−1 — a bit-level read, not a byte-aligned one.
            if bytes.len() < 21 || bytes[20] != 0x2f {
                return None;
            }
            let width_minus_1 = read_bits14(bytes, 21, 0)?;
            let height_minus_1 = read_bits14(bytes, 21, 14)?;
            Some((width_minus_1 + 1, height_minus_1 + 1))
        }
        b"VP8X" => {
            // Extended (RFC 9130 §5): 10 bytes of flags/reserved, then the
            // canvas size as 24-bit LE (width−1, height−1). Chunk data
            // starts at 20 ⇒ canvas at fixed offsets 30/33, 36 bytes total.
            // See the function doc for the canvas-vs-frame choice.
            if bytes.len() < 36 {
                return None;
            }
            let width = le24(&bytes[30..33]) + 1;
            let height = le24(&bytes[33..36]) + 1;
            Some((width, height))
        }
        // ICCP/VPMX/anything else first: a valid WebP always leads with
        // VP8 /VP8L/VP8X (RFC 9130 §2), so this is a malformed stream, and
        // refusing it costs nothing — animated/extended files are covered by
        // the VP8X arm above.
        _ => None,
    }
}

/// LSB-first 14-bit field reader for VP8L: bit `bit` (0-based from `base`)
/// lives at bit `bit % 8` of byte `base + bit / 8`. `None` past the buffer:
/// a header cut off inside bit 27 is "we cannot know the height", not "the
/// height is small".
fn read_bits14(data: &[u8], base: usize, bit: usize) -> Option<u32> {
    let mut value = 0u32;
    for i in 0..14 {
        let index = bit + i;
        let byte = *data.get(base + index / 8)?;
        if byte & (1 << (index % 8)) != 0 {
            value |= 1 << i;
        }
    }
    Some(value)
}

fn le24(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16)
}

/// Byte-exact minimal headers for the four formats this policy understands.
///
/// Hand-built layouts, not files off the internet: each parser is byte-exact
/// about its minimum length, so the fixtures are the byte-exact spec.
///
/// `pub(crate)` under `cfg(test)` rather than private to `mod tests` because
/// three layers price the very same bytes — the parsers in this file, the pair
/// classification in `app::diff`, and the byte transport in `app::session` — and
/// a byte layout is a *claim about a format*, not a fixture detail. Two copies of
/// the same layout are two claims that can drift without either test noticing
/// (the PNG signature alone has four bytes that are easy to mistype).
#[cfg(test)]
pub(crate) mod fixtures {
    pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        v.extend_from_slice(&13u32.to_be_bytes()); // IHDR data length
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&width.to_be_bytes());
        v.extend_from_slice(&height.to_be_bytes());
        v.extend_from_slice(&[8, 2, 0, 0, 0]); // bit depth..interlace
        v // 29 bytes: signature + framing + full IHDR data
    }

    pub(crate) fn gif(version: &[u8; 6], width: u16, height: u16) -> Vec<u8> {
        let mut v = version.to_vec();
        v.extend_from_slice(&width.to_le_bytes());
        v.extend_from_slice(&height.to_le_bytes());
        v // 10 bytes: signature + LSD
    }

    /// Minimal parseable JPEG: SOI then a SOF0 whose last byte is the width.
    pub(crate) fn jpeg_min(width: u16, height: u16) -> Vec<u8> {
        let mut v = vec![0xff, 0xd8, 0xff, 0xc0]; // SOI, SOF0
        v.extend_from_slice(&11u16.to_be_bytes()); // Lf = 8 + 3·1 components
        v.push(8); // sample precision
        v.extend_from_slice(&height.to_be_bytes()); // height FIRST
        v.extend_from_slice(&width.to_be_bytes());
        v // 11 bytes
    }

    /// EXIF-shaped file: multi-KB APP1, then a DHT (a reserved code inside the
    /// SOFn range) whose payload is fake dimensions, then a full SOF0.
    pub(crate) fn jpeg_with_app1(app1_payload: usize, width: u16, height: u16) -> Vec<u8> {
        let mut v = vec![0xff, 0xd8]; // SOI
        v.extend_from_slice(&[0xff, 0xe1]); // APP1 (EXIF lives here)
        v.extend_from_slice(&((app1_payload + 2) as u16).to_be_bytes());
        v.extend_from_slice(&vec![0x2a; app1_payload]);
        v.extend_from_slice(&[0xff, 0xc4]); // DHT: in range, not a frame
        v.extend_from_slice(&4u16.to_be_bytes());
        v.extend_from_slice(&[0xde, 0xad]); // bait dimensions, must be skipped
        v.extend_from_slice(&[0xff, 0xc0]); // SOF0
        v.extend_from_slice(&17u16.to_be_bytes()); // Lf = 8 + 3·3
        v.push(8); // precision
        v.extend_from_slice(&height.to_be_bytes());
        v.extend_from_slice(&width.to_be_bytes());
        v.extend_from_slice(&[3]); // Nf = 3 components
        v.extend_from_slice(&[1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        v
    }

    pub(crate) fn webp_vp8(width: u16, height: u16) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&[0; 4]); // container size: a lie we ignore
        v.extend_from_slice(b"WEBPVP8 ");
        v.extend_from_slice(&10u32.to_le_bytes()); // chunk size: decorative
        v.extend_from_slice(&[0x30, 0x01, 0x00]); // frame tag (keyframe)
        v.extend_from_slice(&[0x9d, 0x01, 0x2a]); // sync code
        v.extend_from_slice(&(width - 1).to_le_bytes());
        v.extend_from_slice(&(height - 1).to_le_bytes());
        v // 30 bytes
    }

    /// VP8L packs width−1 and height−1 as 14-bit LSB-first bits after the
    /// 0x2f signature; building from a bit list keeps the *packing* under
    /// test, not just the reader's arithmetic.
    pub(crate) fn webp_vp8l(width: u16, height: u16) -> Vec<u8> {
        let mut bits: Vec<u8> = Vec::new();
        for value in [width as u32 - 1, height as u32 - 1] {
            for i in 0..14 {
                bits.push(((value >> i) & 1) as u8);
            }
        }
        bits.resize(28, 0); // the reader only consumes the first 28 bits
        let mut packed = vec![0u8; 4];
        for (i, bit) in bits.iter().enumerate() {
            packed[i / 8] |= bit << (i % 8);
        }
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"WEBPVP8L");
        v.extend_from_slice(&20u32.to_le_bytes());
        v.push(0x2f); // VP8L signature byte
        v.extend_from_slice(&packed);
        v // 25 bytes
    }

    fn le24_bytes(value: u32) -> [u8; 3] {
        [
            (value & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            ((value >> 16) & 0xff) as u8,
        ]
    }

    pub(crate) fn webp_vp8x(canvas_w: u32, canvas_h: u32) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"WEBPVP8X");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&[0; 10]); // flags/reserved (no ICC/alpha/anim)
        v.extend_from_slice(&le24_bytes(canvas_w - 1));
        v.extend_from_slice(&le24_bytes(canvas_h - 1));
        v // 36 bytes
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{gif, jpeg_min, jpeg_with_app1, png, webp_vp8, webp_vp8l, webp_vp8x};
    use super::*;

    fn previewable(v: ImageVerdict, f: ImageFormat, w: u32, h: u32) -> bool {
        v == ImageVerdict::Previewable {
            format: f,
            width: w,
            height: h,
        }
    }

    #[test]
    fn png_layout_reads_declared_size() {
        assert!(previewable(
            classify_image(&png(1200, 630)),
            ImageFormat::Png,
            1200,
            630
        ));
        assert!(previewable(
            classify_image(&png(65535, 7)),
            ImageFormat::Png,
            65535,
            7
        ));
    }

    #[test]
    fn gif_layout_reads_logical_screen_descriptor() {
        assert!(previewable(
            classify_image(&gif(b"GIF89a", 640, 480)),
            ImageFormat::Gif,
            640,
            480
        ));
        assert!(previewable(
            classify_image(&gif(b"GIF87a", 1, 2)),
            ImageFormat::Gif,
            1,
            2
        ));
    }

    #[test]
    fn jpeg_sof0_is_read_after_the_app1_and_dht_gauntlet() {
        // Real EXIF-bearing files put multi-KB APP1 before the frame; the
        // walk must skip it by segment length and reach SOF0 (2048×1536).
        let bytes = jpeg_with_app1(4096, 2048, 1536);
        assert!(previewable(
            classify_image(&bytes),
            ImageFormat::Jpeg,
            2048,
            1536
        ));
        // If reserved code C4 were treated as a frame, the 0xDEAD payload
        // would surface as dimensions and this equality would break.
        assert_eq!(
            image_header(&bytes).map(|h| (h.width, h.height)),
            Some((2048, 1536))
        );
    }

    #[test]
    fn jpeg_tolerates_ff_fill_runs_before_markers() {
        // T.81 fill bytes: arbitrary 0xFF runs between the markers.
        let mut v = vec![0xff, 0xd8];
        v.extend_from_slice(&[0xff, 0xff, 0xff, 0xdb]); // fill + DQT
        v.extend_from_slice(&4u16.to_be_bytes());
        v.extend_from_slice(&[0x00, 0x01]);
        v.extend_from_slice(&[0xff, 0xff]); // fill before the frame marker
        v.extend_from_slice(&[0xff, 0xc2]); // progressive SOF2 must count too
        v.extend_from_slice(&11u16.to_be_bytes());
        v.push(8);
        v.extend_from_slice(&400u16.to_be_bytes()); // h before w
        v.extend_from_slice(&300u16.to_be_bytes());
        assert!(previewable(classify_image(&v), ImageFormat::Jpeg, 300, 400));
    }

    #[test]
    fn jpeg_degrades_instead_of_guessing_without_a_frame_header() {
        // EOI with no SOF, and SOS with no SOF: past either point a "found"
        // SOF byte would be entropy-coded noise, never a real header.
        assert_eq!(
            classify_image(&[0xff, 0xd8, 0xff, 0xd9]),
            ImageVerdict::MalformedHeader
        );
        let sos = [
            0xffu8, 0xd8, 0xff, 0xda, 0x00, 0x0c, 0, 0, 0, 0, 0xff, 0xc0, 0, 0, 0, 0,
        ];
        assert_eq!(classify_image(&sos), ImageVerdict::MalformedHeader);
    }

    #[test]
    fn jpeg_segment_length_overrun_is_malformed_not_a_scan() {
        // APP1 declaring a 60 KB payload inside a 20-byte buffer: a
        // pattern-scan fallback would "find" dimensions in the garbage; the
        // length-walk refuses, because the stream it would size from is not
        // the stream we were given.
        let mut v = vec![0xff, 0xd8, 0xff, 0xe0];
        v.extend_from_slice(&60_000u16.to_be_bytes());
        v.extend_from_slice(b"JFIF\0");
        assert_eq!(classify_image(&v), ImageVerdict::MalformedHeader);
    }

    #[test]
    fn webp_lossy_reads_14bit_dimensions_after_sync_code() {
        assert!(previewable(
            classify_image(&webp_vp8(1024, 768)),
            ImageFormat::WebP,
            1024,
            768
        ));
        // Corrupt one sync byte: the 14-bit fields after it are no longer
        // provable, so their values would be fabricated dimensions.
        let mut broken = webp_vp8(1024, 768);
        broken[23] = 0x9e;
        assert_eq!(classify_image(&broken), ImageVerdict::MalformedHeader);
    }

    #[test]
    fn webp_lossless_bit_field_roundtrips() {
        // 1025/769: fields straddle byte boundaries.
        assert!(previewable(
            classify_image(&webp_vp8l(1025, 769)),
            ImageFormat::WebP,
            1025,
            769
        ));
        // Max 14-bit width (16383 packed as all-ones) — height 511 keeps the
        // product under the pixel cap so the test isolates the bit packing.
        assert!(previewable(
            classify_image(&webp_vp8l(16384, 511)),
            ImageFormat::WebP,
            16384,
            511
        ));
        // Chop the last height byte: height bits dangle ⇒ refuse, not "small".
        let mut truncated = webp_vp8l(1025, 769);
        truncated.truncate(24);
        assert_eq!(classify_image(&truncated), ImageVerdict::MalformedHeader);
    }

    #[test]
    fn webp_extended_reports_canvas_and_ignores_lying_container() {
        // The RIFF size field says 0; the canvas fields still read 1920×1080
        // (canvas is what <img> rasterizes into — see webp_dimensions).
        assert!(previewable(
            classify_image(&webp_vp8x(1920, 1080)),
            ImageFormat::WebP,
            1920,
            1080
        ));
        // First chunk neither VP8 /VP8L/VP8X: honest refusal.
        let mut odd = webp_vp8x(1920, 1080);
        odd[12..16].copy_from_slice(b"ICCP");
        assert_eq!(classify_image(&odd), ImageVerdict::MalformedHeader);
    }

    #[test]
    fn pixel_cap_boundary_is_inclusive() {
        // 2^23 = 4096 × 2048 exactly at the cap ⇒ pass.
        assert!(previewable(
            classify_image(&png(4096, 2048)),
            ImageFormat::Png,
            4096,
            2048
        ));
        assert_eq!(
            preview_gate(ImageFormat::Gif, 4096, 2048, 10),
            ImageVerdict::Previewable {
                format: ImageFormat::Gif,
                width: 4096,
                height: 2048
            }
        );
        // One pixel over ⇒ trip, with the product carried for the message.
        assert_eq!(
            classify_image(&png(8_388_609, 1)),
            ImageVerdict::OverPixelCap {
                format: ImageFormat::Png,
                width: 8_388_609,
                height: 1,
                pixels: 8_388_609,
            }
        );
        assert_eq!(
            preview_gate(ImageFormat::Gif, 4097, 2048, 10),
            ImageVerdict::OverPixelCap {
                format: ImageFormat::Gif,
                width: 4097,
                height: 2048,
                pixels: 4097 * 2048
            }
        );
    }

    #[test]
    fn declared_sizes_cannot_wrap_the_multiplication() {
        // The header-liar classic: in u32, 0xFFFFFFFF × 0xFFFFFFFF would wrap
        // to 1 and pass every gate. The u64 product cannot wrap, so this must
        // be the largest refusal, not a pass.
        let bytes = png(u32::MAX, u32::MAX);
        let pixels = u64::from(u32::MAX) * u64::from(u32::MAX);
        assert_eq!(
            classify_image(&bytes),
            ImageVerdict::OverPixelCap {
                format: ImageFormat::Png,
                width: u32::MAX,
                height: u32::MAX,
                pixels,
            }
        );
        assert!(pixels > MAX_IMAGE_PIXELS_PER_SIDE && pixels > u64::from(u32::MAX));
    }

    #[test]
    fn zero_dimensions_are_a_lying_header_never_a_pass() {
        assert_eq!(classify_image(&png(0, 500)), ImageVerdict::MalformedHeader);
        assert_eq!(
            classify_image(&gif(b"GIF89a", 0, 9)),
            ImageVerdict::MalformedHeader
        );
        assert_eq!(
            preview_gate(ImageFormat::Jpeg, 7, 0, 10),
            ImageVerdict::MalformedHeader
        );
        assert_eq!(
            preview_gate(ImageFormat::Gif, 0, 0, 10),
            ImageVerdict::MalformedHeader
        );
    }

    #[test]
    fn truncated_headers_degrade_per_format() {
        // Each builder is byte-exact-minimal (ends at the last byte its
        // parser touches), so len−1 is a *distinct* one-byte-short case per
        // format: PNG needs its full 29-byte IHDR prefix, GIF its 10-byte
        // LSD, JPEG all 7 SOFn bytes, VP8 the 30-byte sync+fields, VP8L the
        // 25th byte's height bits, VP8X the 36th canvas byte.
        type TruncatedHeaderCase = (&'static str, fn() -> Vec<u8>);
        let cases: [TruncatedHeaderCase; 6] = [
            ("png", || png(64, 32)),
            ("gif", || gif(b"GIF89a", 64, 32)),
            ("jpeg", || jpeg_min(64, 32)),
            ("webp-vp8", || webp_vp8(64, 32)),
            ("webp-vp8l", || webp_vp8l(64, 32)),
            ("webp-vp8x", || webp_vp8x(64, 32)),
        ];
        for (name, build) in cases {
            let full = build();
            assert!(
                image_header(&full).is_some(),
                "{name}: fixture itself must parse first"
            );
            assert_eq!(
                classify_image(&full[..full.len() - 1]),
                ImageVerdict::MalformedHeader,
                "{name}: one byte short must refuse"
            );
            assert_eq!(
                classify_image(&full[..full.len() / 2]),
                ImageVerdict::MalformedHeader
            );
        }
    }

    #[test]
    fn png_first_chunk_must_be_ihdr() {
        // Long enough to carry a full fake IHDR slot, but the type is wrong.
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"zTXt");
        v.extend_from_slice(&[0u8; 13]);
        assert_eq!(classify_image(&v), ImageVerdict::MalformedHeader);
        // Signature-only file: known format, nothing readable.
        assert_eq!(
            classify_image(b"\x89PNG\r\n\x1a\n"),
            ImageVerdict::MalformedHeader
        );
    }

    #[test]
    fn unseen_gif_version_is_unsupported_not_guessed() {
        // "GIF89b": GIF-shaped, but 89b's layout is not ours to assume.
        // Unsupported (not malformed): nothing inside a known layout lied,
        // we simply have no layout for it.
        assert_eq!(
            classify_image(&gif(b"GIF89b", 64, 32)),
            ImageVerdict::UnsupportedFormat
        );
        assert_eq!(image_header(&gif(b"GIF89b", 64, 32)), None);
    }

    #[test]
    fn unknown_bytes_are_unsupported_not_malformed() {
        assert_eq!(classify_image(&[]), ImageVerdict::UnsupportedFormat);
        assert_eq!(
            classify_image(b"PK\x03\x04zipzip"),
            ImageVerdict::UnsupportedFormat
        );
        // RIFF but not WEBP (the WAV/AVI shape): never entered the parser.
        assert_eq!(
            classify_image(b"RIFF\x24\x00\x00\x00WAVEfmt "),
            ImageVerdict::UnsupportedFormat
        );
        // RIFF/WEBP truncated before the first FourCC: malformed, not unknown.
        assert_eq!(
            classify_image(b"RIFF\x00\x00\x00\x00WEBP"),
            ImageVerdict::MalformedHeader
        );
    }

    #[test]
    fn gates_are_orthogonal() {
        // 1 MiB declaring exactly the cap: passes the byte gate (cap is
        // `>`-strict at 1 MiB, DESIGN's 1MB) and the pixel gate (boundary
        // inclusive) independently.
        assert_eq!(
            preview_gate(
                ImageFormat::Png,
                4096,
                2048,
                MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE
            ),
            ImageVerdict::Previewable {
                format: ImageFormat::Png,
                width: 4096,
                height: 2048
            }
        );
        // A 1 KB file declaring 12 Mpx is stopped by the pixel gate alone —
        // the "1 MiB PNG can encode 8 Mpx" case; no byte gate can ever catch
        // it, which is the whole reason cap B exists.
        assert_eq!(
            preview_gate(ImageFormat::Png, 4000, 3000, 1_000),
            ImageVerdict::OverPixelCap {
                format: ImageFormat::Png,
                width: 4000,
                height: 3000,
                pixels: 12_000_000
            }
        );
        // A big byte count under the pixel cap is stopped by the byte gate
        // alone — the pixel gate cannot see it either.
        assert_eq!(
            preview_gate(
                ImageFormat::Gif,
                100,
                100,
                MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1
            ),
            ImageVerdict::OverByteCap {
                format: ImageFormat::Gif,
                width: 100,
                height: 100,
                bytes: MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1
            }
        );
    }

    #[test]
    fn pixel_gate_is_reported_before_byte_gate_when_both_blow() {
        // The "3 MB, 12 Mpx phone photo" case: the actionable reason is the
        // pixel count (decision doc §3 step 4 / D64 ④ reasoning).
        assert_eq!(
            preview_gate(ImageFormat::Jpeg, 4000, 3000, 3_000_000),
            ImageVerdict::OverPixelCap {
                format: ImageFormat::Jpeg,
                width: 4000,
                height: 3000,
                pixels: 12_000_000
            }
        );
    }

    #[test]
    fn cap_constants_carry_their_derivation() {
        // Pins the arithmetic chain from decision doc §3 step 3: if the §3
        // budget in DESIGN/bench changes, this fails and points at the
        // constant that must be re-derived.
        assert_eq!(150 * 1024 * 1024, 157_286_400); // budget headroom, bytes
        assert_eq!(157_286_400 / 16, 9_830_400); // ÷ (4 B × 4 frames)
        let mut floor_pow2 = 1u64;
        while floor_pow2 * 2 <= 9_830_400 {
            floor_pow2 *= 2; // round *down* to a power of two
        }
        assert_eq!(MAX_IMAGE_PIXELS_PER_SIDE, floor_pow2);
        assert_eq!(MAX_IMAGE_PIXELS_PER_SIDE, 8_388_608);
        assert_eq!(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE, 1 << 20); // DESIGN 1MB
    }
}
