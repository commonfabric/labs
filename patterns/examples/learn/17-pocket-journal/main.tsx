/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A journal with one open page for a few lines a day, and a search that finds
 * them again.
 *
 * New here: `Text`, which an editor saves as somebody types, `searchText`, and
 * showing the words that a search found.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  searchText,
  type Text,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { dayFrom, dayOfMonth, month, weekday } from "./dates.ts";
import { highlight } from "./highlight.ts";
import type { Starters } from "./starters.ts";

interface Entry {
  /**
   * The day, such as "2026-12-24". Starting rows cannot hold a
   * `Temporal.PlainDate`, and days that are written like this sort correctly.
   */
  day: string;

  text: string;
}

interface State {
  entries: Default<Entry[], Starters>;

  /**
   * The page that is being written. The editor saves every change of a `Text`,
   * and two tabs or two people can write in it at the same time.
   */
  page: Default<Text, "">;

  /**
   * The day that the page is for, or "" for today. Today is the day in UTC, so an
   * evening in America counts as tomorrow. The date field corrects that.
   */
  pageDay: Default<string, "">;

  /** What the search field holds, and the part of it that is searched for. */
  query: PerSession<Default<string, "">>;
  words: PerSession<Default<string, "">>;
}

/**
 * How many of the entries that a search found the page shows. Marking the words
 * takes much work, and a common word is in hundreds of entries after two years.
 * Without a limit, such a search would need more work than a page may do.
 */
const MOST = 20;

/** Moves the open page into the journal. A day has only one entry. */
const closePage = handler<void, State>((_, s, ctx) => {
  const text = s.page.trim();
  if (text === "") throw new Error("The page is still empty.");
  const day = s.pageDay === "" ? dayFrom(ctx.utcDay) : s.pageDay;
  const entry = s.entries.find((one) => one.day === day);
  if (entry === undefined) {
    s.entries.push({ day, text });
  } else {
    entry.text = `${entry.text}\n\n${text}`;
  }
  s.page = "";
  s.pageDay = "";
});

/** Writes about another day, such as yesterday. */
const setDay = handler<{ day: string }, State>(({ day }, s) => {
  // While somebody types, a date field sends "" whenever the day does not exist
  // yet. Storing that would empty the field under their hands.
  if (day === "") return;
  // `from` refuses a text that is no day, such as "2027-02-30".
  const date = Temporal.PlainDate.from(day);
  // A date field also sends the year 202 while somebody types 2026.
  if (date.year >= 1000) s.pageDay = date.toString();
});

/** Takes an entry out of the journal and puts its text on the open page. */
const openAgain = handler<{ entry: Entry }, State>(({ entry }, s) => {
  if (s.page.trim() !== "") throw new Error("Close the open page first.");
  s.page = entry.text;
  s.pageDay = entry.day;
  s.entries.remove(entry);
});

/** Adds to the open page without an editor, for example from a program. */
const write = handler<{ text: string }, State>(({ text }, s) => {
  // A change replaces a range. An empty range at the end only adds.
  const end = s.page.length;
  s.page.applyChanges([{ from: end, to: end, insert: text }]);
});

/**
 * What to search for. Nearly every word of a journal begins with one of a few
 * letters. So somebody who types the first letters of "garden" would ask for more
 * work than a page may do. One or two letters from A to Z search for nothing yet.
 * In Chinese and Japanese, a word can be that short.
 */
function searchable(query: string): string {
  const words = query.trim();
  return /^[a-z]{1,2}$/i.test(words) ? "" : words;
}

/** What the page says about a search, for the number of entries that it found. */
function countText(found: number): string {
  if (found === 0) return "No page has these words.";
  if (found === 1) return "1 page";
  if (found < MOST) return `${found} pages`;
  return `The ${MOST} pages that fit best`;
}

const search = handler<{ query: string }, State>(({ query }, s) => {
  s.query = query;
  s.words = searchable(query);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = s.pageDay === "" ? dayFrom(utcDay) : s.pageDay;
  // With `prefix`, the last word can be unfinished: "gard" finds "gardener".
  // The best hits come first.
  const hits = searchText(s.entries, s.words, {
    fields: (entry) => [entry.text],
    prefix: true,
  }).slice(0, MOST);
  return {
    page: s.page.slice(0),
    entries: s.entries.map((entry) => ({ day: entry.day, text: entry.text })),
    found: hits.map((hit) => highlight(hit.row.text, hit.spans)),
    write: write(s),
    setDay: setDay(s),
    closePage: closePage(s),
    search: search(s),
    [TITLE]: "Pocket journal",
    [UI]: (
      <cf-theme
        theme={{
          accentColor: { light: "#3b5b8c", dark: "#a9c4ee" },
          fontFamily: "Iowan Old Style, Palatino, Georgia, serif",
        }}
      >
        <main style="box-sizing:border-box;display:flex;flex-wrap:wrap;align-items:flex-start;gap:2rem 3rem;width:100%;max-width:68rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <section
            aria-label="Open page"
            style="box-sizing:border-box;flex:1 1 20rem;min-width:0;padding:1.25rem;background-color:var(--cf-theme-color-primary-subtle);border-radius:var(--cf-theme-border-radius)"
          >
            <h1 style="margin:0 0 0.75rem;font-size:1.5rem">
              {weekday(today)}, {dayOfMonth(today)} {month(today)}
            </h1>
            {/* The editor is white in both schemes, so it needs dark ink. */}
            <cf-theme theme={{ colorScheme: "light" }}>
              <div style="color:var(--cf-theme-color-text)">
                <cf-code-editor
                  aria-label="Open page"
                  placeholder="What do you want to remember?"
                  language="text/markdown"
                  wordWrap
                  $value={s.page}
                />
              </div>
            </cf-theme>
            <div style="display:flex;flex-wrap:wrap;gap:0.75rem;align-items:center;justify-content:space-between;margin:0.75rem 0 0">
              <cf-input
                type="date"
                aria-label="Day of the page"
                value={today}
                oncf-change={(e) => setDay(s)({ day: e.value })}
              />
              <cf-button
                color="primary"
                variant="solid"
                disabled={s.page.trim() === ""}
                onClick={closePage(s)}
              >
                Close the page
              </cf-button>
            </div>
          </section>
          <section aria-label="Journal" style="flex:1 1 20rem;min-width:0">
            <div style="margin:0 0 1rem">
              <cf-input
                type="search"
                aria-label="Search the journal"
                placeholder="Search the journal"
                value={s.query}
                oncf-input={(e) => search(s)({ query: e.value })}
              />
            </div>
            {s.words === ""
              ? (
                <div>
                  {s.entries.toSorted((a, b) => a.day < b.day ? 1 : -1).map((
                    entry,
                  ) => (
                    <article style="display:flex;gap:1.25rem;padding:1.25rem 0;border-top:1px solid var(--cf-theme-color-border)">
                      <header style="flex:0 0 4.5rem;color:var(--cf-theme-color-text-muted);font-size:0.875rem;line-height:1.4">
                        <div style="font-size:2rem;line-height:1;color:var(--cf-theme-color-primary)">
                          {dayOfMonth(entry.day)}
                        </div>
                        <div>{month(entry.day)}</div>
                        <div>{weekday(entry.day)}</div>
                      </header>
                      <div style="flex:1 1 0;min-width:0">
                        <cf-markdown content={entry.text} />
                        <cf-button
                          variant="ghost"
                          aria-label={`Write more on ${entry.day}`}
                          onClick={() => openAgain(s)({ entry })}
                        >
                          Write more
                        </cf-button>
                      </div>
                    </article>
                  ))}
                </div>
              )
              : (
                <div>
                  <p role="status" style="margin:0 0 1rem">
                    {countText(hits.length)}
                  </p>
                  {hits.map((hit) => (
                    <article style="padding:1rem 0;border-top:1px solid var(--cf-theme-color-border)">
                      <h2 style="margin:0 0 0.25rem;font-size:1rem;color:var(--cf-theme-color-primary)">
                        {weekday(hit.row.day)}, {dayOfMonth(hit.row.day)}{" "}
                        {month(hit.row.day)}
                      </h2>
                      <cf-markdown
                        content={highlight(hit.row.text, hit.spans)}
                      />
                    </article>
                  ))}
                </div>
              )}
          </section>
        </main>
      </cf-theme>
    ),
  };
});
