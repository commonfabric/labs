/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Saves pages of any length, which a test cannot write itself. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
import { type Page, pageFrom, summaryOf } from "./pages.ts";

interface State {
  pages: Default<Page[], []>;
}

const save = handler<{ word: string; times: number }, State>(
  ({ word, times }, s) => {
    const text = "a" + word.repeat(times);
    s.pages.push(pageFrom({ title: "", text, ask: true }));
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
