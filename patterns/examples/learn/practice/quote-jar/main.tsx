/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A jar of sentences worth keeping. Each day another one lies on the table, and
 * a press on the jar draws one by chance.
 *
 * Practice for level 2. Uses what 04, 05, 06, 08 and 09 show. `quotes.ts` has
 * the starting sentences and the look of the jar.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  fieldStyle,
  jarStyle,
  type Quote,
  slipColor,
  slipPlace,
  slipStyle,
  type StartingQuotes,
  submitStyle,
  textStyle,
} from "./quotes.ts";

interface State {
  quotes: Default<Quote[], StartingQuotes>;

  /** The slip on the table of this tab. Absent means the one of the day. */
  drawn: PerSession<Quote | undefined>;

  // The slip that this tab is writing.
  text: PerSession<Default<string, "">>;
  by: PerSession<Default<string, "">>;
}

/** `shown` lies on the table already, so the handler draws another one. */
const draw = handler<{ shown?: Quote }, State>(({ shown }, s, ctx) => {
  const others = s.quotes.filter((quote) => !quote.out && quote !== shown);
  const quote = others[Math.floor(ctx.random() * others.length)];
  if (quote === undefined) {
    throw new Error("There is no other slip in the jar.");
  }
  s.drawn = quote;
});

const typeText = handler<{ value: string }, State>((e, s) => {
  s.text = e.value;
});

const typeBy = handler<{ value: string }, State>((e, s) => {
  s.by = e.value;
});

/**
 * The button sends no values. What the page shows can lack the last letter if
 * somebody presses right after typing it, and the fields in `s` have it.
 */
const add = handler<void, State>((_, s) => {
  const text = s.text.trim();
  // The second of two quick presses finds both fields empty.
  if (text === "" && s.by === "") return;
  if (text === "") throw new Error("Write the sentence first.");
  if (text.length > 300) {
    throw new Error("A slip has room for 300 characters.");
  }
  s.quotes.push({ text, by: s.by.trim(), out: false });
  s.drawn = s.quotes.at(-1);
});

/** Empties the fields after `add`, or keeps them if `add` refuses them. */
const clearFields = handler<void, State>((_, s) => {
  const text = s.text.trim();
  if (text === "" || text.length > 300) return;
  s.text = "";
  s.by = "";
});

/**
 * The slip stays on the table until the next one is drawn. If another slip took
 * its place at once, the second press of a double click would take that one out.
 */
const takeOut = handler<{ quote: Quote }, State>(({ quote }, s) => {
  quote.out = true;
  s.drawn = quote;
});

const putBack = handler<void, State>((_, s) => {
  for (const quote of s.quotes) quote.out = false;
});

const throwAway = handler<void, State>((_, s) => {
  for (const quote of s.quotes.filter((quote) => quote.out)) {
    s.quotes.remove(quote);
  }
  s.drawn = undefined;
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const inside = s.quotes.filter((quote) => !quote.out);
  const outside = s.quotes.filter((quote) => quote.out);
  const count = inside.length;
  // The remainder gives each day the next place in the list. When a slip is
  // added or taken out, today can get another sentence.
  const ofTheDay = count === 0 ? undefined : inside[utcDay % count];
  const shown = s.drawn ?? ofTheDay;
  const places = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17];
  return {
    shown: shown?.text,
    count,
    outside: outside.map((quote) => quote.text),
    [TITLE]: "Quote jar",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a8324f", dark: "#ffa3b5" } }}>
        <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:2rem;box-sizing:border-box;width:100%;max-width:52rem;margin:0 auto;padding:1.5rem 1rem">
          <button
            type="button"
            aria-label="Draw a slip"
            style={jarStyle}
            onClick={() =>
              draw(s)({ shown })}
          >
            <svg viewBox="0 0 160 210" width="176" height="231">
              <path
                d="M38 24 V40 Q14 50 14 76 V178 Q14 200 36 200 H124 Q146 200 146 178 V76 Q146 50 122 40 V24 Z"
                fill="#8fc3d6"
                fill-opacity="0.22"
                stroke="currentColor"
                stroke-width="3"
              />
              {places.map((n) =>
                n < count && (
                  <rect
                    x="-17"
                    y="-8"
                    width="34"
                    height="16"
                    transform={slipPlace(n)}
                    fill={slipColor(n)}
                    stroke="#0002"
                  />
                )
              )}
              <rect x="32" y="8" width="96" height="18" rx="5" fill="#a8324f" />
            </svg>
            <strong>Draw a slip</strong>
            <span style="color:var(--cf-theme-color-text-muted)">
              {count === 1 ? "1 in the jar" : `${count} in the jar`}
            </span>
          </button>
          <section
            aria-label="On the table"
            style="flex:1 1 20rem;min-width:0;display:grid;gap:1rem;justify-items:start"
          >
            <h1 style="margin:0;font-size:1rem;font-weight:600;color:var(--cf-theme-color-primary)">
              {shown === ofTheDay ? "The sentence of today" : "From the jar"}
            </h1>
            {shown === undefined
              ? <p>The jar is empty. Which sentence do you want to keep?</p>
              : (
                <div role="status" style={slipStyle}>
                  <p style={textStyle(shown.text)}>{shown.text}</p>
                  {shown.by !== "" && (
                    <p style="margin:0;overflow-wrap:anywhere">{shown.by}</p>
                  )}
                </div>
              )}
            {shown !== undefined && !shown.out && (
              <cf-button
                variant="ghost"
                color="neutral"
                onClick={() => takeOut(s)({ quote: shown })}
              >
                Take this one out of the jar
              </cf-button>
            )}
          </section>
          <form
            role="form"
            aria-label="Write a slip"
            onSubmit={clearFields(s)}
            style="flex:1 0 100%;display:grid;gap:0.5rem;justify-items:start"
          >
            <input
              aria-label="A sentence worth keeping"
              placeholder="A sentence worth keeping"
              style={fieldStyle}
              value={s.text}
              onInput={typeText(s)}
            />
            <input
              aria-label="Who said it"
              placeholder="Who said it, and where"
              style={fieldStyle}
              value={s.by}
              onInput={typeBy(s)}
            />
            <button
              type="submit"
              style={submitStyle}
              onClick={add(s)}
            >
              Put it in the jar
            </button>
          </form>
          {outside.length > 0 && (
            <section
              aria-label="Beside the jar"
              style="flex:1 0 100%"
            >
              <h2 style="margin:0 0 0.5rem;font-size:1rem">Beside the jar</h2>
              {outside.map((quote) => (
                <p style="margin:0 0 0.5rem;overflow-wrap:anywhere;font-family:Georgia, serif">
                  {quote.text}
                </p>
              ))}
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                <cf-button variant="outline" onClick={putBack(s)}>
                  Put back in the jar
                </cf-button>
                <cf-button
                  variant="ghost"
                  color="neutral"
                  onClick={throwAway(s)}
                >
                  Throw away
                </cf-button>
              </div>
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
