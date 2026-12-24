// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Searches a text that is too long for one event. Each part is an event of its
 * own, which `once` sends after the one before it.
 */

import {
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  text: Default<string, "">;
  imports: Default<number, 0>;
  from: Default<number, 0>;
  links: Default<{ url: string }[], []>;
}

/**
 * The least and the most characters of a part. The longest text that a field
 * can hold has 27 parts of the least size.
 */
const LEAST = 40_000;
const MOST = 50_000;

const load = handler<{ text: string }, State>(({ text }, s) => {
  s.text = text;
  s.imports += 1;
  s.from = 0;
});

/**
 * Loads a text of `size` characters with a link at the end of each line. The
 * fuel of an event is enough to make about 400,000.
 */
const fill = handler<{ size: number }, State>(({ size }, s) => {
  const line = `${"word ".repeat(1_990)}https://example.org/a\n`;
  s.text = line.repeat(Math.ceil(size / line.length)).slice(0, size);
  s.imports += 1;
  s.from = 0;
});

const readPart = handler<{ from: number }, State>(({ from }, s) => {
  // Everyone who may write can call a verb, so it checks what it is sent.
  if (from !== s.from) return;
  let part = s.text.slice(from, from + MOST);
  if (from + part.length < s.text.length) {
    // A part must not cut a link, so end it with a line or a word.
    const end = Math.max(part.lastIndexOf("\n"), part.lastIndexOf(" "));
    if (end > LEAST) part = part.slice(0, end);
  }
  for (const link of part.matchAll(/https?:\/\/\S+/g)) {
    s.links.push({ url: link[0] });
  }
  s.from = from + part.length;
});

export default pattern((s: PatternState<State>) => {
  const next = readPart(s);
  const size = s.text.length;
  const reading = once(
    next,
    s.from < size ? { from: s.from } : undefined,
    { imports: s.imports, from: s.from },
  );
  return {
    load: load(s),
    next,
    [TITLE]: "Links",
    fill: fill(s),
    count: s.links.length,
    from: s.from,
    problem: reading.error ?? "",
    [UI]: (
      <section>
        <p>
          {reading.error !== undefined
            ? `The import stopped: ${reading.error}`
            : s.from < size
            ? `Read ${s.from} of ${size} characters`
            : "Everything is read"}
        </p>
        <ul>{s.links.map((link) => <li>{link.url}</li>)}</ul>
      </section>
    ),
  };
});
