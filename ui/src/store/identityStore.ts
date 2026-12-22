import { create } from 'zustand';
import { api } from '../api/commands';
import type {
  AuthorFieldDto,
  CommitDto,
  IdentityDto,
  IdentityHalfDto,
  IdentitySource,
} from '../api/types';

/**
 * "Me" for the Log: who the commits *in this repository* are signed as, as
 * reported by the engine (DESIGN.md 5.5). Derived from the effective identity
 * rather than from the top commit's author, which is what this used to do — that
 * made the menu claim a stranger's name was you whenever the newest commit was
 * someone else's, and `User ▸ me` then filtered to that stranger.
 */
export interface MeFilter {
  /** Sent as `LogFilterDto.user`; email when one is usable, name otherwise. */
  needle: string;
  /** The commit field the engine compares `needle` against, from the same
   *  engine answer — never re-derived here, or the highlight and the filter
   *  would disagree about what "mine" means. */
  field: AuthorFieldDto;
  /** The menu label: the author name, so the row reads like a person rather
   *  than like an address. */
  label: string;
  /** Which config layer the needle's field is configured in, shown as the menu
   *  hint. Provenance is what makes "me" credible when a repository pins its own
   *  `user.name`: the row says which identity it means instead of leaving the
   *  user to guess whether a bot address is a bug. */
  source: IdentitySource | null;
}

/**
 * Keyed by repository like `trustStore`/`opsStore`, because the commit identity
 * is a repository-level fact: a repository can pin its own `user.name`/`user.email`
 * (DESIGN.md 4.10), so both readings of it change when the active repository
 * changes. Keying also means a slow reply for a repository the user left can
 * never mislabel the one they switched to — the answer is stored under the id it
 * describes, so no request-generation counter is needed.
 *
 * `null` means "unreadable", which is different from "read and unset" (an unset
 * identity is a `dto` whose halves are empty). Surfaces must render `null` as an
 * honestly disabled/empty affordance, never as a missing value the user should
 * "fix" (D32).
 */
interface IdentityState {
  identities: Record<string, IdentityDto | null>;
  load: (repoId: string) => Promise<void>;
  forget: (repoId: string) => void;
}

/**
 * The one place that turns an `IdentityDto` into a `MeFilter`, so the menu, the
 * filter and the row highlight all read the same projection. Returns `null` when
 * the engine found no usable needle: the menu item is then honestly disabled
 * rather than selecting a filter that hides every row (D32).
 */
export function meFilterOf(identity: IdentityDto | null): MeFilter | null {
  if (!identity) return null;
  const effective = identity.effective;
  if (!effective.filterNeedle || !effective.filterField) return null;
  // The label falls back to the needle itself when only an email is configured:
  // an empty menu entry is worse than an address, and the address is still the
  // truthful description of that identity.
  const label = effective.name?.value ?? effective.filterNeedle;
  const source =
    effective.filterField === 'email' ? effective.email?.source ?? null : effective.name?.source ?? null;
  return { needle: effective.filterNeedle, field: effective.filterField, label, source };
}

/**
 * The identity of the *person* — the machine-level layers the user configured
 * once (system + global), excluding repository data. This is what the identity
 * wizard prefills and writes back; `effective` answers a different question
 * ("what would git sign with *here*") and is never prefilled into a form,
 * because saving what git merely resolved locally would pin it into config.
 */
export function personIdentityOf(identity: IdentityDto | null): IdentityHalfDto | null {
  return identity?.user ?? null;
}

/**
 * Whether a loaded row is "mine", using the field the engine filtered on. Lives
 * next to [`meFilterOf`] on purpose: the dimming and the `User ▸ me` filter must
 * be two readings of one answer, or the Log shows highlighted rows for a filter
 * the engine itself rejected.
 */
export function isMyCommit(me: MeFilter | null, commit: CommitDto): boolean {
  if (!me) return false;
  return (me.field === 'email' ? commit.authorEmail : commit.authorName) === me.needle;
}

export const useIdentityStore = create<IdentityState>((set, get) => ({
  identities: {},

  load: async (repoId) => {
    try {
      const dto = await api.dispatch({ type: 'identity', repoId });
      set({ identities: { ...get().identities, [repoId]: dto } });
    } catch {
      // Deliberately silent, and deliberately *not* an error banner: the read can
      // only fail if git cannot list config at all, and every surface that shows
      // identity degrades to "unknown" (D32) — `User ▸ me` goes disabled and the
      // wizard starts empty. Surfacing an error here would compete with a real
      // error in the same slot (the Log banner, the dialog's own error line).
      set({ identities: { ...get().identities, [repoId]: null } });
    }
  },

  forget: (repoId) => {
    const { [repoId]: _removed, ...rest } = get().identities;
    set({ identities: rest });
  },
}));
