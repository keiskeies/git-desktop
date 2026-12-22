import {
  BuildOutlined,
  CodeOutlined,
  FileImageOutlined,
  FileOutlined,
  FileTextOutlined,
  Html5Outlined,
  JavaOutlined,
  JavaScriptOutlined,
  LockOutlined,
  ProfileOutlined,
  PythonOutlined,
  RubyOutlined,
  SettingOutlined,
} from '@ant-design/icons';
import { fileKindOf, type FileKind } from '../../lib/fileKind';

/**
 * The type glyph of one change-tree file row (DESIGN.md 2.1 line 72 「文件行：类型图标」).
 *
 * This file is only the `FileKind → glyph` pairing; the taxonomy itself lives in
 * `lib/fileKind.ts` where it is unit-testable. The split exists because the
 * pairing is a visual decision that can change without touching the rules — the
 * glyph set is what 5.9's 「实测核对」 discipline applies to, the classification is not.
 *
 * Glyphs are chosen by *shape at 16px*, not by brand: inside the icon column the
 * user is scanning for "is this something I wrote", so a lock, a page, a bracket
 * pair and a picture must read at a glance and survive both themes. Colour is
 * deliberately not part of the pairing — 5.9 reserves hue for the status column,
 * and a second coloured column beside it would compete with the real signal
 * (see the 「Why no colour」 note in `lib/fileKind.ts`).
 */
const GLYPH_BY_KIND: Record<FileKind, typeof FileOutlined> = {
  // The Octoverse coverage set: the three highest-volume languages each get their
  // own mark, the rest of the source world shares the bracket pair.
  javascript: JavaScriptOutlined,
  python: PythonOutlined,
  java: JavaOutlined,
  ruby: RubyOutlined,
  code: CodeOutlined,
  webmarkup: Html5Outlined,
  // The action-bearing family: an image row opens the comparison viewer, not a diff.
  image: FileImageOutlined,
  prose: FileTextOutlined,
  data: ProfileOutlined,
  settings: SettingOutlined,
  build: BuildOutlined,
  // "Machine-generated, do not hand-edit" — the one glyph that should look closed.
  lock: LockOutlined,
  generic: FileOutlined,
};

export interface FileKindIconProps {
  /** Repo-relative path, i.e. `ChangeTreeNode.path` — the tree's only file identity. */
  path: string;
}

export function FileKindIcon({ path }: FileKindIconProps) {
  const Glyph = GLYPH_BY_KIND[fileKindOf(path)];
  // Decorative: the adjacent file name is the accessible content, and antd's own
  // per-icon `aria-label` ("file", "lock", …) would make every row in a list of
  // files announce a redundant noun.
  return <Glyph aria-hidden />;
}
