// The `find` action: the search over everything (find/index.html) in the wikis. hazel-cms searches one wiki at a time.
import type { CallContext } from '@tiaforge-ui/sinter';
import type { FoundPage, FoundPages } from '../lib/find.ts';
import type { WikiHit, WikiSpace } from '../lib/wiki.ts';

const API = '/wiki-api/admin/api';

/** The pages of all the user's wikis that have `q`, at most `limit` of each: the best of each wiki first, then the second
 *  best …, since how well they match is known within a wiki only. The encrypted wikis are not among them: the server cannot
 *  read them, and does not name them here. A wiki that does not answer leaves the others (`whole`). */
export async function pages(q: string, limit: number, ctx: CallContext): Promise<FoundPages> {
  const { items: spaces } = (await ctx.request(`${API}/spaces`)) as { items: WikiSpace[] };
  const answers = await Promise.allSettled(spaces.map(async (s): Promise<FoundPage[]> => {
    const space = s.personal ? '' : s.id;
    const query = new URLSearchParams({ q, limit: String(limit), ...(space ? { space } : {}) });
    const { items } = (await ctx.request(`${API}/search?${query}`)) as { items: WikiHit[] };
    return items.map((hit) => ({ ...hit, space, name: s.personal ? '' : s.name }));
  }));
  const lists = answers.map((a) => (a.status === 'fulfilled' ? a.value : []));
  const found: FoundPage[] = [];
  for (let i = 0; lists.some((l) => i < l.length); i++) for (const l of lists) if (l[i]) found.push(l[i]!);
  return { pages: found, whole: answers.every((a) => a.status === 'fulfilled') };
}
