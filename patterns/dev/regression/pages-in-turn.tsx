// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md

/**
 * Reads one page after the other. Each answer names the next page, and `once`
 * passes it to the handler that asks for that page.
 */

import {
  type Default,
  fetchJson,
  handler,
  once,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Page {
  subjects: string[];
  next?: number;
}

interface State {
  imports: Default<number, 0>;
  page: Default<number, 0>;
  mails: Default<{ subject: string }[], []>;
}

const start = handler<void, State>((_, s) => {
  s.imports += 1;
  s.page = 1;
});

const save = handler<{ at: number; page: Page }, State>(({ at, page }, s) => {
  if (at !== s.page) return;
  for (const subject of page.subjects) s.mails.push({ subject });
  s.page = page.next ?? 0;
});

export default pattern((s: PatternState<State>) => {
  const next = save(s);
  const answer = fetchJson<Page>({
    url: s.page > 0 ? `/mails?import=${s.imports}&page=${s.page}` : undefined,
  });
  const saving = once(
    next,
    answer.result !== undefined
      ? { at: s.page, page: answer.result }
      : undefined,
    { key: { imports: s.imports, page: s.page } },
  );
  return {
    start: start(s),
    next,
    page: s.page,
    count: s.mails.length,
    problem: answer.error ?? saving.error ?? "",
  };
});
