use std::fmt;

/// Git's own binary heuristic looks at the first 8000 bytes; we reuse that
/// window instead of an arbitrary one (DESIGN.md 5.4 binary notice).
pub const BINARY_SNIFF_BYTES: usize = 8000;

/// Viewer guard: files beyond 1 MiB are shown as a notice with an "open
/// externally" action instead of being rendered, keeping the webview within the
/// memory budget (DESIGN.md 3 / 5.4).
pub const LARGE_FILE_BYTES: usize = 1 << 20;

/// Standard unified-diff context (matches git's `-U3` and IDEA's default).
pub const DEFAULT_CONTEXT: usize = 3;

/// Myers is O((N+M)D); the trace snapshot is quadratic in D. We keep the exact
/// algorithm for realistic diffs and degrade to prefix/suffix blocks for huge
/// or pathologically different inputs (which are already size-screened above).
pub const MAX_MYERS_LINES: usize = 30_000;
pub const MAX_MYERS_EDIT_DISTANCE: usize = 4_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhitespaceStrategy {
    DoNotIgnore,
    TrimWhitespaces,
    IgnoreWhitespaces,
    IgnoreWhitespacesAndEmptyLines,
    IgnoreFormatting,
}

impl WhitespaceStrategy {
    /// Exact labels from the Diff toolbar `Do not ignore ⌄` menu (5.4).
    pub const fn label(self) -> &'static str {
        match self {
            Self::DoNotIgnore => "Do not ignore",
            Self::TrimWhitespaces => "Trim whitespaces",
            Self::IgnoreWhitespaces => "Ignore whitespaces",
            Self::IgnoreWhitespacesAndEmptyLines => "Ignore whitespaces and empty lines",
            Self::IgnoreFormatting => "Ignore formatting",
        }
    }

    pub const fn all() -> [WhitespaceStrategy; 5] {
        [
            Self::DoNotIgnore,
            Self::TrimWhitespaces,
            Self::IgnoreWhitespaces,
            Self::IgnoreWhitespacesAndEmptyLines,
            Self::IgnoreFormatting,
        ]
    }

    fn key(self, line: &str) -> String {
        match self {
            Self::DoNotIgnore => line.to_string(),
            Self::TrimWhitespaces => line.trim().to_string(),
            Self::IgnoreWhitespaces => line.chars().filter(|c| !c.is_whitespace()).collect(),
            Self::IgnoreWhitespacesAndEmptyLines => {
                line.chars().filter(|c| !c.is_whitespace()).collect()
            }
            Self::IgnoreFormatting => collapse_whitespace(line),
        }
    }

    fn drops_blank_blocks(self) -> bool {
        matches!(
            self,
            Self::IgnoreWhitespacesAndEmptyLines | Self::IgnoreFormatting
        )
    }
}

fn collapse_whitespace(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_ws = false;
    for ch in line.trim().chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

/// Classification used before rendering a file diff (5.4 binary/oversized).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentStatus {
    Text(Vec<u8>),
    Binary,
    Oversized,
    Absent,
}

impl ContentStatus {
    pub fn classify(bytes: &[u8]) -> Self {
        match ContentKind::of(bytes) {
            ContentKind::Text => Self::Text(bytes.to_vec()),
            ContentKind::Binary => Self::Binary,
            ContentKind::Oversized => Self::Oversized,
        }
    }
}

/// The same question as [`ContentStatus`] without its payload.
///
/// Two reasons it is a separate type rather than a method returning a reference
/// into a [`ContentStatus`]: a caller that only needs to *branch* on the answer
/// would otherwise have to materialise up to [`LARGE_FILE_BYTES`] of bytes to ask
/// it, and absence is not one of these answers — it is a property of where the
/// bytes came from, which is why [`ContentStatus`] carries an `Absent` arm and
/// this one cannot.
///
/// The important part is that [`ContentStatus::classify`] is written in terms of
/// this function instead of beside it. The diff cache asks this question a second
/// time for content it has just rendered (to decide whether an answer is worth
/// remembering), and two copies of the sniff test and the size test are two
/// chances to decide "cacheable" about content the renderer will not diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    Text,
    Binary,
    Oversized,
}

impl ContentKind {
    /// Order is load-bearing and is the renderer's, not a preference: a 4 MiB
    /// PNG is both binary and oversized, and answering `Binary` for it is what
    /// makes the binary card win over the size card.
    pub fn of(bytes: &[u8]) -> Self {
        let sniff = &bytes[..bytes.len().min(BINARY_SNIFF_BYTES)];
        if sniff.contains(&0) {
            return Self::Binary;
        }
        if bytes.len() > LARGE_FILE_BYTES {
            return Self::Oversized;
        }
        Self::Text
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStatus {
    Context,
    Removed,
    Added,
}

impl LineStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::Removed => "removed",
            Self::Added => "added",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HunkLine {
    pub left_line: Option<u32>,
    pub right_line: Option<u32>,
    pub status: LineStatus,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub left_start: u32,
    pub left_count: u32,
    pub right_start: u32,
    pub right_count: u32,
    pub lines: Vec<HunkLine>,
}

impl fmt::Display for Hunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "@@ -{},{} +{},{} @@",
            self.left_start, self.left_count, self.right_start, self.right_count
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub hunks: Vec<Hunk>,
    pub change_count: usize,
    /// Total lines on each side of the compared pair, from the split that
    /// produced the hunks.
    ///
    /// The gap the viewer needs for the collapsed-fragment placeholder
    /// (DESIGN.md 5.4, D216): the stretches *between* hunks are derivable from
    /// the hunk ranges, but the head gap (line 1 to the first hunk) and the tail
    /// gap (last hunk to EOF) are bounded by the file, not by any hunk, and the
    /// renderer has no other way to learn the file's length from a diff whose
    /// context lines are already trimmed to the viewer's setting. Carried as
    /// plain line counts of `split_lines`, so `0` for an absent side.
    pub left_lines: usize,
    pub right_lines: usize,
}

impl FileDiff {
    pub fn compute(old: &[u8], new: &[u8], strategy: WhitespaceStrategy, context: usize) -> Self {
        let old_lines = split_lines(old);
        let new_lines = split_lines(new);
        Self::compute_lines(&old_lines, &new_lines, strategy, context)
    }

    pub fn compute_with_context(
        old: &[u8],
        new: &[u8],
        strategy: WhitespaceStrategy,
        context: usize,
    ) -> Self {
        Self::compute(old, new, strategy, context)
    }

    pub fn compute_lines(
        old_lines: &[String],
        new_lines: &[String],
        strategy: WhitespaceStrategy,
        context: usize,
    ) -> Self {
        let old_keys: Vec<String> = old_lines.iter().map(|line| strategy.key(line)).collect();
        let new_keys: Vec<String> = new_lines.iter().map(|line| strategy.key(line)).collect();
        let mut blocks = change_blocks(&old_keys, &new_keys);
        if strategy.drops_blank_blocks() {
            blocks.retain(|block| !block_is_blank(block, old_lines, new_lines));
        }
        let change_count = blocks.len();
        let hunks = group_hunks(&blocks, old_lines, new_lines, context.max(1));
        Self {
            hunks,
            change_count,
            left_lines: old_lines.len(),
            right_lines: new_lines.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.change_count == 0
    }
}

/// Mirrors `git diff` line splitting: UTF-8 lossy, CRLF normalized, trailing
/// final newline does not create an extra empty line.
pub fn split_lines(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect();
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines
}

/// Whether the final line of `bytes` carries its newline.
///
/// [`split_lines`] drops this fact — that is what makes one line, not two, out
/// of `"a\n"` — so every projection that rebuilds a blob from lines has to ask
/// the side it took the last line from. Deriving it from `is_empty() ||
/// ends_with(b"\n")` (as the patch writer must, since it only sees bytes) and
/// from a bare `ends_with` (as a projection must, since it also has to cover the
/// no-lines case) are different questions; stating it once keeps the two from
/// being conflated at a call site.
pub fn tail_terminated(bytes: &[u8]) -> bool {
    bytes.last() == Some(&b'\n')
}

/// The inverse of [`split_lines`] for a projection: join lines back into a blob
/// and terminate the file the way the side that supplied the **last** line did.
///
/// `last_from_new` is decided by the caller because only the caller knows which
/// side each projected line came from. The guard is on the line count, not on the
/// joined bytes: a projection of one blank line joins to `""` and is still the
/// file `"\n"`, while a projection of *no* lines is the empty file and has no
/// terminator to inherit — `"a\n"` and `""` are different files, and inventing the
/// difference is how a partial stage silently rewrites a line nobody selected.
///
/// Both staging tiers call this (line tier `stage_lines::project_index`, hunk
/// tier `hunk_grain::project_hunks`) rather than agreeing on the rule twice.
pub fn join_projected(
    lines: &[String],
    old_bytes: &[u8],
    new_bytes: &[u8],
    last_from_new: bool,
) -> Vec<u8> {
    let terminated = if last_from_new {
        tail_terminated(new_bytes)
    } else {
        tail_terminated(old_bytes)
    };
    let mut bytes = lines.join("\n").into_bytes();
    if !lines.is_empty() && terminated {
        bytes.push(b'\n');
    }
    bytes
}

/// `Copy` so a walker can read a row out of a slice without cloning it: an op is
/// three `usize` at most, and the segment walk asks the same row twice (once to
/// classify the run, once for its advance).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Keep { old: usize, new: usize },
    Del { old: usize },
    Ins { new: usize },
}

impl Op {
    /// Lines this op consumes on the old and new side. The one place that table
    /// is written: a walker that matched the variants itself had to either claim
    /// an arm was impossible or panic if it wasn't, so the walk reads these two
    /// numbers instead and a fourth variant becomes a compile error here.
    pub(crate) fn advance(self) -> (usize, usize) {
        match self {
            Op::Keep { .. } => (1, 1),
            Op::Del { .. } => (1, 0),
            Op::Ins { .. } => (0, 1),
        }
    }

    /// Whether this op belongs to a shared run rather than a change run — the
    /// only classification a segment walk needs before it starts summing rows.
    pub(crate) fn is_keep(self) -> bool {
        matches!(self, Op::Keep { .. })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Block {
    old_start: usize,
    old_len: usize,
    new_start: usize,
    new_len: usize,
}

fn change_blocks(old_keys: &[String], new_keys: &[String]) -> Vec<Block> {
    let ops = diff_ops(old_keys, new_keys);
    let mut blocks = Vec::new();
    let mut current: Option<Block> = None;
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    for op in ops {
        let (old_step, new_step) = op.advance();
        if op.is_keep() {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
        } else {
            let block = current.get_or_insert_with(|| Block {
                old_start: old_pos,
                new_start: new_pos,
                ..Block::default()
            });
            block.old_len += old_step;
            block.new_len += new_step;
        }
        old_pos += old_step;
        new_pos += new_step;
    }
    if let Some(block) = current {
        blocks.push(block);
    }
    blocks
}

fn block_is_blank(block: &Block, old_lines: &[String], new_lines: &[String]) -> bool {
    let old_blank = (block.old_start..block.old_start + block.old_len).all(|index| {
        old_lines
            .get(index)
            .is_none_or(|line| line.trim().is_empty())
    });
    let new_blank = (block.new_start..block.new_start + block.new_len).all(|index| {
        new_lines
            .get(index)
            .is_none_or(|line| line.trim().is_empty())
    });
    old_blank && new_blank
}

fn diff_ops(old_keys: &[String], new_keys: &[String]) -> Vec<Op> {
    let total = old_keys.len() + new_keys.len();
    if total == 0 {
        return Vec::new();
    }
    if total > MAX_MYERS_LINES {
        return coarse_ops(old_keys, new_keys);
    }
    match myers_ops(old_keys, new_keys) {
        Some(ops) => ops,
        None => coarse_ops(old_keys, new_keys),
    }
}

/// Degraded diff for oversized/pathological inputs: shared prefix and suffix,
/// everything between is one replacement block. Deterministic and bounded.
fn coarse_ops(old_keys: &[String], new_keys: &[String]) -> Vec<Op> {
    let prefix = old_keys
        .iter()
        .zip(new_keys.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let max_suffix = old_keys.len().min(new_keys.len()) - prefix;
    let suffix = old_keys
        .iter()
        .rev()
        .zip(new_keys.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    let mut ops = Vec::with_capacity(old_keys.len() + new_keys.len());
    for index in 0..prefix {
        ops.push(Op::Keep {
            old: index,
            new: index,
        });
    }
    for index in prefix..old_keys.len() - suffix {
        ops.push(Op::Del { old: index });
    }
    for index in prefix..new_keys.len() - suffix {
        ops.push(Op::Ins { new: index });
    }
    for offset in 0..suffix {
        ops.push(Op::Keep {
            old: old_keys.len() - suffix + offset,
            new: new_keys.len() - suffix + offset,
        });
    }
    ops
}

pub(crate) fn myers_ops(a: &[String], b: &[String]) -> Option<Vec<Op>> {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let max_d = (n + m) as usize;
    let limit = max_d.min(MAX_MYERS_EDIT_DISTANCE);
    let offset = max_d as isize + 1;
    let width = 2 * max_d + 3;
    let mut v = vec![0isize; width];
    let mut trace: Vec<Vec<isize>> = Vec::with_capacity(limit + 1);
    let mut found = false;

    for d in 0..=limit as isize {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let idx = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                found = true;
                break;
            }
            k += 2;
        }
        if found {
            break;
        }
    }
    if !found {
        return None;
    }

    let mut ops = Vec::new();
    let mut x = n;
    let mut y = m;
    for d in (0..trace.len()).rev() {
        let v = &trace[d];
        let k = x - y;
        let d_isize = d as isize;
        let prev_k = if k == -d_isize
            || (k != d_isize && v[(k - 1 + offset) as usize] < v[(k + 1 + offset) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = if d == 0 {
            0
        } else {
            v[(prev_k + offset) as usize]
        };
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(Op::Keep {
                old: (x - 1) as usize,
                new: (y - 1) as usize,
            });
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                ops.push(Op::Ins {
                    new: (y - 1) as usize,
                });
                y -= 1;
            } else {
                ops.push(Op::Del {
                    old: (x - 1) as usize,
                });
                x -= 1;
            }
        }
    }
    ops.reverse();
    Some(ops)
}

fn group_hunks(
    blocks: &[Block],
    old_lines: &[String],
    new_lines: &[String],
    context: usize,
) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    let mut index = 0;
    while index < blocks.len() {
        let group_start = index;
        let mut group_end = index;
        while group_end + 1 < blocks.len() {
            let current = &blocks[group_end];
            let next = &blocks[group_end + 1];
            let gap = next
                .old_start
                .saturating_sub(current.old_start + current.old_len);
            if gap <= 2 * context {
                group_end += 1;
            } else {
                break;
            }
        }

        let first = &blocks[group_start];
        let last = &blocks[group_end];
        let last_old_end = last.old_start + last.old_len;
        let last_new_end = last.new_start + last.new_len;
        let before = context.min(first.old_start).min(first.new_start);
        let after = context
            .min(old_lines.len().saturating_sub(last_old_end))
            .min(new_lines.len().saturating_sub(last_new_end));
        let hunk_old_start = first.old_start - before;
        let hunk_new_start = first.new_start - before;
        let hunk_old_end = last_old_end + after;
        let hunk_new_end = last_new_end + after;

        let mut lines: Vec<HunkLine> = Vec::new();
        let mut old_cursor = hunk_old_start;
        let mut new_cursor = hunk_new_start;
        for block in &blocks[group_start..=group_end] {
            while old_cursor < block.old_start {
                lines.push(HunkLine {
                    left_line: Some((old_cursor + 1) as u32),
                    right_line: Some((new_cursor + 1) as u32),
                    status: LineStatus::Context,
                    text: old_lines[old_cursor].clone(),
                });
                old_cursor += 1;
                new_cursor += 1;
            }
            for offset in 0..block.old_len {
                let line = block.old_start + offset;
                lines.push(HunkLine {
                    left_line: Some((line + 1) as u32),
                    right_line: None,
                    status: LineStatus::Removed,
                    text: old_lines[line].clone(),
                });
            }
            for offset in 0..block.new_len {
                let line = block.new_start + offset;
                lines.push(HunkLine {
                    left_line: None,
                    right_line: Some((line + 1) as u32),
                    status: LineStatus::Added,
                    text: new_lines[line].clone(),
                });
            }
            old_cursor = block.old_start + block.old_len;
            new_cursor = block.new_start + block.new_len;
        }
        while old_cursor < hunk_old_end {
            lines.push(HunkLine {
                left_line: Some((old_cursor + 1) as u32),
                right_line: Some((new_cursor + 1) as u32),
                status: LineStatus::Context,
                text: old_lines[old_cursor].clone(),
            });
            old_cursor += 1;
            new_cursor += 1;
        }

        let left_count = (hunk_old_end - hunk_old_start) as u32;
        let right_count = (hunk_new_end - hunk_new_start) as u32;
        hunks.push(Hunk {
            left_start: if left_count == 0 {
                hunk_old_start as u32
            } else {
                (hunk_old_start + 1) as u32
            },
            left_count,
            right_start: if right_count == 0 {
                hunk_new_start as u32
            } else {
                (hunk_new_start + 1) as u32
            },
            right_count,
            lines,
        });
        index = group_end + 1;
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Vec<u8> {
        value.as_bytes().to_vec()
    }

    fn statuses(diff: &FileDiff) -> Vec<LineStatus> {
        diff.hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter().map(|line| line.status))
            .collect()
    }

    #[test]
    fn split_lines_handles_crlf_and_trailing_newline() {
        assert_eq!(split_lines(b""), Vec::<String>::new());
        assert_eq!(split_lines(b"a\nb\n"), vec!["a", "b"]);
        assert_eq!(split_lines(b"a\r\nb"), vec!["a", "b"]);
        assert_eq!(split_lines(b"a\n\n"), vec!["a", ""]);
    }

    #[test]
    fn identical_files_have_no_hunks() {
        let diff = FileDiff::compute(
            b"a\nb\n",
            b"a\nb\n",
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        assert!(diff.hunks.is_empty());
        assert_eq!(diff.change_count, 0);
    }

    #[test]
    fn replacement_emits_removed_then_added() {
        let diff = FileDiff::compute(
            b"a\nb\nc\n",
            b"a\nB\nc\n",
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        assert_eq!(diff.change_count, 1);
        assert_eq!(
            statuses(&diff),
            vec![
                LineStatus::Context,
                LineStatus::Removed,
                LineStatus::Added,
                LineStatus::Context
            ]
        );
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.to_string(), "@@ -1,3 +1,3 @@");
        assert_eq!(hunk.lines[1].left_line, Some(2));
        assert_eq!(hunk.lines[2].right_line, Some(2));
    }

    #[test]
    fn pure_insert_has_empty_left_range() {
        let diff = FileDiff::compute(
            b"a\nb\n",
            b"a\nx\nb\n",
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.left_count, 2); // context rows
        let added = hunk
            .lines
            .iter()
            .find(|line| line.status == LineStatus::Added)
            .unwrap();
        assert_eq!(added.left_line, None);
        assert_eq!(added.right_line, Some(2));
    }

    #[test]
    fn insert_into_empty_file_uses_zero_header() {
        let diff = FileDiff::compute(
            b"",
            b"x\n",
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.to_string(), "@@ -0,0 +1,1 @@");
        assert_eq!(hunk.lines.len(), 1);
    }

    #[test]
    fn pure_delete_has_zero_right_start() {
        let diff = FileDiff::compute(
            b"x\n",
            b"",
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.to_string(), "@@ -1,1 +0,0 @@");
        assert_eq!(hunk.lines[0].status, LineStatus::Removed);
    }

    #[test]
    fn trim_whitespace_collapses_trailing_difference() {
        let a = text("b \n");
        let b = text("b\n");
        assert_eq!(
            FileDiff::compute(&a, &b, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT)
                .change_count,
            1
        );
        assert_eq!(
            FileDiff::compute(&a, &b, WhitespaceStrategy::TrimWhitespaces, DEFAULT_CONTEXT)
                .change_count,
            0
        );
    }

    #[test]
    fn ignore_whitespaces_handles_indentation() {
        let a = text("  let x = 1;\n");
        let b = text("\tlet x = 1;\n");
        assert_eq!(
            FileDiff::compute(
                &a,
                &b,
                WhitespaceStrategy::IgnoreWhitespaces,
                DEFAULT_CONTEXT
            )
            .change_count,
            0
        );
    }

    #[test]
    fn ignore_empty_lines_drops_blank_line_moves() {
        let a = text("a\n\nb\n");
        let b = text("a\nb\n");
        assert_eq!(
            FileDiff::compute(&a, &b, WhitespaceStrategy::DoNotIgnore, DEFAULT_CONTEXT)
                .change_count,
            1
        );
        assert_eq!(
            FileDiff::compute(
                &a,
                &b,
                WhitespaceStrategy::IgnoreWhitespacesAndEmptyLines,
                DEFAULT_CONTEXT
            )
            .change_count,
            0
        );
    }

    #[test]
    fn ignore_formatting_collapses_internal_runs() {
        let a = text("a    b\n");
        let b = text("a b\n");
        assert_eq!(
            FileDiff::compute(
                &a,
                &b,
                WhitespaceStrategy::IgnoreFormatting,
                DEFAULT_CONTEXT
            )
            .change_count,
            0
        );
        assert_eq!(
            FileDiff::compute(
                &a,
                &b,
                WhitespaceStrategy::IgnoreWhitespaces,
                DEFAULT_CONTEXT
            )
            .change_count,
            0
        );
    }

    #[test]
    fn distant_blocks_split_and_near_blocks_merge() {
        let old = (0..20).map(|i| format!("line{i}\n")).collect::<String>();
        let mut new_lines: Vec<String> = (0..20).map(|i| format!("line{i}")).collect();
        new_lines[1] = "changed1".into();
        new_lines[18] = "changed18".into();
        let new = new_lines.join("\n");
        let diff = FileDiff::compute(
            old.as_bytes(),
            new.as_bytes(),
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        assert_eq!(diff.change_count, 2);
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(diff.hunks[0].left_start, 1);
        assert_eq!(diff.hunks[1].left_start, 16);
    }

    #[test]
    fn one_line_gap_merges_into_single_hunk() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\nD\ne\n";
        let diff = FileDiff::compute(
            old.as_bytes(),
            new.as_bytes(),
            WhitespaceStrategy::DoNotIgnore,
            DEFAULT_CONTEXT,
        );
        assert_eq!(diff.change_count, 2);
        assert_eq!(diff.hunks.len(), 1);
    }

    #[test]
    fn content_classification() {
        assert_eq!(ContentStatus::classify(&[0, 1, 2]), ContentStatus::Binary);
        assert_eq!(
            ContentStatus::classify(b"hello"),
            ContentStatus::Text(b"hello".to_vec())
        );
        let big = vec![b'a'; LARGE_FILE_BYTES + 1];
        assert_eq!(ContentStatus::classify(&big), ContentStatus::Oversized);
        let mut late_nul = vec![b'a'; BINARY_SNIFF_BYTES + 1];
        late_nul.push(0);
        assert_eq!(
            ContentStatus::classify(&late_nul),
            ContentStatus::Text(late_nul)
        );
    }

    #[test]
    fn coarse_fallback_keeps_prefix_and_suffix() {
        let a: Vec<String> = (0..40).map(|i| format!("a{i}")).collect();
        let b: Vec<String> = (0..40).map(|i| format!("b{i}")).collect();
        let ops = coarse_ops(&a, &b);
        assert!(matches!(ops.first(), Some(Op::Del { old: 0 })));
        assert!(matches!(ops.last(), Some(Op::Ins { new: 39 })));
    }

    #[test]
    fn display_header_matches_git_format() {
        let hunk = Hunk {
            left_start: 10,
            left_count: 2,
            right_start: 12,
            right_count: 3,
            lines: vec![],
        };
        assert_eq!(hunk.to_string(), "@@ -10,2 +12,3 @@");
    }
}
