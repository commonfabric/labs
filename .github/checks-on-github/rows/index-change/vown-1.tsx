import { handler, pattern, type Default, type InstanceRef, type PatternState, UI, type JSX, type Verb } from "@commonfabric/pattern-language";
interface Line { text: string; rank: number }
interface Shown { texts: { text: string }[] }
type CardInput = { lines: Line[]; hit: Default<string, "-"> };
const raise = handler<{ text: string }, CardInput>(({ text }, s) => {
  if (s.lines.some((l) => l.text >= text && l.text <= text)) s.hit = `${text} found`;
  else s.hit = `${text} missing`;
});
const add = handler<{ text: string }, CardInput>(({ text }, s) => {
  s.lines.push({ text, rank: 5 });
});
export const Card = pattern<CardInput, { raise: Verb<{ text: string }>; add: Verb<{ text: string }>; hit: string; texts: { text: string }[]; [UI]: JSX.Element }>((s: PatternState<CardInput>) => ({
  raise: raise(s), add: add(s), hit: s.hit,
  texts: s.lines.filter((l) => l.text === "own").toSorted((a, b) => b.rank - a.rank).slice(0, 3).map((l) => ({ text: l.text })),
  [UI]: <p>card</p>,
}));
type Page = { lines: Line[]; cards: Default<{ piece: InstanceRef<Shown> }[], []> };
const make = handler<{ text: string }, Pick<Page, "lines" | "cards">>(({ text }, s) => {
  if (s.lines.some((l) => l.text >= text && l.text <= text)) return;
  const piece: InstanceRef<Shown> = Card({ lines: s.lines });
  s.cards.push({ piece });
});
const keep = handler<{}, Pick<Page, "cards">>((_, s) => {
  const own: InstanceRef<Shown> = Card({ lines: [{ text: "own", rank: 1 }] });
  s.cards.push({ piece: own });
});
const fill = handler<{}, Pick<Page, "lines">>((_, s) => {
  for (let i = 0; i < 500; i++) s.lines.push({ text: `line ${i}`, rank: i });
});
export default pattern((s: PatternState<Page>) => ({
  make: make(s), keep: keep(s), fill: fill(s), cards: s.cards.map((c) => ({ piece: c.piece })),
  found: s.lines.filter((l) => l.text === "own").toSorted((a, b) => b.rank - a.rank).slice(0, 3).map((l) => ({ text: l.text })),
  [UI]: <p>page</p>,
}));
