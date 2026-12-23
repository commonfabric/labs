/** A shared reading list for clients that supply their own controls. */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type ReadingList = { titles: Default<{ title: string }[], []> };

const add = handler<{ title: string }, ReadingList>(({ title }, s) => {
  if (title.length === 0) throw new Error("Enter a title");
  s.titles.push({ title });
});

export default pattern((s: PatternState<ReadingList>) => ({
  items: s.titles.map((item) => ({ title: item.title })),
  count: s.titles.length,
  add: add(s),
}));
