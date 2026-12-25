import { handler, pattern, type Default, type InstanceRef, type JSX, type PatternState, type Verb, UI } from "@commonfabric/pattern-language";
interface Line { text: string; rank: number; group: string }
interface Shown { top: { text: string }[]; add: Verb<{ text: string }>; [UI]: JSX.Element }
type CardInput = { lines: Line[]; group: string };
const add = handler<{ text: string }, CardInput>(({ text }, s) => {
  s.lines.push({ text, rank: 9999, group: s.group });
});
/** Reads the list by its group and rank. The page reads it by its text. */
export const Card = pattern<CardInput, Shown>((s: PatternState<CardInput>) => ({
  add: add(s),
  top: s.lines.filter((l) => l.group === "a").toSorted((x, y) => y.rank - x.rank).slice(0, 3).map((l) => ({ text: l.text })),
  [UI]: <p>card</p>,
}));
type Page = { lines: Line[]; cards: Default<{ piece: InstanceRef<Shown> }[], []> };
const fill = handler<{}, Pick<Page, "lines">>((_, s) => {
  for (let i = 0; i < 500; i++) s.lines.push({ text: i % 100 === 0 ? "wanted" : "line", rank: i, group: i % 2 === 0 ? "a" : "b" });
});
const lend = handler<{}, Page>((_, s) => {
  const piece: InstanceRef<Shown> = Card({ lines: s.lines, group: "a" });
  s.cards.push({ piece });
});
export default pattern((s: PatternState<Page>) => ({
  fill: fill(s), lend: lend(s), cards: s.cards.map((c) => ({ piece: c.piece })),
  found: s.lines.filter((l) => l.text === "wanted").toSorted((x, y) => x.rank - y.rank).slice(0, 50).map((l) => ({ text: l.text })),
  [UI]: <p>page</p>,
}));
