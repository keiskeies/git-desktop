//! Source-level guard against the panic class that shipped once: raw byte-index
//! assumptions over data that comes from git. split_at on a &str at a byte index
//! that is not a char boundary crashed blame parsing; the fix probes the boundary
//! byte first (adapters/cli.rs::parse_blame_header) and the sibling fix is
//! domain/clone.rs::super_relative_path. A text scan cannot see types, so this
//! guard does not try to reason -- it pins the reviewed inventory instead. Every
//! production line that still indexes by raw byte is listed with its exact text,
//! and the test asserts the scanned multiset equals the list. A new site, or a
//! listed line silently reformatted, fails the build until a human either rewrites
//! it (probe with .get(i), or slice at an offset returned by find or char_indices,
//! both boundaries by construction) or admits it here after reading the guard that
//! makes the line safe.
//!
//! Rules over production code, with cfg(test) items masked out:
//! * .split_at( -- exact-line multiset SPLIT_AT_ALLOWED.
//! * .as_bytes()[ -- exact-line multiset AS_BYTES_ALLOWED. Indexing a &[u8] can
//!   never hit a char boundary but can leave the buffer, so each line earns its
//!   place by a length guard visible on that line or the one above it.
//! * to_str() or from_utf8( followed by a real unwrap or expect -- forbidden
//!   outright. Foreign bytes answer with unwrap_or*, .ok(), or from_utf8_lossy;
//!   those spellings carry an underscore and are not matched, which is the point.
#![allow(clippy::needless_range_loop)]

use std::fs;
use std::path::{Path, PathBuf};

// Punctuation constants, so the scanner's own text and the char literals it
// matches are written identically and never collide with a pattern needle.
const SLASH: char = '/';
const QUOTE: char = '"';
const APOS: char = '\'';
const BACK: char = '\\';
const HASH: char = '#';
const LOWER_R: char = 'r';
const LBRACE: char = '{';
const RBRACE: char = '}';

const CFG_PREFIX: &str = "#[cfg(";
const TEST: &str = "test";
const NOT_TEST: &str = "not(test)";
const HASH_ATTR: &str = "#";
const SLASH_SLASH: &str = "//";
const UNWRAP: &str = "unwrap(";
const EXPECT: &str = "expect(";
const SPLIT_NEEDLE: &str = ".split_at(";
const BYTES_NEEDLE: &str = ".as_bytes()[";
const TO_STR: &str = "to_str()";
const FROM_UTF8: &str = "from_utf8(";
const RS: &str = "rs";

/// &str splits by raw byte that a human has audited.
const SPLIT_AT_ALLOWED: &[&str] = &[
    // parse_blame_header: byte 40 is probed to be an ASCII space first, and an
    // ASCII space byte is itself a char boundary, so the split cannot panic.
    "let (hex, rest) = line.split_at(40);",
    // super_relative_path: byte given.len() is probed to be an ASCII slash.
    "let (prefix, rest) = git_destination.split_at(given.len());",
    // Two &[u8] porcelain records: byte slices, where a boundary panic is
    // impossible anyway, and the index comes from locating this same tab byte.
    "let (header, path_field) = record.split_at(tab);",
    "let (header, path_field) = record.split_at(tab);",
];

/// Direct byte indexing a human has audited.
const AS_BYTES_ALLOWED: &[&str] = &[
    // one-byte host: host.len() == 1 bounds the index.
    "if host.len() == 1 && host.as_bytes()[0].is_ascii_alphabetic() {",
    // ids.rs: len() > prefix.0.len() and starts_with guard the line above.
    "&& self.0.as_bytes()[prefix.0.len()] == b'/')",
    // console clip inside the text.len() > MAX branch; a cut that splits a char
    // is recovered by the lossy conversion applied to both halves.
    "&text.as_bytes()[..crate::app::MAX_CONSOLE_OUTPUT_BYTES],",
    // porcelain v2 field dispatch: the token.is_empty() case returned already.
    "match token.as_bytes()[0] {",
    // scheme probe: scheme.len() < MIN_SCHEME_LEN (two) returns first.
    "if scheme.len() < MIN_SCHEME_LEN || !scheme.as_bytes()[0].is_ascii_alphabetic() {",
];

#[derive(Debug)]
struct Hit {
    file: String,
    line: usize,
    text: String,
}

fn push(hits: &mut Vec<Hit>, file: &str, number: usize, text: &str) {
    hits.push(Hit {
        file: file.to_string(),
        line: number + 1,
        text: text.to_string(),
    });
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|ext| ext == RS) {
            out.push(path);
        }
    }
}

/// The line with comments and literal *contents* removed, so braces and patterns
/// inside strings, char literals, raw strings, and line comments neither count nor
/// match. String escapes are stepped over one character at a time, which also
/// keeps numeric unicode escapes from ending a literal early. One limitation is
/// accepted: a literal spanning lines can shift brace counting by a line, which
/// would widen a mask by a line -- and a multiset that no longer matches fails
/// loudly, so the imprecision cannot hide a new site.
fn significant(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == SLASH && chars.get(i + 1) == Some(&SLASH) {
            break;
        }
        if c == QUOTE {
            i += 1;
            while i < chars.len() {
                match chars[i] {
                    BACK => i += 1,
                    QUOTE => break,
                    _ => {}
                }
                i += 1;
            }
        } else if c == LOWER_R && matches!(chars.get(i + 1), Some(&QUOTE) | Some(&HASH)) {
            let mut hashes = 0usize;
            let mut j = i + 1;
            while chars.get(j) == Some(&HASH) {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&QUOTE) {
                j += 1;
                let mut close = String::from(QUOTE);
                for _ in 0..hashes {
                    close.push(HASH);
                }
                let rest: String = chars[j..].iter().collect();
                i = match rest.find(&close) {
                    Some(offset) => j + offset + close.chars().count(),
                    None => chars.len(),
                };
                continue;
            }
            out.push(c);
        } else if c == APOS {
            // A char literal closes within the line; anything else that opens
            // with an apostrophe (a lifetime, or the numeric unicode escape
            // spelling of a quote) is ordinary text here.
            let mut j = i + 1;
            if chars.get(j) == Some(&BACK) {
                j += 1;
            }
            j += 1;
            if chars.get(j) == Some(&APOS) {
                i = j + 1;
                continue;
            }
            out.push(c);
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// Index of the line closing the brace opened at or after 'start', or the end
/// of the file when the brace never closes.
fn module_end(lines: &[String], start: usize) -> usize {
    let mut depth = 0i32;
    let mut opened = false;
    for index in start..lines.len() {
        for c in significant(&lines[index]).chars() {
            if c == LBRACE {
                depth += 1;
                opened = true;
            } else if c == RBRACE {
                depth -= 1;
            }
        }
        if opened && depth <= 0 {
            return index;
        }
    }
    lines.len()
}

/// Lines belonging to items gated on cfg(test). Test builds are not the shipped
/// binary, so fixtures -- whether a mod of tests or a helper compiled only for
/// tests -- may slice freely: a panicking fixture fails in review and ships
/// nothing, and they are where the deliberately hostile byte sequences live. An
/// attribute whose item opens no brace masks nothing (a use or a signature carries
/// no executable pattern); cfg(not(test)) is production and stays under the rules.
fn masked(lines: &[String]) -> Vec<bool> {
    let mut mask = vec![false; lines.len()];
    for index in 0..lines.len() {
        let trimmed = lines[index].trim();
        if !(trimmed.starts_with(CFG_PREFIX) && trimmed.contains(TEST)) {
            continue;
        }
        let compact: String = trimmed.chars().filter(|c| *c != ' ').collect();
        if compact.contains(NOT_TEST) {
            continue;
        }
        let mut probe = index + 1;
        while probe < lines.len() {
            let head = lines[probe].trim();
            if head.is_empty() || head.starts_with(HASH_ATTR) || head.starts_with(SLASH_SLASH) {
                probe += 1;
                continue;
            }
            break;
        }
        if probe < lines.len() && significant(&lines[probe]).contains(LBRACE) {
            let end = module_end(lines, probe);
            for slot in mask.iter_mut().take(end + 1).skip(probe) {
                *slot = true;
            }
        }
    }
    mask
}

/// A real "unwrap(" or "expect(" call. "unwrap_or(" and
/// "unwrap_or_else(" carry an underscore and never match -- exactly the
/// graceful spellings production standardised on.
fn is_unwrap_call(rest: &str) -> bool {
    rest.contains(UNWRAP) || rest.contains(EXPECT)
}

fn scan(
    rel: &str,
    lines: &[String],
    split: &mut Vec<Hit>,
    bytes: &mut Vec<Hit>,
    utf8: &mut Vec<Hit>,
) {
    let mask = masked(lines);
    for (number, raw) in lines.iter().enumerate() {
        if mask[number] {
            continue;
        }
        let text = significant(raw).trim().to_string();
        if text.is_empty() {
            continue;
        }
        if text.contains(SPLIT_NEEDLE) {
            push(split, rel, number, &text);
        }
        if text.contains(BYTES_NEEDLE) {
            push(bytes, rel, number, &text);
        }
        for needle in [TO_STR, FROM_UTF8] {
            if let Some(at) = text.find(needle) {
                if is_unwrap_call(&text[at + needle.len()..]) {
                    push(utf8, rel, number, &text);
                    break;
                }
            }
        }
    }
}

fn multiset(hits: &[Hit]) -> Vec<String> {
    let mut sorted: Vec<String> = hits.iter().map(|hit| hit.text.clone()).collect();
    sorted.sort();
    sorted
}

fn allowed(texts: &[&str]) -> Vec<String> {
    let mut sorted: Vec<String> = texts
        .iter()
        .map(|line| significant(line).trim().to_string())
        .collect();
    sorted.sort();
    sorted
}

fn production_hits() -> (Vec<Hit>, Vec<Hit>, Vec<Hit>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    assert!(
        files.len() > 90,
        "the walk found only {} .rs files; the guard would be vacuous",
        files.len()
    );
    let (mut split, mut bytes, mut utf8) = (Vec::new(), Vec::new(), Vec::new());
    for path in &files {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        let lines: Vec<String> = source.lines().map(str::to_string).collect();
        let rel = path
            .strip_prefix(&root)
            .map(|p| {
                p.display()
                    .to_string()
                    .replace(std::path::MAIN_SEPARATOR, "/")
            })
            .unwrap_or_default();
        scan(&rel, &lines, &mut split, &mut bytes, &mut utf8);
    }
    (split, bytes, utf8)
}

#[test]
fn byte_indexing_inventory_is_exact() {
    let (split, bytes, utf8) = production_hits();
    assert_eq!(
        multiset(&split),
        allowed(SPLIT_AT_ALLOWED),
        "a .split_at( production site appeared, vanished, or was reformatted: {split:?}"
    );
    assert_eq!(
        multiset(&bytes),
        allowed(AS_BYTES_ALLOWED),
        "a .as_bytes()[ production site appeared, vanished, or was reformatted: {bytes:?}"
    );
    assert!(
        utf8.is_empty(),
        "foreign bytes must degrade rather than panic; offenders: {utf8:?}"
    );
}

/// The guard's own contract: a hostile line is reported even buried in
/// plausible code, a graceful spelling is not, prose and string contents do not
/// count, and a cfg(test) item masks its own body only.
#[test]
fn the_guard_reports_synthetic_sites_and_stays_quiet_about_the_rest() {
    let source: Vec<String> = vec![
        "fn probe(s: &str, path: &Path, v: Vec<u8>) {",
        "    let (a, b) = s.split_at(3);",
        "    let x = s.as_bytes()[1];",
        "    let y = path.to_str().unwrap();",
        "    let z = String::from_utf8(v).expect(\"u\");",
        "    let fine = path.to_str().unwrap_or(\"\");",
        "    // s.split_at(9) is prose in a comment",
        "    let quoted = \"split_at(7)\";",
        "#[cfg(test)]",
        "mod hidden {",
        "    fn t() {",
        "        let _ = s.split_at(3);",
        "        let _ = path.to_str().unwrap();",
        "    }",
        "}",
        "}",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let (mut split, mut bytes, mut utf8) = (Vec::new(), Vec::new(), Vec::new());
    scan("probe.rs", &source, &mut split, &mut bytes, &mut utf8);
    for hit in split.iter().chain(bytes.iter()).chain(utf8.iter()) {
        assert_eq!(hit.file, "probe.rs", "hits carry their file for the report");
    }
    assert_eq!(
        split.iter().map(|hit| hit.line).collect::<Vec<_>>(),
        vec![2]
    );
    assert_eq!(
        bytes.iter().map(|hit| hit.line).collect::<Vec<_>>(),
        vec![3]
    );
    assert_eq!(
        utf8.iter().map(|hit| hit.line).collect::<Vec<_>>(),
        vec![4, 5]
    );
}
