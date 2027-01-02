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

  /** What this tab has drawn. Absent means the sentence of the day. */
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
  s.text = "";
  s.by = "";
});

const setOut = handler<{ quote: Quote; out: boolean }, State>((e) => {
  e.quote.out = e.out;
});

const throwAway = handler<{ quote: Quote }, State>(({ quote }, s) => {
  s.quotes.remove(quote);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const inside = s.quotes.filter((quote) => !quote.out);
  const outside = s.quotes.filter((quote) => quote.out);
  const count = inside.length;
  // The remainder gives each day the next place in the list. When a slip is
  // added or taken out, today can get another sentence.
  const ofTheDay = count === 0 ? undefined : inside[utcDay % count];
  const shown = s.drawn !== undefined && !s.drawn.out ? s.drawn : ofTheDay;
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
            {shown !== undefined && (
              <cf-button
                variant="ghost"
                color="neutral"
                onClick={() => setOut(s)({ quote: shown, out: true })}
              >
                Take this one out of the jar
              </cf-button>
            )}
          </section>
          {/* With two fields, Enter needs a submit button. A cf-button is none. */}
          <form
            role="form"
            aria-label="Write a slip"
            onSubmit={add(s)}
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
            <button type="submit" style={submitStyle}>Put it in the jar</button>
          </form>
          {outside.length > 0 && (
            <section
              aria-label="Beside the jar"
              style="flex:1 0 100%"
            >
              <h2 style="margin:0 0 0.5rem;font-size:1rem">Beside the jar</h2>
              {outside.map((quote) => (
                <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0 0.5rem">
                  <span style="flex:1 1 14rem;min-width:0;overflow-wrap:anywhere;font-family:Georgia, serif">
                    {quote.text}
                  </span>
                  <div style="display:flex;margin-left:auto">
                    <cf-button
                      variant="ghost"
                      aria-label={`Put back: ${quote.text}`}
                      onClick={() => setOut(s)({ quote, out: false })}
                    >
                      Put back
                    </cf-button>
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      aria-label={`Throw away: ${quote.text}`}
                      onClick={() => throwAway(s)({ quote })}
                    >
                      Throw away
                    </cf-button>
                  </div>
                </div>
              ))}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
