import type { ChangedFileDto, ChangeDto, ChangeKind, ConflictState, GroupMode, IgnoredFileDto, IgnoreRuleDto, Stage } from '../api/types';

/**
 * Client-side change tree mirroring `core/src/domain/grouping.rs`:
 * directory trie with single-child chain compression, module grouping by
 * longest root prefix, and a dedicated Unversioned Files root.
 */

export type SectionKind = 'staged' | 'unstaged' | 'unversioned' | 'ignored';

export interface ChangeTreeNode {
  id: string;
  name: string;
  path: string;
  isDir: boolean;
  kind?: ChangeKind;
  key?: string;
  children: ChangeTreeNode[];
  fileCount: number;
  /**
   * Per-file +/- counts straight from the engine row. Absent means git
   * refused to tell us (binary `-` in numstat, untracked file, or the read
   * lane has no counts): the row renders NO badge then — `+0 -0` would read
   * as "this file does not change", which is the lying posture the engine
   * keeps as `None` for the same reason.
   */
  adds?: number;
  dels?: number;
  /**
   * Rename source straight off the engine row, present only for a staged
   * `renamed` row (`ChangeDto::old_path` in core/src/api/mod.rs). Absent/null
   * is kept as absent — never an empty string. Display only, never a key:
   * `key` and `id` exclude it, so selection, diff loading and keyboard nav
   * keep addressing the row by `stage:path` whatever the rename renders.
   */
  oldPath?: string;
  /**
   * The unmerged state of a `conflict` row, straight off the engine row
   * (`ChangeDto::conflict`). Kept absent rather than null for the same reason as
   * `oldPath`: the row renders no qualifier then, which is honest for the one lane
   * that reports conflicts as a bare path set.
   *
   * Also display-only, and for the same stated reason as `oldPath`: `key` and `id`
   * exclude it, so selecting or diffing a conflicted row never depends on a git
   * status detail that a different read lane may not supply.
   */
  conflictState?: ConflictState;
  /** Ignored listing only: git collapsed this directory into one entry. */
  directory?: boolean;
  /** Ignored listing only: the rule that hid the path. */
  ignore?: IgnoreRuleDto;
  /**
   * Display only, never a key: the row's `name` is a whole path (an untracked
   * file, or a compressed directory chain) that ChangeTree may middle-ellipsize
   * (design doc §3.14 / §5.7). `name`, `path`, `id` and `key` keep the full
   * text — search, selection, checkbox labels and tooltips still see it.
   */
  pathEllipsis?: boolean;
  section: SectionKind;
}

export interface ChangeSection {
  id: SectionKind;
  kind: SectionKind;
  keys: string[];
  nodes: ChangeTreeNode[];
  count: number;
  /** Footnote row rendered under the section (e.g. the ignored-files cap). */
  note?: string;
}

export function changeKey(change: ChangeDto): string {
  return `${change.stage}:${change.path}`;
}

export function parseChangeKey(key: string): { stage: Stage; path: string } {
  const index = key.indexOf(':');
  const stage = key.slice(0, index) === 'staged' ? 'staged' : 'unstaged';
  return { stage, path: key.slice(index + 1) };
}

/** The last `/`-segment of an engine path (the wire always speaks forward slashes). */
export function baseName(path: string): string {
  return path.slice(path.lastIndexOf('/') + 1);
}

/**
 * How many trailing `/`-segments a middle-ellipsized path keeps: the nearest
 * two directories plus the file name (design doc §3.14, `…/src/components/Foo.tsx`).
 */
const PATH_ELLIPSIS_TAIL = 3;

/**
 * Middle ellipsis for path-shaped row names (design doc §3.14 / §5.7).
 * A row whose name is a whole path (an untracked file, or a compressed
 * directory chain) would otherwise lose its file name to the CSS tail
 * ellipsis in a narrow pane. Keeping the last three segments means the file
 * name and its nearest directories always survive. A path that already has
 * no more than three segments is returned verbatim. Display only: `name`,
 * `path`, `id` and `key` on the node stay untouched for search, selection
 * and tooltips.
 */
export function middleEllipsisPath(path: string): string {
  const segments = path.split('/').filter(Boolean);
  if (segments.length <= PATH_ELLIPSIS_TAIL) return path;
  return `…/${segments.slice(-PATH_ELLIPSIS_TAIL).join('/')}`;
}


/**
 * Row indent for depth `d`, as a CSS value — ONE definition for both trees
 * (the commit tree and the details pane, DESIGN.md D222).
 *
 * Written through the tokens rather than as `6 + d * 14` so the loading skeleton
 * (`styles/loading.css` `.ag-skeleton-row`, which takes the same base token for
 * its depth-0 rows) and every render path read one definition. The literal pair
 * used to exist twice in two languages with only a comment between them; naming
 * it `--ag-tree-indent-base`/`--ag-tree-indent-step` is what makes "the skeleton
 * must match the real row" checkable.
 */
export function rowIndent(depth: number): string {
  return `calc(var(--ag-tree-indent-base) + ${depth} * var(--ag-tree-indent-step))`;
}
/**
 * The rename source a row shows, or `undefined` when it shows nothing.
 *
 * Field-driven: presence comes from the engine's field, never re-derived from
 * `kind`, because the engine already owns the pairing (only staged `renamed`
 * rows carry a source) and re-deriving it would duplicate that rule here. The
 * kind check exists solely to refuse a malformed pairing: a row of another
 * kind never surfaces a source. Absent, null and the impossible empty string
 * all mean "no source to render" — an arrow without a source would be a
 * placeholder lying about the lane (the posture ChangeDto::old_path documents).
 *
 * The parameter is the structural `{ kind, oldPath }` pair rather than
 * `ChangeTreeNode`, because the SAME gate is required on two row DTOs whose
 * kinds differ in totality: `ChangeTreeNode.kind` is optional (dirs carry no
 * kind) while `ChangedFileDto.kind` (api/types.ts) is total, and its doc
 * demands the kind check — a commit `copy` row also arrives with `oldPath`
 * (core `ChangedFile::old_path`), so `kind !== 'renamed'` must refuse it or
 * the details pane would claim 「重命名自」 for a deletion that never happened.
 * One predicate, both surfaces; a re-derivation in the pane could drift from
 * the tree's.
 */
export function renameSourceOf(row: { kind?: ChangeKind; oldPath?: string | null }): string | undefined {
  if (row.kind !== 'renamed') return undefined;
  return row.oldPath || undefined;
}

interface TempNode {
  name: string;
  children: Map<string, TempNode>;
  files: ChangeDto[];
}

function tempRoot(): TempNode {
  return { name: '', children: new Map(), files: [] };
}

function insert(temp: TempNode, components: string[], change: ChangeDto): void {
  if (components.length <= 1) {
    temp.files.push(change);
    return;
  }
  const [head, ...rest] = components;
  let child = temp.children.get(head);
  if (!child) {
    child = tempRoot();
    child.name = head;
    temp.children.set(head, child);
  }
  insert(child, rest, change);
}

function sortNodes(nodes: ChangeTreeNode[]): void {
  nodes.sort((a, b) => {
    if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
    const lower = a.name.toLowerCase().localeCompare(b.name.toLowerCase());
    return lower !== 0 ? lower : a.name.localeCompare(b.name);
  });
}

/**
 * `compress` is the IDEA single-child chain merge: a directory holding nothing but
 * one directory collapses into one `a/b` row. It belongs to the commit tree, not to
 * every tree — the details pane's changed-file list (DESIGN.md D222) mirrors IDEA's
 * own commit-details tree, which keeps every level so a file always sits exactly one
 * indent under the folder that names it.
 */
function finish(temp: TempNode, parentPath: string, section: SectionKind, compress: boolean): ChangeTreeNode {
  const dirPath = parentPath === '' ? temp.name : temp.name === '' ? parentPath : `${parentPath}/${temp.name}`;
  const children = [...temp.children.values()].map((child) => finish(child, dirPath, section, compress));
  const files = temp.files
    .slice()
    .sort((a, b) => a.path.localeCompare(b.path))
    .map<ChangeTreeNode>((change) => ({
      id: `${section}:f:${changeKey(change)}`,
      name: baseName(change.path),
      path: change.path,
      isDir: false,
      kind: change.kind,
      key: changeKey(change),
      children: [],
      fileCount: 1,
      adds: change.additions ?? undefined,
      dels: change.deletions ?? undefined,
      oldPath: change.oldPath ?? undefined,
      conflictState: change.conflict ?? undefined,
      section,
    }));
  const hasFiles = files.length > 0;

  sortNodes(children);

  if (compress && !hasFiles && children.length === 1 && children[0].isDir) {
    const only = children[0];
    only.name = temp.name === '' ? only.name : `${temp.name}/${only.name}`;
    // A merged chain is path-shaped (`a/b/c`): eligible for middle ellipsis.
    only.pathEllipsis = true;
    return only;
  }

  const all = [...children, ...files];
  const node: ChangeTreeNode = {
    id: `${section}:d:${dirPath}`,
    name: temp.name,
    path: dirPath,
    isDir: true,
    children: all,
    fileCount: all.reduce((sum, child) => sum + child.fileCount, 0),
    section,
  };
  return node;
}

function sortTop(nodes: ChangeTreeNode[]): ChangeTreeNode[] {
  sortNodes(nodes);
  return nodes;
}

function directoryNodes(changes: ChangeDto[], section: SectionKind, compress: boolean): ChangeTreeNode[] {
  const root = tempRoot();
  for (const change of changes) {
    insert(root, change.path.split('/').filter(Boolean), change);
  }
  const dirs = [...root.children.values()].map((child) => finish(child, '', section, compress));
  const rootFiles = root.files
    .slice()
    .sort((a, b) => a.path.localeCompare(b.path))
    .map<ChangeTreeNode>((change) => ({
      id: `${section}:f:${changeKey(change)}`,
      name: change.path,
      path: change.path,
      isDir: false,
      kind: change.kind,
      key: changeKey(change),
      children: [],
      fileCount: 1,
      adds: change.additions ?? undefined,
      dels: change.deletions ?? undefined,
      oldPath: change.oldPath ?? undefined,
      conflictState: change.conflict ?? undefined,
      section,
    }));
  return sortTop([...dirs, ...rootFiles]);
}

function moduleOf(path: string, roots: string[]): string | null {
  let best: string | null = null;
  for (const root of roots) {
    if (path === root || path.startsWith(`${root}/`)) {
      if (!best || root.length > best.length) best = root;
    }
  }
  return best;
}

function moduleNodes(changes: ChangeDto[], section: SectionKind, moduleRoots: string[]): ChangeTreeNode[] {
  const groups = new Map<string, TempNode>();
  for (const change of changes) {
    const root = moduleOf(change.path, moduleRoots);
    const groupName = root ?? '(root)';
    let group = groups.get(groupName);
    if (!group) {
      group = tempRoot();
      groups.set(groupName, group);
    }
    const relative = root ? change.path.slice(root.length).replace(/^\/+/, '') : change.path;
    insert(group, relative.split('/').filter(Boolean), change);
  }
  const nodes: ChangeTreeNode[] = [];
  for (const [rootName, temp] of groups) {
    const node = finish(temp, '', section, true);
    node.name = rootName;
    node.path = rootName.startsWith('(') ? '' : rootName;
    node.id = `${section}:d:${rootName}`;
    // The group name replaces the path-shaped name `finish` may have marked;
    // a module root is a label, not a path to ellipsize (its children keep
    // their own flags from the compressed-chain branch above).
    node.pathEllipsis = false;
    nodes.push(node);
  }
  return sortTop(nodes);
}

function buildNodes(changes: ChangeDto[], mode: GroupMode, moduleRoots: string[], section: SectionKind) {
  return mode === 'module' ? moduleNodes(changes, section, moduleRoots) : directoryNodes(changes, section, true);
}

/** Sections are staged → unstaged → unversioned; untracked never merges in. */
export function buildChangeSections(
  changes: ChangeDto[],
  mode: GroupMode,
  moduleRoots: string[],
): ChangeSection[] {
  const tracked = changes.filter((change) => change.kind !== 'untracked');
  const untracked = changes.filter((change) => change.kind === 'untracked');
  const sections: ChangeSection[] = [];

  const staged = tracked.filter((change) => change.stage === 'staged');
  const unstaged = tracked.filter((change) => change.stage === 'unstaged');

  for (const [kind, list] of [
    ['staged', staged],
    ['unstaged', unstaged],
    ['unversioned', untracked],
  ] as const) {
    if (list.length === 0) continue;
    const nodes =
      kind === 'unversioned'
        ? list
            .slice()
            .sort((a, b) => a.path.localeCompare(b.path))
            .map<ChangeTreeNode>((change) => ({
              id: `${kind}:f:${changeKey(change)}`,
              name: change.path,
              path: change.path,
              isDir: false,
              kind: change.kind,
              key: changeKey(change),
              children: [],
              fileCount: 1,
              // Untracked rows never carry counts today (probe72 §Q3: no
              // numstat variant lists them), but the DTO is the source of
              // truth — pass it through rather than hard-coding the absence.
              adds: change.additions ?? undefined,
              dels: change.deletions ?? undefined,
              oldPath: change.oldPath ?? undefined,
              // Untracked rows are flat and show the whole path: eligible for
              // the middle ellipsis (tracked rows stay basenames).
              pathEllipsis: true,
              section: kind,
            }))
        : buildNodes(list, mode, moduleRoots, kind);
    sections.push({
      id: kind,
      kind,
      keys: list.map(changeKey),
      nodes,
      count: list.length,
    });
  }
  return sections;
}

/**
 * The Ignored Files section (DESIGN.md 2.11.1 + 5.3). Deliberately flat and
 * deliberately unselectable: `keys` stays empty and no node carries a `key`, so
 * section headers, Select All, the commit scope and rollback can never reach an
 * ignored path -- a rule-hidden file is not a change, and offering to stage one
 * would be a lie. Directory entries are engine-collapsed (`--untracked-files=normal`
 * reports a wholly ignored folder as a single path), so they render as leaf rows
 * with a trailing slash meaning "everything inside is ignored".
 */
export function buildIgnoredSection(entries: IgnoredFileDto[], note?: string): ChangeSection {
  const nodes = entries.map<ChangeTreeNode>((entry) => {
    const name = entry.path.slice(entry.path.lastIndexOf('/') + 1);
    return {
      id: `ignored:f:${entry.path}`,
      name: entry.directory ? `${name}/` : name,
      path: entry.path,
      isDir: false,
      children: [],
      fileCount: 1,
      directory: entry.directory,
      ignore: entry.rule,
      section: 'ignored',
    };
  });
  return { id: 'ignored', kind: 'ignored', keys: [], nodes, count: entries.length, note };
}

export function collectKeys(node: ChangeTreeNode, out: string[] = []): string[] {
  if (node.key) out.push(node.key);
  for (const child of node.children) collectKeys(child, out);
  return out;
}

export interface FlatRow {
  id: string;
  node: ChangeTreeNode | null;
  section: ChangeSection | null;
  depth: number;
  kind: 'section' | 'dir' | 'file' | 'note';
  /** Text of a `note` row. */
  note?: string;
}

/** Flattens sections into rows honouring the expanded set. */
export function flattenRows(sections: ChangeSection[], expanded: Set<string>): FlatRow[] {
  const rows: FlatRow[] = [];
  const walk = (node: ChangeTreeNode, depth: number) => {
    rows.push({ id: node.id, node, section: null, depth, kind: node.isDir ? 'dir' : 'file' });
    if (node.isDir && expanded.has(node.id)) {
      for (const child of node.children) walk(child, depth + 1);
    }
  };
  for (const section of sections) {
    rows.push({ id: `section:${section.id}`, node: null, section, depth: 0, kind: 'section' });
    if (expanded.has(`section:${section.id}`)) {
      for (const node of section.nodes) walk(node, 1);
      if (section.note) {
        rows.push({ id: `${section.id}:note`, node: null, section, depth: 1, kind: 'note', note: section.note });
      }
    }
  }
  return rows;
}

export function allNodeIds(sections: ChangeSection[]): string[] {
  const ids: string[] = [];
  const walk = (node: ChangeTreeNode) => {
    if (node.isDir) ids.push(node.id);
    node.children.forEach(walk);
  };
  for (const section of sections) {
    ids.push(`section:${section.id}`);
    section.nodes.forEach(walk);
  }
  return ids;
}

export interface CheckState {
  checked: boolean;
  indeterminate: boolean;
}

export function checkState(keys: string[], selected: ReadonlySet<string>): CheckState {
  let hit = 0;
  for (const key of keys) if (selected.has(key)) hit += 1;
  return {
    checked: keys.length > 0 && hit === keys.length,
    indeterminate: hit > 0 && hit < keys.length,
  };
}

/**
 * The details pane's changed-file tree (DESIGN.md D222).
 *
 * The commit-detail read answers a plain path list (`CommitDetailDto::changedFiles`);
 * the pane shows it as IDEA's hierarchical tree — every directory level KEPT (no
 * single-child compression; the opposite posture from the commit tree, declared at
 * `finish`), directories counting their files, collapse keyed by node id. Built on
 * the same trie as the commit tree: one sort rule, one id scheme, one count.
 *
 * The section reuses the `unstaged` kind because `SectionKind` has no fifth member
 * and inventing one would touch every section switch for a consumer that renders no
 * section header; nothing outside these three functions reads it.
 */
export interface DetailTreeRow {
  node: ChangeTreeNode;
  depth: number;
}

export function buildDetailTree(files: ChangedFileDto[]): ChangeSection {
  const changes: ChangeDto[] = files.map((file) => ({
    path: file.path,
    kind: file.kind,
    stage: 'unstaged',
    // The two fields the detail read does not carry, set to the values THIS
    // consumer provably never consults: nothing here selects (the pane has no
    // checkboxes; `keys` exists only because `ChangeSection` has the field), and a
    // historical commit has no conflict to resolve by removal. Left unset they
    // would not type; setting them is honest because the readers are
    // `flattenDetailRows`/`detailAllDirIds`/the pane, none of which read either.
    removalAllowed: false,
    oldPath: file.oldPath ?? null,
  }));
  return { id: 'unstaged', kind: 'unstaged', keys: changes.map(changeKey), nodes: directoryNodes(changes, 'unstaged', false), count: files.length };
}

/** Visible rows in paint order: a collapsed directory contributes only its own row. */
export function flattenDetailRows(section: ChangeSection, expanded: Set<string>): DetailTreeRow[] {
  const rows: DetailTreeRow[] = [];
  const walk = (node: ChangeTreeNode, depth: number) => {
    rows.push({ node, depth });
    if (node.isDir && expanded.has(node.id)) {
      for (const child of node.children) walk(child, depth + 1);
    }
  };
  for (const node of section.nodes) walk(node, 0);
  return rows;
}

/** Every directory id — what 「展开全部」 selects and the fresh paint opens. */
export function detailAllDirIds(section: ChangeSection): string[] {
  const ids: string[] = [];
  const walk = (node: ChangeTreeNode) => {
    if (node.isDir) ids.push(node.id);
    for (const child of node.children) walk(child);
  };
  for (const node of section.nodes) walk(node);
  return ids;
}
