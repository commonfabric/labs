/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Saves pages of any length, which a test cannot write itself. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
import { type Page, pageFrom, sameText, summaryOf } from "./pages.ts";

interface State {
  pages: Default<Page[], []>;
}

const save = handler<{ word: string; times: number; end?: string }, State>(
  ({ word, times, end }, s) => {
    const text = "a" + word.repeat(times) + (end ?? "");
    const row = pageFrom({ title: "", text, ask: true });
    if (sameText(s.pages.at(-1), row)) return;
    s.pages.push(row);
    const page = s.pages.at(-1);
    if (page !== undefined) page.summary = summaryOf(text);
  },
);

export const LongPages = pattern((s: PatternState<State>) => ({
  save: save(s),
  sizes: s.pages.map((page) => ({
    title: page.title.length,
    given: page.given.length,
    rest: page.rest.length,
    summary: page.summary.length,
  })),
}));
