/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Reads the text of a receipt and writes its lines into a book of purchases.
 *
 * New here: `generateObject`, which asks a language model for an answer of a
 * declared type. A model can be wrong, so its answer is only a proposal: the
 * page compares it with the printed total, a person approves it, and a handler
 * checks it again and saves exactly what that person saw.
 */

import {
  type Default,
  generateObject,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  type Book,
  type Category,
  explain,
  instructions,
  money,
  oneLine,
  printed,
  type Purchase,
  type Reading,
  spentOn,
  sumOf,
} from "./money.ts";

interface State {
  /** Shared by everybody who uses the page. */
  book: Book;

  /** The receipt that this person is typing or has pasted. */
  text: PerUser<
    Default<
      string,
      "GREEN CORNER MARKET\n31.12.2026 17:42\n\nMilk 1L x2        3.18\nBananas 0.84 kg   1.67\nOlive oil 0.5 L   8.99\nDark chocolate    2.49\nDish soap         1.95\n\nTOTAL            18.28\nCARD             18.28"
    >
  >;

  /** The text that the model got. Without one there is no request. */
  asked?: PerUser<string>;

  /** Counts the questions, so that the same text can be read again. */
  attempt: PerUser<Default<number, 0>>;

  /** The category for a line that is written by hand. */
  category: PerSession<Default<Category, "food">>;

  /** How many lines of the book this tab shows. */
  shown: PerSession<Default<number, 50>>;
}

const edit = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});

/** `attempt` is as in 32, so that two quick presses ask only once. */
const read = handler<{ attempt: number }, State>(({ attempt }, s) => {
  if (attempt !== s.attempt) return;
  if (s.text.trim() === "") throw new Error("Paste the text of a receipt.");
  s.asked = s.text;
  s.attempt += 1;
});

const discard = handler<void, State>((_, s) => {
  s.asked = undefined;
});

/** Saves the proposal that the page sent along with the press. */
const approve = handler<{ reading: Reading }, State>(({ reading }, s) => {
  // After a second press, or in another tab, the receipt may be in already.
  if (s.asked === undefined) throw new Error("This receipt is done.");
  if (!/^\d{4}-\d\d-\d\d$/.test(reading.day)) {
    throw new Error("The receipt has no clear date. Add it to the text.");
  }
  // Fails for a day that no calendar has, such as February 30.
  const day = Temporal.PlainDate.from(reading.day).toString();
  if (reading.lines.length === 0) {
    throw new Error("The model found no lines. Read the receipt again.");
  }
  for (const line of reading.lines) {
    if (!Number.isSafeInteger(line.cents)) {
      throw new Error("An amount is not in whole cents. Read it again.");
    }
    s.book.push({
      item: oneLine(line.item),
      cents: line.cents,
      category: line.category,
      shop: oneLine(reading.shop),
      day,
    });
  }
  s.asked = undefined;
  s.text = "";
});

const choose = handler<{ category: Category }, State>(({ category }, s) => {
  s.category = category;
});

const writeDown = handler<{ line: string; category: Category }, State>(
  ({ line, category }, s, { utcDay }) => {
    const parts = line.trim().match(/^(.+?) +(\d{1,7})[.,](\d\d)$/);
    if (parts === null) {
      throw new Error("Write a name and an amount, such as Bread 3.40.");
    }
    // In "Oven 1 234,50", the 1 can belong to the name or to the amount.
    if (/(^| )\d{1,3}$/.test(parts[1]) && parts[2].length === 3) {
      throw new Error(
        "Write 1 234.50 as 1234.50. After a number in a name, write a colon.",
      );
    }
    s.book.push({
      item: parts[1],
      cents: Number(parts[2]) * 100 + Number(parts[3]),
      category,
      shop: "By hand",
      // The day in UTC. In the evening west of Greenwich it is tomorrow.
      day: new Date(utcDay * 86_400_000).toISOString().slice(0, 10),
    });
  },
);

/**
 * A line that is struck out stays in its place and no longer counts. If it left
 * the list, a second quick press would strike out the line that moves up.
 */
const strike = handler<{ purchase: Purchase; struck: boolean }, State>(
  ({ purchase, struck }) => {
    purchase.struck = struck;
  },
);

/**
 * The book grows for years, and a page that has too much to do is refused. So it
 * sorts and shows only the lines that were written last.
 */
const MOST = 500;

const showMore = handler<void, State>((_, s) => {
  s.shown = Math.min(s.shown + 50, MOST);
});

function lineStyle(struck: boolean): string {
  const look = struck
    ? "text-decoration:line-through;opacity:0.6"
    : "opacity:1";
  return `display:grid;flex:1;min-width:0;overflow-wrap:anywhere;${look}`;
}

/** Draws the share of a category in everything that was spent. */
function barStyle(cents: number, total: number): string {
  const share = total > 0 ? Math.max(0, Math.round(100 * cents / total)) : 0;
  return `height:0.5rem;width:${share}%;background-color:var(--cf-theme-color-primary)`;
}

export default pattern((s: PatternState<State>) => {
  const answer = generateObject<Reading>({
    system: instructions(),
    prompt: s.asked,
    key: s.attempt,
  });
  const reading = answer.result;
  const sum = reading !== undefined ? sumOf(reading) : 0;
  const difference = reading !== undefined ? reading.totalCents - sum : 0;

  const categories: Category[] = ["food", "home", "health", "treats", "other"];
  const spending = categories.map((category) => ({
    category,
    cents: spentOn(s.book, category),
  }));
  const total = spending.reduce((sum, one) => sum + one.cents, 0);
  const latestFirst = s.book.slice(-MOST).toSorted((a, b) =>
    a.day < b.day ? 1 : a.day > b.day ? -1 : 0
  );

  return {
    book: s.book,
    total,
    text: s.text,
    attempt: s.attempt,
    waiting: answer.pending,
    problem: answer.error,
    reading,
    difference,
    read: read(s),
    approve: approve(s),
    writeDown: writeDown(s),
    [TITLE]: "Receipts",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1f7a5c", dark: "#7fd6b4" } }}>
        <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(16rem, 1fr));align-items:start;gap:2.5rem;width:100%;max-width:64rem;box-sizing:border-box;margin:0 auto;padding:2rem 1rem">
          <section
            aria-label="Receipt"
            style="display:grid;gap:1rem;justify-self:center;width:100%;max-width:21rem;box-sizing:border-box;padding:1.5rem 1.25rem;border:1px solid var(--cf-theme-color-border);border-top:4px dashed var(--cf-theme-color-border);border-bottom:4px dashed var(--cf-theme-color-border);box-shadow:0 6px 20px rgba(0, 0, 0, 0.12)"
          >
            <cf-theme theme={{ fontFamily: "Menlo, Consolas, monospace" }}>
              {reading !== undefined
                ? (
                  <pre
                    aria-label="Proposal"
                    style="margin:0;padding:0;white-space:pre-wrap;overflow-wrap:anywhere;background-color:transparent;font-size:0.875rem;line-height:1.7"
                  >
                    {printed(reading)}
                  </pre>
                )
                : (
                  <cf-textarea
                    aria-label="Text of the receipt"
                    placeholder="Paste the text of a receipt"
                    rows={13}
                    value={s.text}
                    disabled={answer.pending}
                    oncf-input={edit(s)}
                  />
                )}
            </cf-theme>
            {reading !== undefined
              ? (
                <div style="display:grid;gap:1rem">
                  <p role="status" style="margin:0">
                    {reading.lines.length === 0
                      ? "The model found no lines in this text."
                      : difference === 0
                      ? "The lines add up to the printed total."
                      : `The lines add up to ${
                        money(sum)
                      }, and the receipt says ${
                        money(reading.totalCents)
                      }. Compare them before you save.`}
                  </p>
                  <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                    <cf-button
                      color="primary"
                      variant="solid"
                      onClick={() => approve(s)({ reading })}
                    >
                      Write into the book
                    </cf-button>
                    <cf-button variant="outline" onClick={discard(s)}>
                      Back to the text
                    </cf-button>
                  </div>
                </div>
              )
              : (
                <div style="display:grid;justify-items:start;gap:0.75rem">
                  <cf-button
                    color="primary"
                    variant="solid"
                    disabled={answer.pending}
                    onClick={() => read(s)({ attempt: s.attempt })}
                  >
                    Read the receipt
                  </cf-button>
                  <p
                    role="status"
                    style="margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)"
                  >
                    {answer.pending
                      ? "Reading the receipt…"
                      : answer.error !== undefined
                      ? explain(answer.error)
                      : "The text goes to the language model of this server. Nothing is saved before you approve it."}
                  </p>
                </div>
              )}
          </section>

          <section style="display:grid;gap:1.5rem">
            <h1 style="margin:0;font-size:1.25rem">What we bought</h1>
            <div style="display:grid;gap:0.5rem">
              {spending.map(({ category, cents }) => (
                <div style="display:grid;grid-template-columns:4rem 1fr 4rem;align-items:center;gap:0.75rem">
                  <span>{category}</span>
                  <div style={barStyle(cents, total)} />
                  <span style="text-align:right;font-variant-numeric:tabular-nums">
                    {money(cents)}
                  </span>
                </div>
              ))}
            </div>
            <ul style="display:grid;margin:0;padding:0">
              {latestFirst.slice(0, s.shown).map((purchase) => (
                <li style="display:flex;align-items:center;gap:0.75rem;padding:0.5rem 0;border-top:1px solid var(--cf-theme-color-border)">
                  <span style={lineStyle(purchase.struck === true)}>
                    <span>{purchase.item}</span>
                    <small style="color:var(--cf-theme-color-text-muted)">
                      {purchase.day}, {purchase.shop}
                    </small>
                  </span>
                  <span style="font-variant-numeric:tabular-nums">
                    {money(purchase.cents)}
                  </span>
                  <cf-button
                    variant="ghost"
                    size="sm"
                    aria-label={purchase.struck
                      ? `Count ${purchase.item} again`
                      : `Strike out ${purchase.item}`}
                    onClick={() =>
                      strike(s)({ purchase, struck: !purchase.struck })}
                  >
                    {purchase.struck ? "↺" : "×"}
                  </cf-button>
                </li>
              ))}
            </ul>
            {s.book.length > s.shown && (
              <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem">
                <span>The latest {s.shown} of {s.book.length}</span>
                {s.shown < MOST && (
                  <cf-button variant="ghost" size="sm" onClick={showMore(s)}>
                    Show more
                  </cf-button>
                )}
              </div>
            )}
            <div style="display:grid;gap:0.5rem">
              <h2 style="margin:0;font-size:1rem">Without a receipt</h2>
              <div style="display:flex;flex-wrap:wrap;gap:0.25rem">
                {categories.map((category) => (
                  <cf-button
                    size="sm"
                    variant="outline"
                    color={s.category === category ? "primary" : "neutral"}
                    aria-pressed={s.category === category}
                    onClick={() => choose(s)({ category })}
                  >
                    {category}
                  </cf-button>
                ))}
              </div>
              <cf-message-input
                aria-label="Item and amount"
                placeholder="Bread 3.40"
                buttonText="Write down"
                oncf-send={(e) =>
                  writeDown(s)({ line: e.message, category: s.category })}
              />
            </div>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
