/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Pages to read later, each with a short summary by a language model.
 *
 * Practice for level 7. Uses what 04, 06, 08, 21, 26, 32, 33 and 34 show. The text
 * of a page comes from a stranger. `pages.ts` says how it is kept from acting
 * as anything but text, and the page shows what the model gets and what not.
 */

import {
  type Default,
  generateText,
  handler,
  myRole,
  once,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import { PageText } from "./page-text.tsx";
import {
  cut,
  explain,
  GIVEN,
  hostOf,
  instructions,
  LONGEST,
  type Page,
  pageFrom,
  sameText,
  summaryOf,
} from "./pages.ts";
import { BREAD, UMBRELLAS } from "./samples.ts";
import {
  articleStyle,
  buttonStyle,
  deckStyle,
  headlineStyle,
  mutedStyle,
  paperStyle,
  quoteStyle,
  rowStyle,
} from "./styles.ts";

interface State {
  pages: Default<Page[], []>;

  /** The page whose text this tab shows. */
  open: PerSession<Page | undefined>;

  /** The page that this tab asks about before it throws it away. */
  leaving: PerSession<Page | undefined>;

  // What this tab has entered for the next page.
  title: PerSession<Default<string, "">>;
  text: PerSession<Default<string, "">>;

  /** Whether this tab entered a longer text than a page can have. */
  long: PerSession<Default<boolean, false>>;
}

/**
 * The form sends only `ask`, and the handler takes the title and the text from
 * `s`. What the page shows can lack the last letter if somebody presses right
 * after typing it.
 */
const add = handler<
  { title?: string; text?: string; ask: boolean },
  State
>((e, s) => {
  const title = e.title ?? s.title;
  const text = e.text ?? s.text;
  // The second of two quick presses finds the form empty,
  if (text === "" && title === "") return;
  const row = pageFrom({ title, text, ask: e.ask });
  // or brings the same page again.
  if (sameText(s.pages.at(-1), row)) return;
  s.pages.push(row);
});

/**
 * Empties the form after a press on one of its buttons. This is not a part of
 * `add`, which runs on the server. Its answer would come so late that it meets
 * what the person types next. This handler only changes what belongs to the
 * tab, so it runs in the browser at once.
 */
const clearForm = handler<void, State>((_, s) => {
  // `add` refuses a page without a text, and then the title stays.
  if (s.text.trim() === "") return;
  s.title = "";
  s.text = "";
  s.long = false;
});

const enterTitle = handler<{ value: string }, State>(({ value }, s) => {
  s.title = value.slice(0, 200);
});

/** Keeps the beginning of a long text. The page says so below the field. */
const enterText = handler<{ value: string }, State>(({ value }, s) => {
  s.text = cut(value, LONGEST);
  s.long = value.length > LONGEST;
});

/** `attempt` is the last question that the page knew. A second press is late. */
const ask = handler<{ page: Page; attempt: number }, State>(
  ({ page, attempt }) => {
    if (attempt !== page.attempt) return;
    page.attempt += 1;
    page.waiting = true;
    page.problem = "";
  },
);

/**
 * No button sends this event. `once` does, when there is an answer. A writer can
 * also send it with a program, so a reader trusts the writers of this space for
 * "Written by the model".
 */
const takeAnswer = handler<
  { page: Page; attempt: number; answer: string; problem: string },
  State
>(({ page, attempt, answer, problem }) => {
  if (!page.waiting || attempt !== page.attempt) return;
  const summary = summaryOf(answer);
  page.waiting = false;
  // An earlier summary stays when a later question fails.
  if (summary !== "") page.summary = summary;
  else page.problem = problem === "" ? "Empty" : problem;
});

const show = handler<{ page?: Page }, State>(({ page }, s) => {
  s.open = page;
});

/**
 * Stores an address as somebody types it. A link opens only if the text field
 * itself sends the address. One that waits in the form for a button, or that a
 * program passes, stays a plain text.
 */
const setAddress = handler<{ page: Page; address: string }, State>(
  ({ page, address }) => {
    const typed = address.trim();
    if (typed !== "" && hostOf(typed) === "") {
      throw new Error(
        "Copy the whole address, such as https://example.org/page.",
      );
    }
    page.address = typed;
  },
);

const setRead = handler<{ page: Page; read: boolean }, State>((e) => {
  e.page.read = e.read;
});

/** Asks first. Without a page it stops asking. */
const askToThrow = handler<{ page?: Page }, State>(({ page }, s) => {
  s.leaving = page;
});

const throwAway = handler<{ page: Page }, State>(({ page }, s) => {
  s.pages.remove(page);
});

function canWrite(role: "sender" | "reader" | "writer" | "owner"): boolean {
  return role === "owner" || role === "writer";
}

export default pattern((s: PatternState<State>) => {
  const take = takeAnswer(s);

  // Nothing else is computed here. The compiler takes the request for each row
  // below only if no other constant stands in front of it.
  return {
    pages: s.pages,
    // One question for each page that waits for an answer, and what is sent.
    questions: s.pages.map((page) => {
      const prompt = page.waiting ? page.given : undefined;
      const answer = generateText({
        system: instructions(),
        prompt,
        key: { of: page, attempt: page.attempt },
      });
      const event = answer.result !== undefined || answer.error !== undefined
        ? {
          page,
          attempt: page.attempt,
          answer: answer.result ?? "",
          problem: answer.error ?? "",
        }
        : undefined;
      return { prompt, pending: once(take, event, page.attempt).pending };
    }),
    add: add(s),
    ask: ask(s),
    setAddress: setAddress(s),
    // `once` can only call a verb that the pattern returns.
    take,
    [TITLE]: "Reading digest",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8c1d18", dark: "#f2a7a0" } }}>
        <div style={paperStyle}>
          <header style="display:grid;justify-items:center;gap:0.25rem;padding-bottom:0.75rem;border-bottom:4px double var(--cf-theme-color-text);text-align:center">
            <h1 style="margin:0;font-family:Georgia, serif;font-size:2.5rem;line-height:1.1">
              The Digest
            </h1>
            <span style={mutedStyle}>
              {s.pages.filter((page) =>
                !page.read
              ).length} to read, {s.pages.filter((page) => page.read).length}
              {" "}
              read
            </span>
          </header>

          {s.pages.length === 0 && (
            <section aria-label="Samples" style="display:grid;gap:1rem">
              <p style={mutedStyle}>
                Nothing to read yet. Paste a page below, or begin with one of
                these. The second one tries to give orders to the model.
              </p>
              <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(16rem, 1fr));gap:1.5rem">
                {[
                  { title: "Why bread goes stale", text: BREAD },
                  { title: "We tested nine umbrellas", text: UMBRELLAS },
                ].map((sample) => (
                  <article style={articleStyle(false)}>
                    <h2 style={headlineStyle}>{sample.title}</h2>
                    <p style={quoteStyle}>{sample.text}</p>
                    {canWrite(myRole()) && (
                      <div style={rowStyle}>
                        <cf-button
                          variant="outline"
                          aria-label={`Add and summarize “${sample.title}”`}
                          onClick={() =>
                            add(s)({
                              title: sample.title,
                              text: sample.text,
                              ask: true,
                            })}
                        >
                          Add and summarize
                        </cf-button>
                      </div>
                    )}
                  </article>
                ))}
              </div>
            </section>
          )}

          <section
            aria-label="To read"
            style="display:grid;grid-template-columns:repeat(auto-fill, minmax(16rem, 1fr));gap:1.5rem"
          >
            {s.pages.filter((page) => !page.read).map((page) => (
              <article style={articleStyle(page === s.open)}>
                <h2 style={headlineStyle}>{page.title}</h2>
                {page.address !== "" && (
                  <a
                    href={page.address}
                    style="color:var(--cf-theme-color-primary);overflow-wrap:anywhere"
                  >
                    {hostOf(page.address)}
                  </a>
                )}
                {page.summary !== "" && (
                  <div>
                    <p style={deckStyle}>{page.summary}</p>
                    <small style={mutedStyle}>
                      Written by the model. It can be wrong, and it can repeat
                      what the page wants you to believe.
                    </small>
                  </div>
                )}
                {page.waiting && (
                  <p role="status" style={mutedStyle}>
                    The model is reading the beginning…
                  </p>
                )}
                {page.problem !== "" && (
                  <p role="status" style={mutedStyle}>
                    {explain(page.problem)}
                  </p>
                )}
                {page === s.open && canWrite(myRole()) && (
                  <cf-input
                    aria-label={`Address of “${page.title}”`}
                    placeholder="Where is it from? https://…"
                    value={page.address}
                    oncf-change={(e) =>
                      setAddress(s)({ page, address: e.value })}
                  />
                )}
                {page === s.open && (
                  <PageText
                    given={page.given}
                    rest={page.rest}
                  />
                )}
                <div style={rowStyle}>
                  <cf-button
                    variant="outline"
                    size="sm"
                    aria-label={page === s.open
                      ? `Close “${page.title}”`
                      : `Read “${page.title}”`}
                    onClick={() =>
                      show(s)({ page: page === s.open ? undefined : page })}
                  >
                    {page === s.open ? "Close" : "Read"}
                  </cf-button>
                  {canWrite(myRole()) && !page.waiting && (
                    <cf-button
                      variant="ghost"
                      size="sm"
                      aria-label={`Ask for a summary of “${page.title}”`}
                      onClick={() => ask(s)({ page, attempt: page.attempt })}
                    >
                      {page.attempt === 0 ? "Summarize" : "Summarize again"}
                    </cf-button>
                  )}
                  {canWrite(myRole()) && (
                    <cf-button
                      variant="ghost"
                      size="sm"
                      aria-label={`Done with “${page.title}”`}
                      onClick={() => setRead(s)({ page, read: true })}
                    >
                      Done
                    </cf-button>
                  )}
                </div>
              </article>
            ))}
          </section>

          {canWrite(myRole()) && (
            <section
              aria-label="Save a page"
              style="display:grid;gap:0.75rem;padding-top:1rem;border-top:1px solid var(--cf-theme-color-text)"
            >
              <h2 style={headlineStyle}>Save a page</h2>
              <form
                role="form"
                aria-label="Next page"
                onSubmit={clearForm(s)}
                style="display:grid;gap:0.75rem"
              >
                <cf-input
                  aria-label="Title"
                  placeholder="Title, or the first line of the text"
                  value={s.title}
                  oncf-input={enterTitle(s)}
                />
                <cf-textarea
                  aria-label="Text of the page"
                  placeholder="Copy the text of the page and paste it here"
                  rows={6}
                  value={s.text}
                  oncf-input={enterText(s)}
                />
                {s.long && (
                  <p role="status" style={mutedStyle}>
                    This is too long. Only the first {s.text.length}{" "}
                    characters are kept.
                  </p>
                )}
                <div style={rowStyle}>
                  <button
                    type="submit"
                    style={buttonStyle(true)}
                    onClick={() => add(s)({ ask: true })}
                  >
                    Save and summarize
                  </button>
                  <button
                    type="submit"
                    style={buttonStyle(false)}
                    onClick={() => add(s)({ ask: false })}
                  >
                    Only save
                  </button>
                </div>
              </form>
              <p style={mutedStyle}>
                For a summary, the model of this server gets at most the first
                {" "}
                {GIVEN}{" "}
                characters of the text, and the words below. It does not get the
                title, the address or your other pages. It can only answer with
                text, and nothing here does what that text says.
              </p>
              <details>
                <summary>What the model is told</summary>
                <p style={quoteStyle}>{instructions()}</p>
              </details>
            </section>
          )}

          {s.pages.some((page) => page.read) && (
            <details>
              <summary>Read already</summary>
              {s.pages.filter((page) => page.read).map((page) => (
                <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.25rem 0.75rem;padding:0.5rem 0;border-bottom:1px solid var(--cf-theme-color-border)">
                  <span style="flex:1 1 12rem;min-width:0;overflow-wrap:anywhere">
                    {page.title}
                  </span>
                  {canWrite(myRole()) && (page === s.leaving
                    ? (
                      // "Keep it" stands where the first press was, so that a
                      // second quick press throws nothing away.
                      <div style={rowStyle}>
                        <cf-button
                          variant="ghost"
                          size="sm"
                          aria-label={`Throw “${page.title}” away for good`}
                          onClick={() => throwAway(s)({ page })}
                        >
                          Yes, throw it away
                        </cf-button>
                        <cf-button
                          variant="outline"
                          size="sm"
                          aria-label={`Keep “${page.title}”`}
                          onClick={() => askToThrow(s)({})}
                        >
                          Keep it
                        </cf-button>
                      </div>
                    )
                    : (
                      <div style={rowStyle}>
                        <cf-button
                          variant="ghost"
                          size="sm"
                          aria-label={`Read “${page.title}” again`}
                          onClick={() => setRead(s)({ page, read: false })}
                        >
                          Read again
                        </cf-button>
                        <cf-button
                          variant="ghost"
                          color="neutral"
                          size="sm"
                          aria-label={`Throw “${page.title}” away`}
                          onClick={() => askToThrow(s)({ page })}
                        >
                          Throw away
                        </cf-button>
                      </div>
                    ))}
                </div>
              ))}
            </details>
          )}
        </div>
      </cf-theme>
    ),
  };
});
