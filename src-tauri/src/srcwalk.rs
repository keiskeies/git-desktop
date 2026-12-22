//! Source walking shared by the shell's two self-checking ledgers.
//!
//! Compiled only for tests, declared `#[cfg(test)] mod srcwalk;` in `main.rs`. Both ledgers are
//! source walks: [`crate::blocking`]'s classifies every handler by which executor it submits to
//! (DESIGN.md 4.12.3 「禁止在 tokio 上跑 git」), and [`crate::request`]'s classifies every handler
//! by whether it writes the record behind the 「诊断编号」 (DESIGN.md 4.12.4). Neither property is
//! visible to the compiler, so both read this crate's own files from disk and assert the shape
//! they require.
//!
//! A source walk fails by *skipping*, and a skipped handler is worse than an absent one: the
//! ledger reads as complete while the next handler written into the skipped region is never
//! classified. So the one rule both walkers need — how to keep a file's test fixtures out of the
//! read without losing production code — lives here once, with the two cases that proved the
//! obvious implementations of it wrong.
#![allow(dead_code)]

/// Returns `text` with every item governed by `#[cfg(test)]` removed and everything else intact.
///
/// The ledgers must not read their own fixtures back as call sites: `request.rs`'s tests contain
/// `#[tauri::command]` text on purpose, and a walk that read it would classify a handler that
/// does not exist. Removing the *test items* is the rule; two simpler ones were tried and both
/// silently erased production code:
///
/// - Searching for `#[cfg(test)]` anywhere in the text. The attribute is not exclusive to
///   modules — [`crate::launch`] puts one on a test-only *method* of `PendingLaunches` — so the
///   search matched mid-file and erased everything below it.
/// - Cutting at a module-level attribute, on the assumption that a file's tests come last. Rust
///   module declarations come *first*: `main.rs`'s `#[cfg(test)] mod srcwalk;` sits in the module
///   list at line 14, so this rule erased that file's 45 commands and every ledger downstream of
///   them — while still reading as a complete, passing inventory.
///
/// Both failures are the silent kind, which is why the replacement removes *exactly the governed
/// item* and nothing else, so no ordering assumption is left to break. The ledgers' own
/// cross-checks — `request` compares against `main.rs`'s `generate_handler!` list and both
/// compare against a floor on the command count — are the loud backstop if this removal ever
/// over- or under-reaches.
pub(crate) fn without_test_items(text: &str) -> String {
    const MARK: &str = "#[cfg(test)]";
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < lines.len() {
        if lines[index].trim_end().trim_start() != MARK {
            out.push_str(lines[index]);
            index += 1;
            continue;
        }
        // Additional attributes between this one and the item belong to the same item
        // (`#[cfg(test)] #[allow(dead_code)] mod tests {}` is ordinary Rust).
        let mut last_attribute = index;
        while last_attribute + 1 < lines.len()
            && lines[last_attribute + 1].trim_start().starts_with("#[")
        {
            last_attribute += 1;
        }
        match item_end(&lines, last_attribute + 1) {
            Some(end) => index = end + 1,
            // An item this scanner cannot delimit is kept whole rather than dropped: an item the
            // ledgers still see is a handler they can complain about, while one removed on a
            // guess is exactly the silent gap this module exists to close.
            None => {
                for line in &lines[index..=last_attribute] {
                    out.push_str(line);
                }
                index = last_attribute + 1;
            }
        }
    }
    out
}

/// Where the item declared on or after line `at` ends, as the index of its last line.
///
/// Two shapes exist for the items a `#[cfg(test)]` governs in this crate: a braced item (`mod
/// tests { … }`, a test-only method) ends where its opening brace closes, and a semicolon item
/// (`mod srcwalk;`, `use …;`) ends at its semicolon. Braces are counted through a scanner that
/// skips comments, strings and char literals, because a test fixture whose text contains `{` —
/// `request.rs`'s accept/reject table and `blocking.rs`'s fragments are full of them — would
/// otherwise end the item early and hand the rest of the module back to the walk.
///
/// Returns `None` when neither terminator is reached, which [`without_test_items`] treats as
/// "keep it". Char literals are the one place where a byte is not self-identifying — a `'` is a
/// lifetime or a literal depending on what follows — so [`char_literal`] decides from the
/// lookahead rather than from the quote, and a lifetime list (`<'a, 'b>`) stays in code state.
fn item_end(lines: &[&str], at: usize) -> Option<usize> {
    let mut state = Scan::Code;
    let mut depth = 0i32;
    let mut opened = false;
    let mut index = at;
    while index < lines.len() {
        let chars: Vec<char> = lines[index].chars().collect();
        let mut cursor = 0usize;
        while cursor < chars.len() {
            let ch = chars[cursor];
            match state {
                Scan::Code => {
                    if ch == '/' && chars.get(cursor + 1) == Some(&'/') {
                        break;
                    }
                    if ch == '/' && chars.get(cursor + 1) == Some(&'*') {
                        state = Scan::Block(1);
                        cursor += 2;
                        continue;
                    }
                    if ch == '"' {
                        state = Scan::Str;
                    } else if ch == 'r' {
                        if let Some(hashes) = raw_string(&chars, cursor) {
                            state = Scan::Raw(hashes);
                            cursor += 1 + hashes + 1;
                            continue;
                        }
                    } else if ch == '\'' && char_literal(&chars, cursor) {
                        state = Scan::Char;
                    } else if ch == '{' {
                        if opened {
                            depth += 1;
                        } else {
                            opened = true;
                            depth = 1;
                        }
                    } else if ch == '}' && opened {
                        depth -= 1;
                        if depth == 0 {
                            return Some(index);
                        }
                    } else if ch == ';' && !opened {
                        return Some(index);
                    }
                }
                Scan::Block(n) => {
                    if ch == '*' && chars.get(cursor + 1) == Some(&'/') {
                        if n == 1 {
                            state = Scan::Code;
                        } else {
                            state = Scan::Block(n - 1);
                        }
                        cursor += 2;
                        continue;
                    }
                    if ch == '/' && chars.get(cursor + 1) == Some(&'*') {
                        state = Scan::Block(n + 1);
                        cursor += 2;
                        continue;
                    }
                }
                Scan::Str => match ch {
                    '\\' => cursor += 1,
                    '"' => state = Scan::Code,
                    _ => {}
                },
                Scan::Raw(hashes) => {
                    if ch == '"' && ends_raw(&chars, cursor, hashes) {
                        cursor += 1 + hashes;
                        state = Scan::Code;
                        continue;
                    }
                }
                Scan::Char => match ch {
                    '\\' => cursor += 1,
                    '\'' => state = Scan::Code,
                    _ => {}
                },
            }
            cursor += 1;
        }
        // The state carries across the line break deliberately: a block comment, a string
        // ending in a `\` escape and a raw string are all multi-line, and `Char` cannot be
        // because [`char_literal`] only opens it when the closing quote is on this line.
        index += 1;
    }
    None
}

/// Which line-comment/block-comment/string state the scanner is in.
enum Scan {
    Code,
    Block(u32),
    Str,
    Raw(usize),
    Char,
}

/// `r#"…"#` opener at `at`, as the number of hashes.
fn raw_string(chars: &[char], at: usize) -> Option<usize> {
    let mut cursor = at + 1;
    let mut hashes = 0usize;
    while chars.get(cursor) == Some(&'#') {
        hashes += 1;
        cursor += 1;
    }
    (chars.get(cursor) == Some(&'"')).then_some(hashes)
}

/// Whether the `"` at `at` closes a raw string with `hashes` hashes.
fn ends_raw(chars: &[char], at: usize, hashes: usize) -> bool {
    (0..hashes).all(|offset| chars.get(at + 1 + offset) == Some(&'#'))
}

/// Whether the `'` at `at` opens a char literal rather than a lifetime.
///
/// The distinction cannot be made from the opening quote alone — `'a` is a lifetime and `'a'` is
/// a literal — so it is made from what follows: a literal closes within two characters of the one
/// that opens it, or after one backslash escape (`'\''`, `'\\'`, `'\u{1F600}'`). A lifetime is
/// followed by an identifier and then something that is not a quote, which is what both `'a,` in
/// a generic list and `&'static str` look like. Guessing the other way would send the scanner
/// into string state on every `impl<'a>` in a test module and lose the file.
fn char_literal(chars: &[char], at: usize) -> bool {
    let Some(&first) = chars.get(at + 1) else {
        return false;
    };
    if first == '\'' {
        // `''` is not a literal in Rust; a doubled quote in code is a lifetime boundary.
        return false;
    }
    if first != '\\' {
        return chars.get(at + 2) == Some(&'\'');
    }
    let Some(&second) = chars.get(at + 2) else {
        return false;
    };
    if second != 'u' {
        return chars.get(at + 3) == Some(&'\'');
    }
    // `\u{…}` is the only escape whose length is not fixed.
    match chars[at + 3..].iter().position(|&c| c == '}') {
        Some(offset) => chars.get(at + 3 + offset + 1) == Some(&'\''),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The removal, on its own rather than through either walker.
    ///
    /// This is the check that a source is read *whole*: a walker can only report what survives
    /// the removal, so a removal that fires too widely makes every coverage assertion
    /// downstream of it quietly true. The cases are the positions the attribute really occurs
    /// in, plus the shapes the scanner has to see through.
    #[test]
    fn the_removal_drops_the_test_item_and_nothing_else() {
        const MOD: &str = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\nfn b() {}\n";
        assert_eq!(without_test_items(MOD), "fn a() {}\nfn b() {}\n");

        const METHOD: &str =
            "impl S {\n    #[cfg(test)]\n    fn t(&self) {}\n    fn u(&self) {}\n}\n";
        assert_eq!(
            without_test_items(METHOD),
            "impl S {\n    fn u(&self) {}\n}\n"
        );

        // The declaration that broke the tail-cut rule: a test-only module of its own file,
        // declared where Rust declarations go. `fn b` is the 45 commands in `main.rs`.
        const DECL: &str = "#![allow(dead_code)]\nmod a;\n#[cfg(test)]\nmod srcwalk;\nmod b;\n#[tauri::command]\nasync fn b() {}\n";
        let kept = without_test_items(DECL);
        assert!(
            !kept.contains("mod srcwalk;"),
            "the test module declaration survived"
        );
        assert!(
            kept.contains("async fn b()"),
            "a command below a test declaration was erased"
        );

        // A brace inside the removed item must not end it early, and the item after it must
        // still be intact: an early end hands the rest of the module back to the walk.
        const BRACES: &str = concat!(
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    const FIXTURE: &str = \"a { b \\\" } c\";\n",
            "    // a } in a comment\n",
            "    /* another } */\n",
            "    fn t() {}\n",
            "}\n",
            "fn after() {}\n",
        );
        assert_eq!(without_test_items(BRACES), "fn after() {}\n");

        // An attribute whose item the scanner cannot delimit is kept, not dropped.
        const UNCLOSED: &str = "#[cfg(test)]\nmod tests {\n    fn t() {}\n";
        assert_eq!(without_test_items(UNCLOSED), UNCLOSED);
    }

    /// The rule asserted on the real files rather than on a fixture.
    ///
    /// `launch.rs` uses both attribute positions in one file and `main.rs` is the one with a
    /// test-only module declaration, so together they pin every case above against code that
    /// actually changes. Naming the functions that must survive separates the two failure modes:
    /// a removal that fires too widely takes the production items below the attribute, while a
    /// removal that misses its terminator leaves the fixtures in.
    #[test]
    fn the_removal_keeps_every_command_in_the_files_that_use_every_position() {
        const MAIN: &str = include_str!("main.rs");
        const LAUNCH: &str = include_str!("launch.rs");
        for (file, text) in [("main.rs", MAIN), ("launch.rs", LAUNCH)] {
            let kept = without_test_items(text);
            let before = text.matches("#[tauri::command]").count();
            let after = kept.matches("#[tauri::command]").count();
            assert_eq!(
                before, after,
                "{file} declares {before} #[tauri::command] attributes and the removal left \
                 {after} — the ledgers would classify a part of the app and report nothing",
            );
        }
        let kept = without_test_items(LAUNCH);
        for production in ["deliver_to_window", "open_new_window", "startup_request"] {
            assert!(
                kept.contains(&format!("pub fn {production}")),
                "`{production}` is production code below launch.rs's inline #[cfg(test)]; \
                 losing it means the removal is not bounded to the governed item",
            );
        }
        assert!(
            !kept.contains("fn payloads_split_by_request_kind"),
            "launch.rs's module-level test module survived the removal",
        );
        assert!(
            !without_test_items(MAIN).contains("fn export_typescript_bindings"),
            "main.rs's test module survived the removal",
        );
    }
}
