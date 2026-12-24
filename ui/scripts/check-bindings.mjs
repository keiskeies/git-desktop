/**
 * Wire-contract gate (DESIGN.md 4.10 / 4.12.4).
 *
 * The Rust DTOs are the single source of truth for everything crossing the IPC
 * boundary. Two TypeScript files describe that contract: ui/src/api/bindings.ts
 * is generated from the specta registry, while the UI imports the hand-written
 * ui/src/api/types.ts (ergonomic names, and no "number | null" noise that the
 * generator emits for every float because JSON cannot carry NaN/Infinity).
 * Parallel declarations drift silently -- a "'typeChanged'" union member instead
 * of the wire value "type_changed" type-checks and only shows up as a broken
 * status badge at runtime. This gate re-derives the expected TypeScript shape
 * from the Rust sources using serde's own rename rules, so a renamed field, a
 * changed enum member or a new mandatory option fails the build instead of the
 * product.
 *
 * Run: npm run check-bindings   (CI: job "ui build")
 */
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const read = (p) => readFileSync(join(root, p), 'utf8');

/**
 * Rust type name -> name used by ui/src/api/types.ts. The UI drops the "Dto"
 * suffix and never declares a second alias for one wire type. The table is
 * explicit so that renaming a Rust type breaks this gate instead of silently
 * dropping a field from the check.
 */
const ALIASES = new Map([
  ['ChangeKindDto', 'ChangeKind'],
  ['StageDto', 'Stage'],
  // The seven unmerged states. The status column keys its label off the wire value,
  // so the plain non-Dto name is the union's name (same posture as ChangeKindDto
  // above). Keeping the name `ConflictState` rather than a UI-side alias is also what
  // stops a second, hand-written list of the seven from appearing in `lib/`: the
  // mirror is the only place a wire type may live.
  ['ConflictStateDto', 'ConflictState'],
  ['CompareModeDto', 'CompareMode'],
  ['CloneRequestDto', 'CloneRequest'],
  ['PullOptionsDto', 'PullOptions'],
  ['DiffStatusDto', 'DiffStatus'],
  ['LineStatusDto', 'DiffLineStatus'],
  ['PushStatusDto', 'PushStatus'],
  ['PullStrategyDto', 'PullStrategy'],
  ['TagPushModeDto', 'TagPushMode'],
  // The three `worktree add` targets: the UI keys its radio group off the wire `type` and
  // never re-derives the operation from filled fields, so the plain non-Dto name is the
  // union's name (the payload fields stay per-variant — see the Rust doc).
  ['WorktreeAddTargetDto', 'WorktreeAddTarget'],
  ['MergeOutcomeKindDto', 'MergeOutcomeKind'],
  // 2.11.4 `:536` Drop Selected Changes. The route is a string union the toast keys its
  // sentence off, so the plain non-Dto name is the union's name (same posture as
  // MergeOutcomeKindDto above).
  ['DropRouteDto', 'DropRoute'],
  ['RebaseActionDto', 'RebaseAction'],
  // The three sequencer arms. The banner keys its notice and the Skip guard off the wire
  // value, so the plain non-Dto name is the union's name (same posture as
  // MergeOutcomeKindDto above) — and that keeps the only list of the arms in the mirror.
  ['RebasePauseKindDto', 'RebasePauseKind'],
  ['UndoEligibilityDto', 'UndoEligibility'],
  ['StageLineSideDto', 'StageLineSide'],
  ['JobStatusDto', 'JobStatus'],
  ['ResetModeDto', 'ResetMode'],
  // Verdict enum: the UI never re-implements the version math, it only colours
  // the tag, so the plain non-Dto name is the honest label for a string union.
  ['GitSupportDto', 'GitSupport'],
  // Image format tag: the viewer builds the Blob MIME from this union through a
  // total `IMAGE_MIME` map, so the plain non-Dto name is the label it keys off
  // (same posture as GitSupportDto above). Keeping the Rust `ImageFormatDto`
  // spelling would put a wire type name in front of a MIME subtype table.
  ['ImageFormatDto', 'ImageFormat'],
  // The pane a byte fetch addresses. The viewer's captions, its `formats` lookup
  // table and the engine's `side` parameter are the same three words, so the
  // plain non-Dto name is the union's name (same posture as ImageFormatDto
  // above). Declared in api/types.ts rather than in lib/ precisely so this gate
  // can see it — the mirror is the only place a wire type may live.
  ['ImageSideDto', 'ImageSide'],
  ['IdentityScopeDto', 'IdentityScope'],
  // Config-layer label: the UI shows it verbatim next to the identity value and
  // keys a label table off it, so the plain non-Dto name is the union's name.
  ['IdentitySourceDto', 'IdentitySource'],
  ['GroupModeDto', 'GroupMode'],
  ['IgnoreTargetDto', 'IgnoreTarget'],
  // The diff header's comparison baseline (DESIGN.md :123). The picker's option
  // list is keyed off the wire `type`, so the plain non-Dto name is the union's
  // name (same posture as WorktreeAddTargetDto above).
  ['DiffBaselineDto', 'DiffBaseline'],
  // 缺口二 「在独立窗口中打开」: the UI keys the detach menu rows and the detached
  // pane's fetch off the wire `type`, so the plain non-Dto name is the union's name
  // (same posture as DiffBaselineDto above). `DetachDto` stays suffixed like
  // `DiffBaseDto`: it is a record the shell transports, not a label table key.
  ['DiffTargetDto', 'DiffTarget'],
  ['WhitespaceStrategyDto', 'WhitespaceStrategy'],
  // One UI union feeds both the diff commands and the settings document, so the
  // settings enum and the diff DTO must serialise to identical wire values;
  // mapping both here enforces that without a second TS union.
  ['WhitespaceStrategySetting', 'WhitespaceStrategy'],
  ['ThemeMode', 'SettingsTheme'],
  // The watch modes: the status strip keys a copy table and an icon off the mode,
  // so the plain non-Dto name is the honest label for the string union.
  ['WatchModeDto', 'WatchMode'],
  ['WatchNoticeDto', 'WatchNotice'],
  // Tab lifecycle: the tab strip keys a badge, a class and a tooltip off the value,
  // so the plain non-Dto name is the honest label for the string union.
  ['TabLifecycleDto', 'TabLifecycle'],
  // Failure recovery: the dialog renders the button straight from these two, and
  // the payload tags are the engine's vocabulary, so the plain non-Dto names are
  // the union's name (same posture as RebaseActionDto above).
  ['RecoveryDto', 'Recovery'],
  ['RecoveryActionDto', 'RecoveryAction'],
  // The two results of the recovery lane. `ConfigScope` is a string union the failure
  // dialog keys a scope sentence off, so the plain non-Dto name is the union's name
  // (same posture as RecoveryActionDto above).
  ['ConfigRepairResultDto', 'ConfigRepairResult'],
  ['ConfigScopeDto', 'ConfigScope'],
  ['FsckResultDto', 'FsckResult'],
  // `:92` ✎ 提交模板. Both halves of the answer key UI copy off the wire `type`, so
  // the plain non-Dto names are the unions' names (same posture as Recovery above).
  ['CommitTemplateDto', 'CommitTemplate'],
  ['CommitTemplateProblemDto', 'CommitTemplateProblem'],
  // 2.9.2 dirty column. The panel keys a badge, a colour and a tooltip off the wire
  // value, so the plain non-Dto name is the union's name (same posture as
  // MergeOutcomeKindDto above).
  ['WorktreeDirtyStateDto', 'WorktreeDirtyState'],
]);

/**
 * Rust types that never cross the IPC boundary. Listing one asserts "the
 * frontend can never receive this", so the list stays short and reasoned.
 */
const INTERNAL_ONLY = new Map([
  ['EffectiveSettings', 'resolved settings stay in the core; settings_load returns Settings'],
  ['SettingsIssue', 'validation problems surface through ApiError.context, not as a DTO'],
  ['SettingsError', 'internal error mapped to ApiError before reaching the UI'],
  // The one read-lane outcome that names the ceiling: `read_settings_document` returns
  // it to the shell, which either parses `Text` into `Settings` or turns `OverCap` /
  // `NotAFile` into an `ApiError` carrying the already-formatted size pair. Only the
  // `Settings` and the `ApiError` cross, so mirroring the four variants in TypeScript
  // would put a second copy of a boundary the UI never sees — and a UI-side branch on
  // `not_a_file` is precisely the classification the shell owns.
  ['SettingsDocument', 'read-lane outcome folded into Settings or ApiError by the shell; only those two cross'],
  // `core/src/domain/update.rs` types that parse git or plan a delete. Listed
  // because the domain file is now an input below, which makes every `pub` type in
  // it a claim this gate must answer — and "internal" is the honest answer for
  // these four, unlike the five `*Dto` types beside them.
  ['UpdateFailure', 'picks the engine message key for a failed leg; the leg itself arrives as an ApiError'],
  ['BranchTrackRow', 'one row of `git for-each-ref` tracking state; only its verdict crosses as UpdateCandidateDto'],
  ['PruneMode', 'selects which `git remote prune` wording to parse; never sent'],
  ['CleanupPlan', 'the engine-side delete/refuse split; the UI gets UpdateCleanupDto, which reports outcomes, not intentions'],
]);

/**
 * serde's RenameRule for the two styles this workspace uses. camelCase joins
 * snake_case words; snake_case splits on every uppercase letter and lowercases
 * the result (serde/src/private/de.rs RenameRule), which is what maps
 * "ZhCn" -> "zh_cn" and "TypeChanged" -> "type_changed".
 */
const toSnake = (s) => {
  let out = '';
  for (let i = 0; i < s.length; i += 1) {
    const ch = s[i];
    if (ch >= 'A' && ch <= 'Z') out += (i > 0 ? '_' : '') + ch.toLowerCase();
    else out += ch;
  }
  return out;
};

const toLowerCamel = (s) => {
  let out = '';
  let up = false;
  for (const ch of s) {
    if (ch === '_') {
      up = true;
      continue;
    }
    if (up) {
      out += ch.toUpperCase();
      up = false;
    } else out += out === '' ? ch.toLowerCase() : ch;
  }
  return out;
};

const rename = (name, style) => {
  if (style === 'camelCase') return toLowerCamel(toSnake(name));
  if (style === 'snake_case') return toSnake(name);
  if (style === 'PascalCase') return name.replace(/(^|_)([a-z])/g, (_, __, c) => c.toUpperCase()).replace(/_/g, '');
  return name;
};

/**
 * #[serde(...)] container options. Attributes may span several lines
 * (#[serde(\n tag = "type",\n ...)]), so the collector balances brackets.
 */
const containerOptions = (attrs) => {
  const joined = attrs.join(' ');
  return {
    renameAll: (joined.match(/rename_all\s*=\s*"([^"]+)"/) ?? [])[1] ?? 'snake_case',
    renameAllFields: (joined.match(/rename_all_fields\s*=\s*"([^"]+)"/) ?? [])[1] ?? null,
    tag: (joined.match(/(^|[^_\w])tag\s*=\s*"([^"]+)"/) ?? [])[2] ?? null,
  };
};

/** Attribute blocks (possibly multi-line) preceding a declaration. */
const collectAttrs = (lines, start) => {
  const attrs = [];
  let i = start;
  while (i < lines.length && /^\s*#\[/.test(lines[i])) {
    let depth = 0;
    let block = [];
    while (i < lines.length) {
      block.push(lines[i].trim());
      for (const ch of lines[i]) {
        if (ch === '[' || ch === '(') depth += 1;
        if (ch === ']' || ch === ')') depth -= 1;
      }
      i += 1;
      if (depth <= 0) break;
    }
    attrs.push(block.join(' '));
  }
  return { attrs, next: i };
};

/**
 * Splits a Rust file into declarations plus their attributes and bodies.
 * Attributes are collected forward so multi-line #[serde( ... )] blocks stay
 * attached to the type they configure -- the tag/rename options decide the wire
 * shape, so losing one silently would make the gate check the wrong contract.
 */
const declarations = (source) => {
  const lines = source.split(/\r?\n/);
  const out = [];
  let pending = [];
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (/^\s*#\[/.test(line)) {
      let depth = 0;
      const block = [];
      let j = i;
      for (; j < lines.length; j += 1) {
        block.push(lines[j].trim());
        for (const ch of lines[j]) {
          if (ch === '[' || ch === '(') depth += 1;
          if (ch === ']' || ch === ')') depth -= 1;
        }
        if (depth <= 0) break;
      }
      pending.push(block.join(' '));
      i = j;
      continue;
    }
    const head = /^pub (struct|enum) (\w+)/.exec(line);
    if (head) {
      let depth = 0;
      let started = false;
      const body = [];
      let j = i;
      for (; j < lines.length; j += 1) {
        for (const ch of lines[j]) {
          if (ch === '{') {
            depth += 1;
            started = true;
          } else if (ch === '}') {
            depth -= 1;
          }
        }
        if (started) body.push(lines[j]);
        if (started && depth === 0) break;
      }
      out.push({ kind: head[1], name: head[2], attrs: pending, body: body.slice(1, -1).join('\n') });
      pending = [];
      i = j;
      continue;
    }
    if (line.trim() !== '' && !/^\s*\/?\//.test(line) && !/^\s*[})\]]/.test(line)) pending = [];
  }
  return out;
};

/** Splits a type argument list on top-level commas only. */
const splitTop = (input) => {  const parts = [];
  let depth = 0;
  let current = '';
  for (const ch of input) {
    if (ch === '<' || ch === '(') depth += 1;
    if (ch === '>' || ch === ')') depth -= 1;
    if (ch === ',' && depth === 0) {
      parts.push(current.trim());
      current = '';
      continue;
    }
    current += ch;
  }
  if (current.trim()) parts.push(current.trim());
  return parts;
};

const PRIMITIVES = new Map([
  ['String', 'string'], ['&str', 'string'], ['str', 'string'], ['bool', 'boolean'],
  ['u8', 'number'], ['u16', 'number'], ['u32', 'number'], ['u64', 'number'],
  ['usize', 'number'], ['i8', 'number'], ['i16', 'number'], ['i32', 'number'],
  ['i64', 'number'], ['isize', 'number'], ['f32', 'number'], ['f64', 'number'],
  ['PathBuf', 'string'],
]);

/** Rust type expression -> the TypeScript type the UI contract must declare. */
const expectedType = (ty) => {
  const t = ty.replace(/\s+/g, ' ').trim();
  const option = /^Option<(.*)>$/.exec(t);
  if (option) return expectedType(option[1]) + ' | null';
  const vec = /^Vec<(.*)>$/.exec(t);
  if (vec) return expectedType(vec[1]) + '[]';
  const map = /^(?:HashMap|BTreeMap)<(.*)>$/.exec(t);
  if (map) return 'Record<string, ' + expectedType(splitTop(map[1])[1]) + '>';
  const set = /^(?:HashSet|BTreeSet)<(.*)>$/.exec(t);
  if (set) return expectedType(set[1]) + '[]';
  const boxed = /^Box<(.*)>$/.exec(t);
  if (boxed) return expectedType(boxed[1]);
  const ref = /^&(?:'\w+ )?(.*)$/.exec(t);
  if (ref) return expectedType(ref[1]);
  const tuple = /^\((.*)\)$/.exec(t);
  if (tuple) return '[' + splitTop(tuple[1]).map(expectedType).join(', ') + ']';
  if (PRIMITIVES.has(t)) return PRIMITIVES.get(t);
  if (t === '()') return 'void';
  const name = t.split('::').pop();
  return ALIASES.get(name) ?? name;
};

/**
 * Field text -> one field per line.
 *
 * Rust allows several struct-variant fields on one line
 * (`ReadFailed { code: String, message_key: String },`), and a line-based parser then
 * reads the first field's type as "everything up to the closing brace": it reports the
 * real second field as absent and invents a type no serde form emits. Splitting on
 * top-level commas first makes the compact spelling parse like the expanded one.
 *
 * Depth restarts on every line and doc comments are passed through unscanned, because
 * this codebase's DTO prose contains `>` (the "`>` panel"), which read as a bracket
 * would leave a negative depth and silently disable every later split.
 */
const fieldLines = (body) => {
  const out = [];
  for (const raw of body.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith('//')) {
      out.push(line);
      continue;
    }
    let depth = 0;
    let current = '';
    for (const ch of line) {
      if (ch === '<' || ch === '(' || ch === '[') depth += 1;
      else if (ch === '>' || ch === ')' || ch === ']') depth -= 1;
      if (ch === ',' && depth <= 0) {
        out.push(current.trim());
        current = '';
        continue;
      }
      current += ch;
    }
    out.push(current.trim());
  }
  return out;
};

/** Struct body -> the fields serde actually puts on the wire. */
const structFields = (body, style) => {
  const fields = [];
  let attrs = [];
  const flush = () => { attrs = []; };
  for (const raw of fieldLines(body)) {
    const line = raw.trim();
    if (line.startsWith('#[')) {
      attrs.push(line);
      continue;
    }
    const field = /^(?:pub\s+)?(\w+):\s*(.+?),?$/.exec(line);
    if (field) {
      const joined = attrs.join(' ');
      if (!/serde\([^)]*\bskip\b/.test(joined)) {
        fields.push({
          name: (joined.match(/rename\s*=\s*"([^"]+)"/) ?? [])[1] ?? rename(field[1], style),
          ty: field[2].replace(/,\s*$/, ''),
          hasDefault: /serde\([^)]*\bdefault\b/.test(joined),
        });
      }
      flush();
      continue;
    }
    if (line !== '' && !line.startsWith('//')) flush();
  }
  return fields;
};

/** Enum body -> variants: unit, struct ("Name { .. }") or newtype ("Name(Ty)"). */
const enumVariants = (body, opts) => {
  const lines = body.split(/\r?\n/);
  const variants = [];
  let attrs = [];
  const fieldStyle = opts.renameAllFields ?? opts.renameAll;
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i].trim();
    if (line.startsWith('#[')) {
      attrs.push(line);
      continue;
    }
    const joined = attrs.join(' ');
    const per = (joined.match(/rename\s*=\s*"([^"]+)"/) ?? [])[1];
    attrs = [];
    const unit = /^(\w+),?$/.exec(line);
    if (unit) {
      variants.push({ name: unit[1], wire: per ?? rename(unit[1], opts.renameAll), shape: 'unit', inner: null, fields: null });
      continue;
    }
    const tuple = /^(\w+)\((.+?)\),?$/.exec(line);
    if (tuple) {
      variants.push({ name: tuple[1], wire: per ?? rename(tuple[1], opts.renameAll), shape: 'newtype', inner: tuple[2], fields: null });
      continue;
    }
    const struct = /^(\w+)\s*\{/.exec(line);
    if (struct) {
      /*
       * Collects the text inside the variant's own braces. Counting braces per
       * line and then re-joining whole lines drops the fields of a variant
       * written on one line ("Blocked { plan: CheckoutBlockedDto },") because the
       * opening and closing brace share that line, so the inner slice is empty.
       */
      let depth = 0;
      let inner = '';
      let j = i;
      for (; j < lines.length; j += 1) {
        for (const ch of lines[j]) {
          if (ch === '{') {
            depth += 1;
            if (depth === 1) continue;
          } else if (ch === '}') {
            depth -= 1;
            if (depth === 0) break;
          }
          if (depth > 0) inner += ch;
        }
        if (depth === 0) break;
        inner += '\n';
      }
      variants.push({
        name: struct[1],
        wire: per ?? rename(struct[1], opts.renameAll),
        shape: 'struct',
        inner: null,
        fields: structFields(inner, fieldStyle),
      });
      i = j;
    }
  }
  return variants;
};

/* -------------------------------------------------------------- Rust source */

/** Builds the declaration index and the unit-enum set from Rust sources. */
const parseRust = (sources) => {
  const decls = sources.flatMap(declarations);
  const index = new Map();
  for (const d of decls) if (!index.has(d.name)) index.set(d.name, d);
  const units = new Set();
  for (const d of decls) {
    if (d.kind !== 'enum') continue;
    const opts = containerOptions(d.attrs);
    const variants = enumVariants(d.body, opts);
    if (!opts.tag && variants.length && variants.every((v) => v.shape === 'unit')) units.add(d.name);
  }
  return { byName: index, unitEnums: units };
};

/* ----------------------------------------------------------- TypeScript side */

/**
 * Splits a TypeScript member list on the separators that separate members: a
 * semicolon or a newline outside every bracket. Two shapes need care, and both
 * previously produced zero fields, which made every field check vacuous:
 * - an interface body arrives as " {a: string;" because the declaration regex
 *   keeps the opening brace and stops before the closing one, so an unmatched
 *   opener at the very start of the snippet is the half of the wrapper the
 *   caller cut away and must not raise the depth;
 * - a union member is often written on one line
 *   ({ type: `blocked`; plan: CheckoutBlockedDto }), where splitting on
 *   newlines alone returns the member as a single unparseable chunk.
 */
const splitMembers = (text) => {
  const parts = [];
  const stack = [];
  let current = '';
  for (const ch of text) {
    if (ch === '{' || ch === '(' || ch === '[' || ch === '<') {
      // Leading wrapper that the caller's regex cut in half: not a nesting level.
      if (stack.length === 0 && !current.trim() && !parts.some((p) => p.trim())) continue;
      stack.push(ch);
    } else if (ch === '}' || ch === ')' || ch === ']' || ch === '>') {
      if (stack.length === 0) continue;
      stack.pop();
    }
    if (stack.length === 0 && (ch === ';' || ch === '\n')) {
      parts.push(current);
      current = '';
      continue;
    }
    current += ch;
  }
  parts.push(current);
  return parts;
};

/** Member list -> declared fields, whether written inline or on one line. */
const parseFields = (block) => {
  const fields = new Map();
  for (const piece of splitMembers(block.replace(/^\s*\|\s*/, ''))) {
    const member = piece.trim();
    const f = /^(\w+)(\??):\s*([\s\S]*)$/.exec(member);
    if (f) fields.set(f[1], { optional: f[2] === '?', type: f[3].trim() });
  }
  return fields;
};

/** Reads every contract declaration out of ui/src/api/types.ts. */
const parseTypeScript = (source) => {
  const ts = source.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  const interfaces = new Map();
  for (const m of ts.matchAll(/export (?:interface (\w+)|type (\w+) = \{)([\s\S]*?)\n\}/g)) {
    interfaces.set(m[1] ?? m[2], parseFields(m[3]));
  }
  const unions = new Map();
  for (const m of ts.matchAll(/export type (\w+) =\s*((?:[^;{}]|\\n)+);/g)) {
    const members = m[2].split('|').map((x) => x.trim()).filter(Boolean);
    if (members.length && members.every((x) => /^'[^']*'$/.test(x))) {
      unions.set(m[1], members.map((x) => x.slice(1, -1)));
    }
  }
  /**
   * Discriminated unions, including the intersection form specta uses for
   * internally tagged newtype variants: "| ({ type: 'snapshot' } & Snapshot)".
   */
  const tagged = new Map();
  for (const m of ts.matchAll(/export type (\w+) =\s*\r?\n?((?:\s*\|[\s\S]*?)+?)(?=\r?\n(?:export|\/\*\*)|$)/g)) {
    const variants = [];
    for (const block of m[2].split(/\n\s*\|/)) {
      const tag = /type:\s*'([^']+)'/.exec(block);
      if (!tag) continue;
      const intersection = /}\s*&\s*(\w+)/.exec(block);
      variants.push({
        tag: tag[1],
        fields: intersection ? null : parseFields(block),
        intersection: intersection ? intersection[1] : null,
      });
    }
    if (variants.length) tagged.set(m[1], variants);
  }
  return { interfaces, unions, tagged };
};

/* ------------------------------------------------------------------ compare */

const norm = (t) => t.replace(/\s+/g, ' ').replace(/\(\s*\|\s*/g, ' | ').replace(/\|\s*\)/g, ' |').trim();

/**
 * A TS field satisfies its Rust counterpart when the types are equal, or when the
 * field is optional and dropping the "null" member makes them equal: Option<T>
 * with skip_serializing_if is absent on the wire, which TS spells "t?: T".
 */
const assignable = (expected, field) => {
  const want = norm(expected);
  const have = norm(field.type.replace(/\s*\|\s*undefined$/, ''));
  if (want === have) return true;
  if (!field.optional) return false;
  return want === have + ' | null' || want + ' | null' === have;
};

const rootName = (ty) => ty.replace(/^(?:Option|Vec|Box)\s*<\s*/, '').replace(/\s*>$/, '').split('::').pop();

/** Diffs the Rust wire contract against the hand-written TypeScript mirror. */
const compareContracts = (rust, ts) => {
  const { byName, unitEnums } = rust;
  const violations = [];
  const fail = (what, detail) => violations.push(what + ': ' + detail);

  /** Accepts an inline string union in place of the named Rust enum. */
  const inlineUnionMatches = (rustName, actual) => {
    const a = norm(actual);
    if (!unitEnums.has(rustName) || !/^'[^']*'(\s*\|\s*'[^']*')+$/.test(a)) return false;
    const decl = byName.get(rustName);
    const want = enumVariants(decl.body, containerOptions(decl.attrs)).map((v) => v.wire).sort().join('|');
    const have = a.split('|').map((x) => x.trim().replace(/'/g, '')).sort().join('|');
    return want === have;
  };

  let checked = 0;
  for (const [name, decl] of byName) {
    if (INTERNAL_ONLY.has(name)) continue;
    const tsName = ALIASES.get(name) ?? name;
    const opts = containerOptions(decl.attrs);

    if (decl.kind === 'struct') {
      const actual = ts.interfaces.get(tsName);
      if (!actual) {
        fail(tsName, 'declared in Rust as ' + name + ' but missing from ui/src/api/types.ts');
        continue;
      }
      checked += 1;
      const want = structFields(decl.body, opts.renameAll);
      for (const field of want) {
        const got = actual.get(field.name);
        if (!got) {
          fail(tsName, "missing field '" + field.name + "' (Rust " + field.ty + ')');
          continue;
        }
        if (got.optional && !field.hasDefault && !field.ty.startsWith('Option<')) {
          // Optional in TS but always present in Rust: readable, yet it hides a
          // field the UI should be handling, so it stays a violation.
          fail(tsName, "field '" + field.name + "' is optional in TS but mandatory in Rust");
          continue;
        }
        const expected = expectedType(field.ty);
        if (!assignable(expected, got) && !inlineUnionMatches(rootName(field.ty), got.type)) {
          fail(tsName, "field '" + field.name + "' is '" + got.type + "' in TS, expected '" + expected + "' (Rust " + field.ty + ')');
        }
      }
      for (const key of actual.keys()) {
        if (!want.some((f) => f.name === key)) fail(tsName, "field '" + key + "' does not exist on the Rust DTO");
      }
      continue;
    }

    const variants = enumVariants(decl.body, opts);

    if (unitEnums.has(name)) {
      const actual = ts.unions.get(tsName) ?? ts.unions.get(name);
      if (!actual) {
        fail(tsName, 'unit enum ' + name + ' has no string union in ui/src/api/types.ts');
        continue;
      }
      checked += 1;
      const want = variants.map((v) => v.wire).sort();
      const have = [...actual].sort();
      if (want.join('|') !== have.join('|')) {
        const missing = want.filter((v) => !have.includes(v));
        const extra = have.filter((v) => !want.includes(v));
        fail(tsName, 'union drifted (missing [' + missing + '] extra [' + extra + '])');
      }
      continue;
    }

    const tagged = ts.tagged.get(tsName);
    if (!tagged) {
      fail(tsName, 'enum ' + name + ' has no matching TS discriminated union');
      continue;
    }
    checked += 1;
    const wantByTag = new Map(variants.map((v) => [v.wire, v]));
    const seen = new Set();
    for (const variant of tagged) {
      const want = wantByTag.get(variant.tag);
      if (!want) {
        fail(tsName, "variant '" + variant.tag + "' does not exist on the Rust enum");
        continue;
      }
      seen.add(variant.tag);
      if (want.shape === 'newtype') {
        const expectedInner = expectedType(want.inner);
        if (variant.intersection !== expectedInner) {
          fail(tsName, "variant '" + variant.tag + "' intersects '" + variant.intersection + "', expected '" + expectedInner + "'");
        }
        continue;
      }
      if (want.shape === 'unit') {
        const payload = variant.fields ? [...variant.fields.keys()].filter((key) => key !== 'type') : [];
        if (payload.length) {
          fail(tsName, "variant '" + variant.tag + "' is a unit variant in Rust but carries [" + payload + '] in TS');
        }
        continue;
      }
      /**
       * A struct variant names its fields, so serde emits them on the tagged
       * object itself. The mirror either spells them inline or intersects a named
       * interface ("& CloneRequest"), which spells exactly that flattening; in
       * both cases the fields of that source are the variant fields.
       */
      const source = variant.fields ?? ts.interfaces.get(variant.intersection);
      if (!source) {
        fail(tsName, "variant '" + variant.tag + "' is a struct variant in Rust but declares no fields in TS");
        continue;
      }
      for (const field of want.fields) {
        const got = source.get(field.name);
        if (!got) {
          fail(tsName, "variant '" + variant.tag + "' missing field '" + field.name + "' (Rust " + field.ty + ')');
          continue;
        }
        if (got.optional && !field.hasDefault && !field.ty.startsWith('Option<')) {
          fail(tsName, "variant '" + variant.tag + "' field '" + field.name + "' is optional in TS but mandatory in Rust");
          continue;
        }
        const expected = expectedType(field.ty);
        if (!assignable(expected, got) && !inlineUnionMatches(rootName(field.ty), got.type)) {
          fail(tsName, "variant '" + variant.tag + "' field '" + field.name + "' is '" + got.type + "', expected '" + expected + "'");
        }
      }
      for (const key of source.keys()) {
        if (key === 'type') continue;
        if (!want.fields.some((f) => f.name === key)) {
          fail(tsName, "variant '" + variant.tag + "' field '" + key + "' does not exist on the Rust variant");
        }
      }
    }
    for (const wire of wantByTag.keys()) if (!seen.has(wire)) fail(tsName, "variant '" + wire + "' is missing from the TS union");
  }
  return { violations, checked };
};

/* ----------------------------------------------------------------- registry */

/** Every type registered with specta must survive into the generated file. */
const checkRegistry = (mainRs, bindings) => {
  const registered = [...mainRs.matchAll(/register_mut::<(\w+)>/g)].map((m) => m[1]);
  const missing = registered.filter((name) => !new RegExp('export type ' + name + '\\b').test(bindings));
  return { registered, missing };
};

/* --------------------------------------------------------------------- self */

const NL = String.fromCharCode(10);

/**
 * The gate is only worth having if it fails on the drift it claims to catch, so
 * check-bindings --self-test runs the comparison over fixtures that inject the
 * mistakes this codebase has already made (a camelCase union member instead of
 * the snake_case wire value) or would make next time.
 */
const SELF_FIXTURES = [
  {
    name: 'renamed wire value is caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(rename_all = "snake_case")]', 'pub enum ChangeKindDto {', '    Added,', '    TypeChanged,', '}', ''].join(NL),
    ts: ["export type ChangeKind = 'added' | 'typeChanged';", ''].join(NL),
    expect: /union drifted/,
  },
  {
    name: 'missing field is caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(rename_all = "camelCase")]', 'pub struct FooDto {', '    pub base_size: Option<u64>,', '    pub name: String,', '}', ''].join(NL),
    ts: ['export interface FooDto {', '  name: string;', '}', ''].join(NL),
    expect: /missing field .baseSize/,
  },
  {
    name: 'phantom field is caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(rename_all = "camelCase")]', 'pub struct FooDto {', '    pub name: String,', '}', ''].join(NL),
    ts: ['export interface FooDto {', '  name: string;', '  legacy: string;', '}', ''].join(NL),
    expect: /legacy. does not exist on the Rust DTO/,
  },
  {
    name: 'optional-for-mandatory flip is caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(rename_all = "camelCase")]', 'pub struct FooDto {', '    pub name: String,', '}', ''].join(NL),
    ts: ['export interface FooDto {', '  name?: string;', '}', ''].join(NL),
    expect: /optional in TS but mandatory/,
  },
  {
    name: 'skippable option may stay optional',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(rename_all = "camelCase")]', 'pub struct FooDto {', '    #[serde(skip_serializing_if = "Option::is_none")]', '    pub head: Option<String>,', '}', ''].join(NL),
    ts: ['export interface FooDto {', '  head?: string;', '}', ''].join(NL),
    expect: null,
  },
  {
    name: 'wrong newtype event payload is caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(tag = "type", rename_all = "camelCase")]', 'pub enum ShellEventDto {', '    Snapshot(Snapshot),', '}', ''].join(NL),
    ts: ["export type ShellEventDto =", "  | ({ type: 'snapshot' } & Wrong);", ''].join(NL),
    expect: /intersects .Wrong/,
  },
  {
    name: 'one-line struct variant fields are compared',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]', 'pub enum OutcomeDto {', '    Done { kept: String },', '}', ''].join(NL),
    ts: ["export type OutcomeDto =", "  | { type: 'done'; other: string };", ''].join(NL),
    expect: /missing field .kept/,
  },
  {
    name: 'flattened struct variant is caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[derive(Default)]', 'pub struct InnerDto {', '    pub a: String,', '}', '#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]', 'pub enum HolderDto {', '    Ready {', '        inner: InnerDto,', '    },', '}', ''].join(NL),
    ts: ['export interface InnerDto {', '  a: string;', '}', 'export type HolderDto =', "  | ({ type: 'ready' } & InnerDto);", ''].join(NL),
    expect: /missing field .inner/,
  },
  {
    name: 'tag alone does not make a unit variant carry fields',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(tag = "type", rename_all = "camelCase")]', 'pub enum CmdDto {', '    JobsList,', '}', ''].join(NL),
    ts: ["export type CmdDto =", "  | { type: 'jobsList' };", ''].join(NL),
    expect: null,
  },
  {
    name: 'several fields on one variant line are all compared',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]', 'pub enum RefusalDto {', '    ReadFailed { code: String, message_key: String },', '}', ''].join(NL),
    ts: ['export type RefusalDto =', "  | { type: 'read_failed'; code: string; messageKey: string };", ''].join(NL),
    expect: null,
  },
  {
    name: 'a field dropped from a one-line variant is still caught',
    rust: ['#[derive(Serialize, Deserialize, specta::Type)]', '#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]', 'pub enum RefusalDto {', '    ReadFailed { code: String, message_key: String },', '}', ''].join(NL),
    ts: ['export type RefusalDto =', "  | { type: 'read_failed'; code: string };", ''].join(NL),
    expect: /missing field .messageKey/,
  },
];

const runSelfTest = () => {
  let failed = 0;
  for (const fixture of SELF_FIXTURES) {
    const rust = parseRust([fixture.rust]);
    const { violations } = compareContracts(rust, parseTypeScript(fixture.ts));
    const detail = violations.join(' | ');
    const ok = fixture.expect === null ? violations.length === 0 : fixture.expect.test(detail);
    if (!ok) {
      failed += 1;
      console.error('self-test FAIL: ' + fixture.name + ' -> ' + (detail || 'no violations'));
    }
  }
  if (failed) {
    console.error('self-test: ' + failed + '/' + SELF_FIXTURES.length + ' fixtures failed');
    process.exit(1);
  }
  console.log('self-test: all ' + SELF_FIXTURES.length + ' drift fixtures behaved as expected');
};

/* --------------------------------------------------------------------- main */

if (process.argv.includes('--self-test')) {
  runSelfTest();
} else {
  const rust = parseRust([
    read('core/src/api/mod.rs'),
    read('core/src/api/advanced.rs'),
    read('core/src/settings.rs'),
    // The Update Project preview payload is a *domain* type — `UpdatePreviewDto`
    // and `UpdateCleanupDto` are named fields of `UpdatePreviewResultDto` /
    // `UpdateResultDto`, so they cross the boundary as much as anything declared
    // under `api/`. A domain file is only an input when its DTOs are on the wire
    // like this; the alternative was hand-mirroring them with no gate over the
    // mirror, which is the hole `HostKeyProbeDto` still has.
    read('core/src/domain/update.rs'),
    // The LFS lane declares all 26 of its wire shapes in one domain file, and every
    // single one reaches TypeScript: the seven `Lfs*` `RepoCommand` variants carry
    // `LfsScopeDto` / `LfsPlanDto` inbound and answer with `LfsStatusDto`,
    // `LfsInstallPreviewDto`, `LfsPlanDecisionDto` or `LfsRunReportDto`, whose fields
    // pull in the remaining enums and records. Leaving the file out would leave a
    // whole feature's mirror outside the gate — exactly the hole the `update.rs`
    // comment above calls out, so the entire domain module is an input.
    read('core/src/api/lfs.rs'),
    // 登记项 ⑥ declares its ten scan shapes in their own module because the batch
    // scan is a repository-wide read, not part of the per-file conflict edit lane.
    // Same rule as above: a file is an input when its types reach TypeScript, and
    // all ten are registered with specta in src-tauri/src/main.rs.
    read('core/src/api/conflictscan.rs'),
    // D90's Git Console read lane: two shapes, both registered with specta in
    // src-tauri/src/main.rs and both reachable from the `jobTrace` command's answer.
    read('core/src/api/trace.rs'),
    // D101's 「还原此 Hunk」 lane: four shapes, all four registered with specta in
    // src-tauri/src/main.rs and all four reachable from the `revertHunks` command's
    // answer (`RevertRegionsDto` nests the list, which nests the range). Without this
    // input the whole dialog's payload sits outside the gate — the hole the `lfs.rs`
    // comment above names.
    read('core/src/api/hunk_revert.rs'),
  ]);
  const { violations, checked } = compareContracts(rust, parseTypeScript(read('ui/src/api/types.ts')));
  const { registered, missing } = checkRegistry(read('src-tauri/src/main.rs'), read('ui/src/api/bindings.ts'));
  for (const name of missing) {
    violations.push('bindings.ts: ' + name + ' is registered with specta but absent from the generated file (re-run: cargo test -p git-desktop-app export_typescript_bindings)');
  }
  if (violations.length) {
    console.error('bindings: ' + violations.length + ' wire-contract problem(s) across ' + checked + ' mirrored types:');
    for (const v of violations) console.error('  - ' + v);
    process.exit(1);
  }
  console.log('bindings: ' + checked + ' mirrored types match the Rust wire contract; ' + registered.length + ' specta registrations present.');
}
