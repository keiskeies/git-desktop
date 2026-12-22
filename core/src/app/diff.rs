use crate::api::{ApiError, DiffStatusDto, FileDiffDto, ImageInfoDto, ImagePairInfoDto};
use crate::domain::diff::{ContentKind, FileDiff, WhitespaceStrategy};
use crate::domain::eol::inspect_worktree;
use crate::domain::ids::RepoPath;
use crate::domain::imagediff::{
    classify_image, ImageVerdict, MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE, MAX_IMAGE_PIXELS_PER_SIDE,
};
use crate::ports::{BlobBytes, FileContentPair};

/// Shared classification/rendering for working-tree and commit diffs (5.4).
///
/// `strategy` and `context` are viewer options owned by `settings.diff`
/// (2.13.1 Diff) and travel per request: changing either re-renders the diff
/// without touching the repository. `FileDiff` clamps context to at least one
/// line so a hunk always carries surrounding text.
///
/// The pair is borrowed because nothing here consumes it: every arm either
/// reports the two sizes or reads the bytes, and the callers own content they may
/// still need — the diff cache holds the *answer*, not the content, and the 3-way
/// view reads one pair for several renderers. Taking it by value bought nothing and
/// cost a clone on the cache's miss path, which is the one path where the work
/// cannot be amortised.
pub fn compute_pair_dto(
    pair: &FileContentPair,
    strategy: WhitespaceStrategy,
    context: usize,
) -> Result<FileDiffDto, ApiError> {
    let base_size = side_size(&pair.base);
    let worktree_size = side_size(&pair.worktree);

    // The read gate's refusal is inspected FIRST, before any content and before
    // every other arm: a side the adapter deliberately did not load must render
    // as `Oversized`, and *ordering* is the guarantee — routing a `TooLarge`
    // side through the byte-only arms below would have it fall into the Absent
    // handling (there are no bytes), which is D65 verbatim: a refusal rendered
    // as an absence, an empty pane for content that exists. The status carries
    // the measured size from the refusal, so the card says "this file is
    // N bytes" (D49 ①), not "this file is not here".
    if pair.base.too_large_size().is_some() || pair.worktree.too_large_size().is_some() {
        return Ok(FileDiffDto::notice(
            DiffStatusDto::Oversized,
            base_size,
            worktree_size,
        ));
    }

    let base_status = side_status(&pair.base);
    let worktree_status = side_status(&pair.worktree);

    if base_status.is_none() && worktree_status.is_none() {
        return Ok(FileDiffDto::notice(
            DiffStatusDto::Absent,
            base_size,
            worktree_size,
        ));
    }
    // Image arm of the classification waterfall (D64 ⑥ / decision doc §7).
    // It must run *before* the Binary check below: every real image is Binary
    // by the 8 000-byte NUL sniff — PNG's IHDR length field alone guarantees
    // the NUL — so classifying after would consume every image as Binary and
    // leave this arm dead (DESIGN D64 ①: PNGs land on the Binary card at all
    // sizes today). Falling through is the designed rollback: an image that is
    // not a promiseable preview returns to the untouched Binary notice.
    if let (Some(base_bytes), Some(worktree_bytes)) =
        (pair.base.as_bytes(), pair.worktree.as_bytes())
    {
        match image_pair_verdict(base_bytes, worktree_bytes) {
            ImagePair::Previewable(info) => {
                // The two sizes are the same numbers the rest of the waterfall
                // reports, read from the buffers in hand rather than through the
                // accessor — inside this arm both sides are known present, and a
                // `unwrap_or_default` here would imply a zero that cannot occur.
                return Ok(FileDiffDto::image(
                    info,
                    base_bytes.len() as u64,
                    worktree_bytes.len() as u64,
                ));
            }
            // Over-cap → Oversized, never Image: `Image` promises the viewer
            // can fetch and render both sides within the caps the S1 transport
            // enforces, so sending it for something the transport then refuses
            // is the "refusal rendered as a different answer" bug class
            // (D60 ④ / D65). `Oversized` already means "too big to show, look
            // at it elsewhere" — exactly true here. No new status is invented.
            ImagePair::OverCap => {
                return Ok(FileDiffDto::notice(
                    DiffStatusDto::Oversized,
                    base_size,
                    worktree_size,
                ))
            }
            ImagePair::NotAPair => {}
        }
    }
    if matches!(base_status, Some(ContentKind::Binary))
        || matches!(worktree_status, Some(ContentKind::Binary))
    {
        return Ok(FileDiffDto::notice(
            DiffStatusDto::Binary,
            base_size,
            worktree_size,
        ));
    }
    if matches!(base_status, Some(ContentKind::Oversized))
        || matches!(worktree_status, Some(ContentKind::Oversized))
    {
        // The rendering budget, distinct from the read gate above: these bytes
        // were *read* (under the layer's ceiling) but are too large to render
        // as text — `LARGE_FILE_BYTES` is this arm's classifier and nothing's.
        return Ok(FileDiffDto::notice(
            DiffStatusDto::Oversized,
            base_size,
            worktree_size,
        ));
    }

    // Past the two arms above, every present side classifies as `Text`: the kind
    // has exactly three answers and the read gate retired `TooLarge` before any of
    // them ran. So the bytes in hand are the ones to diff, and the only way a side
    // contributes nothing is the one the layer already reported — absence.
    let base_bytes = pair.base.as_bytes().unwrap_or_default();
    let worktree_bytes = pair.worktree.as_bytes().unwrap_or_default();
    // The two head badges read the SAME bytes the hunks are computed from, one
    // per column. Measuring here (rather than in the UI via a second file read)
    // is what keeps a badge from naming a line ending the rows do not have, and
    // lets the two sides differ — a CRLF baseline against an LF worktree is the
    // whole-file diff this header is there to explain.
    let base_eol = inspect_worktree(base_bytes).into();
    let worktree_eol = inspect_worktree(worktree_bytes).into();
    let diff = FileDiff::compute(base_bytes, worktree_bytes, strategy, context);
    // The sizes ride on the text arm too. They are properties of the two sides,
    // not of the notice cards, and the header already renders them: dropping
    // them here was the one place in the waterfall where a caller-visible field
    // went null for reasons the caller cannot see or recover.
    Ok(FileDiffDto::text(&diff, base_size, worktree_size).with_eols(base_eol, worktree_eol))
}

/// The side's length for the header: present bytes report their own length, a
/// refused side reports the measured size its refusal carried (the number the
/// user can act on), and only a genuinely absent side reports `None`.
fn side_size(side: &BlobBytes) -> Option<u64> {
    match side {
        BlobBytes::Bytes(bytes) => Some(bytes.len() as u64),
        BlobBytes::Absent => None,
        BlobBytes::TooLarge { size } => Some(*size),
    }
}

/// Content classification of a side, with the refusal deliberately excluded:
/// the waterfall answers `TooLarge` before this runs, so what remains is the
/// old two-state question — bytes (classify them) or absence.
///
/// [`ContentKind`] and not [`ContentStatus`]: the renderer only ever branches on
/// the answer, and `ContentStatus::Text` carries its own copy of the body — a
/// 1 MiB file would be cloned per side per render before the diff even started.
/// `None` is absence, which is a property of where the bytes came from and the
/// one thing [`ContentKind`] cannot say.
fn side_status(side: &BlobBytes) -> Option<ContentKind> {
    side.as_bytes().map(ContentKind::of)
}

/// Pair-level outcome of the image check. The domain verdicts are per side;
/// the diff status is a property of the *pair*, and the pair contract is
/// "two renderable bitmaps the S1 transport will deliver within its caps"
/// (decision doc §4) — nothing about equal formats or equal dimensions.
enum ImagePair {
    /// Both sides pass `classify_image`'s gate, with the two header claims that
    /// made the verdict — the same numbers the gate read, handed to the viewer so
    /// its caption and its wipe decision are made by one authority.
    Previewable(ImagePairInfoDto),
    /// Both sides are images in a format we can size-check, but at least one
    /// blows the pixel or byte cap. The viewer cannot promise a render.
    OverCap,
    /// Either side is not a size-checkable image (text, foreign format,
    /// lying header). A type change like `logo.png → logo.svg` is deliberately
    /// in this arm: one undecodable side voids the pair contract, and the
    /// Binary notice is the honest exit. Named for what the comment below this
    /// match already calls it — "not-pair" — because the pair is what the
    /// verdict is about, and the enum's own name supplies the "image".
    NotAPair,
}

fn image_pair_verdict(base: &[u8], worktree: &[u8]) -> ImagePair {
    // Read before the verdicts shadow the buffers: the byte cap is charged
    // against the payload the caller actually holds, and that is also the number
    // the caption reports.
    let (base_len, worktree_len) = (base.len() as u64, worktree.len() as u64);
    let base = classify_image(base);
    let worktree = classify_image(worktree);
    // "Is an image we could in principle deliver" — the over-cap arms count,
    // because refusing on *size* is a different answer from refusing on *kind*.
    let is_image = |v: &ImageVerdict| {
        matches!(
            v,
            ImageVerdict::Previewable { .. }
                | ImageVerdict::OverPixelCap { .. }
                | ImageVerdict::OverByteCap { .. }
        )
    };
    // Not-pair outranks over-cap: one side the parser refuses means the pair
    // was never an image pair, so the existing Binary notice — not a size
    // excuse — is what the user needs to act on (e.g. 20-Mpx PNG → text file).
    if !is_image(&base) || !is_image(&worktree) {
        return ImagePair::NotAPair;
    }
    // Past that filter the projection *is* the cap test: `from_verdict` answers
    // `Some` for exactly the verdicts that passed both gates, so a `None` here
    // means "over cap" and no second copy of the cap logic can drift from the
    // first. A future verdict arm fails `is_image` and exits through the Binary
    // notice, which is the conservative direction.
    match (
        ImageInfoDto::from_verdict(base, base_len),
        ImageInfoDto::from_verdict(worktree, worktree_len),
    ) {
        (Some(base), Some(worktree)) => ImagePair::Previewable(ImagePairInfoDto { base, worktree }),
        _ => ImagePair::OverCap,
    }
}

/// Refusal for one side whose bytes arrived but cannot be previewed.
///
/// The status already said `Image`, so reaching this is the stale-promise path:
/// the file changed on disk between the diff read and the byte fetch, or the
/// header that priced the pair was a lie. Each arm keeps its own code instead of
/// collapsing into one "cannot preview" line because the *actions* differ —
/// resize it, open it in another program, or the file is not what it claimed —
/// and the viewer's card offers the same two buttons for all of them, so the
/// sentence is the only place the difference can still reach the user.
///
/// The two caps report their numbers in `context` as `path: measured / allowed`
/// plus a unit, the shape `blob.too_large` established: they are the values a
/// user can act on, and a support log then reads the same way whichever gate
/// refused. The arms without numbers send no `context` at all, so the UI never
/// renders an interpolation whose value is empty.
pub(crate) fn image_gate(bytes: &[u8], path: &RepoPath) -> Result<(), ApiError> {
    match classify_image(bytes) {
        ImageVerdict::Previewable { .. } => Ok(()),
        ImageVerdict::OverPixelCap { pixels, .. } => Err(ApiError::new(
            "image.too_many_pixels",
            "image.too_many_pixels",
        )
        .with_context(format!(
            "{}: {pixels} / {MAX_IMAGE_PIXELS_PER_SIDE} px",
            path.as_str()
        ))),
        ImageVerdict::OverByteCap { bytes: size, .. } => Err(ApiError::new(
            "image.too_many_bytes",
            "image.too_many_bytes",
        )
        .with_context(format!(
            "{}: {size} / {MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE} bytes",
            path.as_str()
        ))),
        // Distinct from `UnsupportedFormat`: that says "not a format we show",
        // this says "a format we show, whose header claims something
        // impossible". A truncated download lands here, and "the file is
        // incomplete" is a different thing to do about it than "use another
        // viewer".
        ImageVerdict::MalformedHeader => Err(ApiError::new(
            "image.malformed_header",
            "image.malformed_header",
        )),
        ImageVerdict::UnsupportedFormat => Err(ApiError::new(
            "image.unsupported_format",
            "image.unsupported_format",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{EolProfileDto, ImageFormatDto, LineStatusDto};
    use crate::domain::diff::DEFAULT_CONTEXT;
    use crate::domain::imagediff::{
        MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE, MAX_IMAGE_PIXELS_PER_SIDE,
    };

    use crate::domain::imagediff::fixtures::{gif as gif_bytes, jpeg_min, png, webp_vp8};

    // The byte layouts live in `domain::imagediff::fixtures`: this layer, the
    // domain parsers and the byte transport all price the *same* claims about
    // four formats, and a second copy of a layout is a claim that can drift
    // without any test noticing. These three aliases keep the local names the
    // existing assertions use while pointing at that one source.
    fn gif(width: u16, height: u16) -> Vec<u8> {
        gif_bytes(b"GIF89a", width, height)
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        jpeg_min(width, height)
    }

    fn webp(width: u16, height: u16) -> Vec<u8> {
        webp_vp8(width, height)
    }

    fn pair(base: Vec<u8>, worktree: Vec<u8>) -> FileContentPair {
        FileContentPair {
            base: BlobBytes::Bytes(base),
            worktree: BlobBytes::Bytes(worktree),
        }
    }

    fn status_of(pair: FileContentPair) -> FileDiffDto {
        compute_pair_dto(&pair, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT).unwrap()
    }

    #[test]
    fn text_diff_measures_each_side_line_ending_from_its_own_bytes() {
        // IDEA prints one separator badge per column. A CRLF baseline against
        // an LF worktree is a real file state (and a whole-file diff), so the
        // two fields must be read from their own bytes — never one copied into
        // both, and never a platform guess for a side that has no bytes.
        let dto = status_of(pair(b"base\r\nline\r\n".to_vec(), b"base\nline\n".to_vec()));
        assert_eq!(dto.status, DiffStatusDto::Text);
        assert_eq!(dto.base_eol, Some(EolProfileDto::Crlf));
        assert_eq!(dto.worktree_eol, Some(EolProfileDto::Lf));

        let lf_both = status_of(pair(b"a\nb\n".to_vec(), b"a\nc\n".to_vec()));
        assert_eq!(lf_both.base_eol, Some(EolProfileDto::Lf));
        assert_eq!(lf_both.worktree_eol, Some(EolProfileDto::Lf));

        // An absent side has no bytes to measure; the UI then prints "EOL ?"
        // for that column rather than inheriting the other side's answer.
        let absent_base = status_of(pair(Vec::new(), b"only\n".to_vec()));
        assert_eq!(absent_base.base_eol, Some(EolProfileDto::Empty));
        assert_eq!(absent_base.worktree_eol, Some(EolProfileDto::Lf));
    }

    #[test]
    fn png_pair_classifies_as_image_not_binary() {
        // The regression this slice exists for: a PNG contains NULs (the
        // IHDR length 13 is `00 00 00 0D`), so the old pipeline sent every
        // PNG to Binary. Both gate-passing sides must now reach Image, and
        // the notice still carries sizes for the viewer's info line.
        let dto = status_of(pair(png(1200, 630), png(1200, 631)));
        assert_eq!(dto.status, DiffStatusDto::Image);
        assert_eq!(dto.base_size, Some(29));
        assert_eq!(dto.worktree_size, Some(29));
        // Cross-format pairs are also Image: the pair contract is "two
        // renderable bitmaps", not "two PNGs" (see image_pair_verdict).
        assert_eq!(
            status_of(pair(png(8, 8), jpeg(8, 8))).status,
            DiffStatusDto::Image
        );
    }

    #[test]
    fn gif_jpeg_webp_pairs_classify_as_image() {
        // The four formats domain::imagediff can size-check all reach Image.
        assert_eq!(
            status_of(pair(gif(64, 32), gif(64, 33))).status,
            DiffStatusDto::Image
        );
        assert_eq!(
            status_of(pair(jpeg(320, 240), jpeg(321, 240))).status,
            DiffStatusDto::Image
        );
        assert_eq!(
            status_of(pair(webp(16, 16), webp(17, 16))).status,
            DiffStatusDto::Image
        );
    }

    #[test]
    fn png_versus_text_is_binary_not_image() {
        // One non-image side voids the pair: the viewer cannot promise two
        // bitmaps (logo.png → logo.svg must not render as an image diff).
        // The pair falls through to the untouched Binary notice.
        let dto = status_of(pair(png(16, 16), b"<svg/>".to_vec()));
        assert_eq!(dto.status, DiffStatusDto::Binary);
        assert_eq!(
            status_of(pair(b"text".to_vec(), png(16, 16))).status,
            DiffStatusDto::Binary
        );
    }

    #[test]
    fn png_versus_deleted_keeps_the_absent_side_absent() {
        // One side missing (new or deleted image): the image arm requires
        // both sides, so this stays on the pre-existing path — Binary notice
        // with the missing side's size None. Never Image: the viewer handles
        // "vs empty" separately and there is no bitmap to fetch for None.
        let dto = status_of(FileContentPair {
            base: BlobBytes::Absent,
            worktree: BlobBytes::Bytes(png(16, 16)),
        });
        assert_ne!(dto.status, DiffStatusDto::Image);
        assert_eq!(dto.status, DiffStatusDto::Binary);
        assert_eq!(dto.base_size, None);
        assert_eq!(dto.worktree_size, Some(29));
    }

    #[test]
    fn over_pixel_cap_pair_is_oversized_not_image() {
        // Header declaring 8_388_609 × 1 px — one pixel past
        // MAX_IMAGE_PIXELS_PER_SIDE. Image would promise a render the
        // transport will refuse; Oversized is the honest "look elsewhere".
        let dto = status_of(pair(png(8_388_609, 1), png(16, 16)));
        assert_eq!(dto.status, DiffStatusDto::Oversized);
        assert_eq!(dto.base_size, Some(29));
    }

    #[test]
    fn over_byte_cap_pair_is_oversized_not_image() {
        // Small declared size, payload one byte past the 1 MiB transport
        // cap: the byte gate is the one that trips and it also means
        // Oversized. Padding reuses the domain constant — no new number.
        let mut big = png(4, 4);
        big.resize(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1, 0x20);
        let dto = status_of(pair(big, png(4, 4)));
        assert_eq!(dto.status, DiffStatusDto::Oversized);
        assert_eq!(
            dto.base_size,
            Some((MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1) as u64)
        );
    }

    #[test]
    fn fake_png_header_never_becomes_image() {
        // Valid PNG signature but the first chunk is zTXt, not IHDR: the
        // header lies, so no trustworthy dimensions exist. MalformedHeader is
        // "not an image pair" — it must land on Binary, exactly like any other
        // unrecognised binary, with no viewer ever asked to fetch it.
        let mut fake = b"\x89PNG\r\n\x1a\n".to_vec();
        fake.extend_from_slice(&13u32.to_be_bytes());
        fake.extend_from_slice(b"zTXt"); // wrong first chunk type
        fake.extend_from_slice(&[0u8; 13]);
        assert_eq!(
            status_of(pair(fake.clone(), png(16, 16))).status,
            DiffStatusDto::Binary
        );
        // Garbage IHDR size (0 × 0) lies the same way.
        assert_eq!(
            status_of(pair(png(0, 0), png(16, 16))).status,
            DiffStatusDto::Binary
        );
    }

    #[test]
    fn image_pair_carries_each_side_header_claims() {
        // The viewer's wipe/fade decision and its caption are built from this
        // payload, so it must be the two headers' own claims — per side, in the
        // side's own format — and never a single blended value. A cross-format
        // pair is the strongest case: it proves `format` is per side.
        let dto = status_of(pair(png(1200, 630), jpeg(320, 240)));
        let info = dto.image.expect("an Image status must carry its metadata");
        assert_eq!(info.base.format, ImageFormatDto::Png);
        assert_eq!((info.base.width, info.base.height), (1200, 630));
        assert_eq!(info.base.bytes, 29);
        assert_eq!(info.worktree.format, ImageFormatDto::Jpeg);
        assert_eq!((info.worktree.width, info.worktree.height), (320, 240));
        assert_eq!(info.worktree.bytes, 11);
        // The byte figures are the payload sizes, not the header claims: the
        // fixture payloads are shorter than the metadata they declare.
        assert_ne!(info.base.bytes, info.base.width as u64);
    }

    #[test]
    fn image_metadata_matches_the_payload_byte_cap_boundary() {
        // Exactly at the cap is still an Image *with* metadata stating the cap
        // size; one byte over is Oversized with none. The pair must not be
        // describable in one arm and undeliverable in the other.
        let at_cap = {
            let mut v = png(4, 4);
            v.resize(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE, 0x20);
            v
        };
        let dto = status_of(pair(at_cap.clone(), png(4, 4)));
        assert_eq!(dto.status, DiffStatusDto::Image);
        let info = dto.image.expect("at-cap is deliverable");
        assert_eq!(info.base.bytes, MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE as u64);

        let mut over = at_cap;
        over.push(0x20);
        let dto = status_of(pair(over, png(4, 4)));
        assert_eq!(dto.status, DiffStatusDto::Oversized);
        assert!(dto.image.is_none());
    }

    #[test]
    fn only_image_status_carries_image_metadata() {
        // Invariant the viewer relies on: `image` is present exactly when
        // `status === 'image'`. Every other exit must leave it None, otherwise
        // a card that cannot render bytes would still be handed a fetch
        // contract (the "refusal rendered as a different answer" bug class).
        assert!(status_of(pair(png(16, 16), b"<svg/>".to_vec()))
            .image
            .is_none());
        assert!(status_of(FileContentPair {
            base: BlobBytes::Absent,
            worktree: BlobBytes::Bytes(png(16, 16)),
        })
        .image
        .is_none());
        let text = status_of(pair(b"a\n".to_vec(), b"b\n".to_vec()));
        // A changed text pair is `Text`: `DiffStatusDto` classifies *what the
        // viewer must draw* (Text/Binary/Image/Oversized/Absent), not what
        // happened to the file — "modified" is the change list's vocabulary.
        assert_eq!(text.status, DiffStatusDto::Text);
        assert!(text.image.is_none());
    }

    #[test]
    fn binary_notice_includes_sizes() {
        let pair = FileContentPair {
            base: BlobBytes::Bytes(vec![0, 1]),
            worktree: BlobBytes::Bytes(vec![0, 2, 3]),
        };
        let dto =
            compute_pair_dto(&pair, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT).unwrap();
        assert_eq!(dto.status, DiffStatusDto::Binary);
        assert_eq!(dto.base_size, Some(2));
        assert_eq!(dto.worktree_size, Some(3));
        assert!(dto.hunks.is_empty());
    }

    #[test]
    fn absent_when_both_sides_missing() {
        // The manual `Default` is two `Absent`s (ports), so the default pair
        // keeps the "no content on either side" meaning the pre-BlobBytes
        // `None`/`None` pair had; a defaulted pair must never render as a
        // text diff of two empty files.
        let dto = compute_pair_dto(
            &FileContentPair::default(),
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        )
        .unwrap();
        assert_eq!(dto.status, DiffStatusDto::Absent);
    }

    #[test]
    fn too_large_side_is_oversized_never_absent() {
        // The D65 regression at the render level: a side the adapter refused
        // from its size must surface as `Oversized` on both columns, in both
        // directions, and must never fall into the Absent handling — "no
        // baseline" is the other side's answer, not this side's. The sizes
        // ride from the refusal: the card gets the measured number even though
        // no bytes were ever read.
        let refused = 2 * 1024 * 1024 * 1024u64;
        let dto = status_of(FileContentPair {
            base: BlobBytes::TooLarge { size: refused },
            worktree: BlobBytes::Bytes(b"new\n".to_vec()),
        });
        assert_eq!(dto.status, DiffStatusDto::Oversized);
        assert_eq!(dto.base_size, Some(refused));
        assert_eq!(dto.worktree_size, Some(4));
        let dto = status_of(FileContentPair {
            base: BlobBytes::Bytes(b"old\n".to_vec()),
            worktree: BlobBytes::TooLarge { size: refused },
        });
        assert_eq!(dto.status, DiffStatusDto::Oversized);
        assert_eq!(dto.base_size, Some(4));
        assert_eq!(dto.worktree_size, Some(refused));
        // Refused against genuinely-absent: still Oversized, the refusal
        // outranks the absence (one side exists; the pane is not "nothing").
        let dto = status_of(FileContentPair {
            base: BlobBytes::TooLarge { size: refused },
            worktree: BlobBytes::Absent,
        });
        assert_eq!(dto.status, DiffStatusDto::Oversized);
        assert_eq!(dto.base_size, Some(refused));
        assert_eq!(dto.worktree_size, None);
        // And the refusal outranks the image/Binary arms too: a refused side
        // paired with a PNG answers Oversized, never Image (the pair was never
        // deliverable) and never Binary (a refusal is not a content kind).
        let dto = status_of(FileContentPair {
            base: BlobBytes::TooLarge { size: refused },
            worktree: BlobBytes::Bytes(png(16, 16)),
        });
        assert_eq!(dto.status, DiffStatusDto::Oversized);
    }

    #[test]
    fn empty_bytes_are_a_file_not_an_absence() {
        // Requirement split kept from the port level (ports' own test pins the
        // enum): one empty `Bytes` side beside content renders as a text
        // add/remove, and two empty sides as an unchanged Text diff — never as
        // the Absent notice, which only two `Absent`s may produce.
        let dto = status_of(FileContentPair {
            base: BlobBytes::Bytes(Vec::new()),
            worktree: BlobBytes::Bytes(b"new\n".to_vec()),
        });
        assert_eq!(dto.status, DiffStatusDto::Text);
        assert_eq!(dto.base_size, Some(0));
        let dto = status_of(FileContentPair {
            base: BlobBytes::Absent,
            worktree: BlobBytes::Bytes(b"new\n".to_vec()),
        });
        assert_eq!(dto.base_size, None);
        assert_ne!(dto.status, DiffStatusDto::Absent);
    }

    #[test]
    fn text_diff_maps_lines() {
        let pair = FileContentPair {
            base: BlobBytes::Bytes(b"a\nb\n".to_vec()),
            worktree: BlobBytes::Bytes(b"a\nB\n".to_vec()),
        };
        let dto =
            compute_pair_dto(&pair, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT).unwrap();
        assert_eq!(dto.status, DiffStatusDto::Text);
        assert_eq!(dto.change_count, 1);
        assert!(dto.hunks[0]
            .lines
            .iter()
            .any(|line| line.status == LineStatusDto::Removed));
        assert!(dto.hunks[0]
            .lines
            .iter()
            .any(|line| line.status == LineStatusDto::Added));
    }

    #[test]
    fn untracked_file_is_pure_insert() {
        let pair = FileContentPair {
            base: BlobBytes::Absent,
            worktree: BlobBytes::Bytes(b"new\n".to_vec()),
        };
        let dto =
            compute_pair_dto(&pair, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT).unwrap();
        assert_eq!(dto.change_count, 1);
        assert_eq!(dto.hunks[0].right_start, 1);
        assert_eq!(dto.hunks[0].left_count, 0);
    }

    #[test]
    fn context_lines_widen_the_rendered_hunk() {
        // One change inside a ten-line file: the rendered row count must follow
        // the requested context, which is the promise the settings control makes.
        let joined = (1..=10)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let changed = joined.replace("5", "five");
        let pair = || FileContentPair {
            base: BlobBytes::Bytes(joined.as_bytes().to_vec()),
            worktree: BlobBytes::Bytes(changed.as_bytes().to_vec()),
        };
        let rows = |context: usize| {
            let dto = compute_pair_dto(&pair(), WhitespaceStrategy::DoNotIgnore, context).unwrap();
            assert_eq!(dto.change_count, 1);
            dto.hunks
                .iter()
                .map(|hunk| hunk.lines.len() as u32)
                .sum::<u32>()
        };
        assert!(rows(6) > rows(1), "{} > {}", rows(6), rows(1));
        // Context is clamped to at least one line (FileDiff grouping rule).
        assert_eq!(rows(0), rows(1));
        assert_eq!(rows(DEFAULT_CONTEXT), rows(3));
    }

    /// The gate's refusals are a wire contract: the code is what the UI
    /// dispatches on, the key is the catalogued sentence, and `context` is the
    /// engine's own measurement. Asserting the whole `ApiError` rather than the
    /// `message_key` alone is what catches a changed code (which would silently
    /// drop the UI onto its generic fallback) and a missing context (which would
    /// render the refusal with no number to act on).
    fn gate(bytes: &[u8]) -> Result<(), ApiError> {
        image_gate(
            bytes,
            &RepoPath::new("docs/logo.png").expect("valid fixture path"),
        )
    }

    #[test]
    fn image_gate_passes_what_the_pair_verdict_called_previewable() {
        // The two consumers of the caps must not diverge: what
        // `image_pair_verdict` describes as an `Image` is exactly what the byte
        // transport hands over. `png()` is 29 bytes at a small size, so it
        // clears both gates on the same terms as the status that promised it.
        assert!(gate(&png(1200, 630)).is_ok());
        // At both caps at once: the caps are `>`-strict, so the boundary the
        // viewer offers is also the boundary the transport honours.
        let mut at_cap = png(4096, 2048);
        at_cap.resize(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE, 0x20);
        assert!(gate(&at_cap).is_ok());
    }

    #[test]
    fn pixel_refusal_reports_measured_and_allowed_pixels() {
        let error = gate(&png(8_388_609, 1)).expect_err("one pixel past the cap must refuse");
        assert_eq!(error.code, "image.too_many_pixels");
        assert_eq!(error.message_key, "image.too_many_pixels");
        // `path: measured / allowed unit` — the shape `blob.too_large`
        // established, so a support log reads the same whichever gate refused.
        // The expected string is rebuilt from the constants rather than spelled
        // out: re-deriving the number here would be a second copy of a cap that
        // `imagediff` already documents, and a future re-derivation would fail
        // with "wrong cap in a test" instead of pointing at the real constant.
        assert_eq!(
            error.context.as_deref(),
            Some(format!(
                "docs/logo.png: {} / {MAX_IMAGE_PIXELS_PER_SIDE} px",
                8_388_609u64
            ))
            .as_deref()
        );
        // The measured number is the product the header implies, not a size:
        // this fixture is 29 bytes, which is why the byte gate can never catch it.
        assert_eq!(png(8_388_609, 1).len(), 29);
    }

    #[test]
    fn byte_refusal_reports_measured_and_allowed_bytes() {
        let mut big = png(4, 4);
        big.resize(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1, 0x20);
        let error = gate(&big).expect_err("one byte past the cap must refuse");
        assert_eq!(error.code, "image.too_many_bytes");
        assert_eq!(error.message_key, "image.too_many_bytes");
        assert_eq!(
            error.context.as_deref(),
            Some(format!(
                "docs/logo.png: {} / {MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE} bytes",
                MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1
            ))
            .as_deref()
        );
    }

    #[test]
    fn refusal_arms_are_distinguishable_and_contextless_arms_omit_context() {
        // Four arms, four codes: the user's next action differs per arm
        // (resize / open elsewhere / the file is incomplete / another viewer),
        // and the card shows the same two buttons for all of them, so the code
        // is the only place the difference survives.
        let malformed = gate(&png(0, 0)).expect_err("a lying header must refuse");
        assert_eq!(malformed.code, "image.malformed_header");
        let unsupported = gate(b"PK\x03\x04zipzip").expect_err("an unknown format must refuse");
        assert_eq!(unsupported.code, "image.unsupported_format");
        // Neither arm has a number to report, so neither sends a context: the
        // card would otherwise print a mono line holding nothing. The absence is
        // structural (`skip_serializing_if`), which is why there is no
        // empty-string case to special-case anywhere downstream.
        assert_eq!(malformed.context, None);
        assert_eq!(unsupported.context, None);
        // Codes are distinct from each other and from the two cap codes.
        let codes = [
            malformed.code.as_str(),
            unsupported.code.as_str(),
            "image.too_many_pixels",
            "image.too_many_bytes",
        ];
        for (i, a) in codes.iter().enumerate() {
            for b in &codes[i + 1..] {
                assert_ne!(a, b, "refusal codes must not collide");
            }
        }
    }

    #[test]
    fn pixel_refusal_outranks_byte_refusal_when_both_caps_blow() {
        // A 1 MiB-plus file declaring 12 Mpx: the actionable reason is the pixel
        // count (resizing it is the only fix that helps; trimming bytes off a
        // header already inside the size budget is not). The domain layer orders
        // its gates this way; this asserts the *application* surfaces that order
        // rather than re-deriving it.
        let mut both = png(4000, 3000);
        both.resize(MAX_IMAGE_COMPRESSED_BYTES_PER_SIDE + 1, 0x20);
        let error = gate(&both).expect_err("over both caps must refuse");
        assert_eq!(error.code, "image.too_many_pixels");
        // 4000 × 3000 is the header's own claim, so the measured number is
        // arithmetic on the fixture, not a second magic value.
        assert_eq!(
            error.context.as_deref(),
            Some(format!(
                "docs/logo.png: {} / {MAX_IMAGE_PIXELS_PER_SIDE} px",
                4000u64 * 3000
            ))
            .as_deref()
        );
    }
}
