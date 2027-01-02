/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A bedtime story about the child's own hero. The family and a language model
 * take turns, and the book goes on the next evening.
 *
 * Practice for level 7. Uses what 04, 07, 21, 26 and 32 show. The pages are
 * rows, and nothing that the model does changes them. Its answer is a loose
 * page until somebody has read it and puts it into the book.
 */

import {
  type Default,
  generateText,
  handler,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import { Hero } from "./hero.tsx";
import { Night } from "./night.tsx";
import {
  type Animal,
  type Book,
  explain,
  fits,
  instructions,
  LOOK_BACK,
  LOOK_BACK_PAGES,
  type Page,
  storySoFar,
} from "./story.ts";
import {
  bookStyle,
  looseStyle,
  mutedStyle,
  pageStyle,
  rowStyle,
} from "./styles.ts";

interface State {
  name: Default<string, "Pim">;
  animal: Default<Animal, "hedgehog">;
  trait: Default<string, "small, collects buttons, does not like puddles">;

  book: Book;
  evening: Default<number, 1>;

  /** The story that the model got. Without one there is no request. */
  asked?: string;

  /** Counts the questions. Each one has a number that was not used before. */
  attempt: Default<number, 0>;
}

/** What the model would get if it were asked now. */
function storyNow(s: PatternState<State>): string {
  const pages = s.book.filter((page) => !page.out);
  return storySoFar(
    s.name,
    s.animal,
    s.trait,
    // Only the last ones, since a handler cannot read a book of many evenings.
    pages.slice(-LOOK_BACK_PAGES).map((page) => page.text),
    pages.filter((page) => page.evening === s.evening).length,
  );
}

function askModel(s: PatternState<State>): void {
  s.asked = storyNow(s);
  s.attempt += 1;
}

/**
 * Writes what the family says into the book. This never waits for the model.
 * `ask` is false while an answer is on its way or lies beside the book.
 */
const tell = handler<{ line: string; ask: boolean }, State>(
  ({ line, ask }, s) => {
    const text = line.trim();
    if (text === "") throw new Error("Say what happens next.");
    if (!fits(text)) throw new Error("That is too long for one page.");
    // The second of two quick presses brings the same line again.
    if (s.book.filter((page) => !page.out).at(-1)?.text === text) return;
    s.book.push({ text, teller: "family", evening: s.evening, out: false });
    if (ask) askModel(s);
  },
);

/** `attempt` is the last question that the page knew. A second press is late. */
const goOn = handler<{ attempt: number }, State>(({ attempt }, s) => {
  if (attempt === s.attempt) askModel(s);
});

/** Puts the page that the person has read into the book. */
const keep = handler<{ text: string; attempt: number }, State>(
  ({ text, attempt }, s) => {
    if (s.asked === undefined) return;
    if (attempt !== s.attempt) {
      throw new Error("Somebody has asked for another page. Read that one.");
    }
    if (!fits(text)) throw new Error("This does not fit on a page.");
    s.book.push({
      text: text.trim(),
      teller: "model",
      evening: s.evening,
      out: false,
    });
    s.asked = undefined;
  },
);

const leaveOut = handler<{ attempt: number }, State>(({ attempt }, s) => {
  if (attempt === s.attempt) s.asked = undefined;
});

const setOut = handler<{ page: Page; out: boolean }, State>(
  ({ page, out }) => {
    page.out = out;
  },
);

/** Begins again. The old pages are only taken out, so nothing is lost. */
const startAnew = handler<void, State>((_, s) => {
  for (const page of s.book) page.out = true;
  s.evening = 1;
  s.asked = undefined;
});

/** The event names the evening, so two people who press at once agree. */
const setEvening = handler<{ evening: number }, State>(({ evening }, s) => {
  if (Math.abs(evening - s.evening) !== 1 || evening < 1) return;
  s.evening = evening;
});

export default pattern((s: PatternState<State>) => {
  const answer = generateText({
    system: instructions(),
    prompt: s.asked,
    key: s.attempt,
  });
  const strange = answer.result !== undefined && !fits(answer.result);
  const loose = strange ? undefined : answer.result;
  const problem = strange ? "Strange" : answer.error;

  const told = s.book.filter((page) => !page.out);
  const tonight = told.filter((page) => page.evening === s.evening);
  const earlier = told.filter((page) => page.evening !== s.evening);
  const takenOut = s.book.filter((page) => page.out);
  const last = tonight.at(-1);

  // With nothing on its way and nothing to read, a line also asks the model.
  const ready = !answer.pending && loose === undefined;
  const role = myRole();
  const canTell = role === "owner" || role === "writer";

  const openers = [
    "Then somebody knocked, three times.",
    "Suddenly it smelled of pancakes.",
    `“Wait for me!” called a tiny voice.`,
  ];
  return {
    story: told.map((page) => page.text),
    evening: s.evening,
    waiting: answer.pending,
    problem,
    loose,
    asked: s.asked,
    attempt: s.attempt,
    tell: tell(s),
    goOn: goOn(s),
    keep: keep(s),
    setEvening: setEvening(s),
    [TITLE]: `The story of ${s.name}`,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#4a55a8", dark: "#b7c0ff" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:42rem;margin:0 auto;padding:1rem 1rem 3rem">
          <Night
            animal={s.animal}
            stars={tonight.length}
            asleep={tonight.length === 0 && earlier.length > 0}
          />
          <header style="display:flex;flex-wrap:wrap;align-items:baseline;gap:0.25rem 1rem">
            <h1 style="flex:1 1 14rem;min-width:0;margin:0;font-size:1.75rem;overflow-wrap:anywhere">
              The story of {s.name}
            </h1>
            <span style={mutedStyle}>Evening {s.evening}</span>
          </header>

          {earlier.length > 0 && (
            <details>
              <summary>Read the earlier evenings</summary>
              <div style={bookStyle}>
                {earlier.map((page) => (
                  <p style={pageStyle(page.teller)}>{page.text}</p>
                ))}
              </div>
            </details>
          )}

          <section aria-label="Tonight" style={bookStyle}>
            {tonight.length === 0 && (
              <p style={mutedStyle}>
                {earlier.length === 0
                  ? "The book is empty. How does the story begin?"
                  : `${s.name} is still asleep. What happens this evening?`}
              </p>
            )}
            {tonight.map((page) => (
              <p style={pageStyle(page.teller)}>{page.text}</p>
            ))}
          </section>

          <section aria-label="The next page" style={looseStyle(!ready)}>
            {answer.pending && (
              <p role="status" style="margin:0">The model is writing a page…</p>
            )}
            {loose !== undefined && (
              <div style="display:grid;gap:1rem">
                <strong role="status">Read this page before it counts</strong>
                <p style={pageStyle("model")}>{loose}</p>
                {s.asked !== storyNow(s) && (
                  <p style={mutedStyle}>
                    The story has changed since the model wrote this.
                  </p>
                )}
                {canTell && (
                  <div style={rowStyle}>
                    <cf-button
                      color="primary"
                      variant="solid"
                      onClick={() =>
                        keep(s)({ text: loose, attempt: s.attempt })}
                    >
                      Put it in the book
                    </cf-button>
                    <cf-button
                      variant="outline"
                      onClick={() => goOn(s)({ attempt: s.attempt })}
                    >
                      Ask for another
                    </cf-button>
                    <cf-button
                      variant="ghost"
                      onClick={() => leaveOut(s)({ attempt: s.attempt })}
                    >
                      Leave it out
                    </cf-button>
                  </div>
                )}
              </div>
            )}
            {problem !== undefined && (
              <p role="status" style="margin:0">
                {explain(problem)} The book is as it was.
              </p>
            )}
            {ready && canTell && (
              <div style={rowStyle}>
                {/* Without aria-label a screen reader keeps the first text. */}
                <cf-button
                  color="primary"
                  variant="solid"
                  aria-label={problem !== undefined
                    ? "Try again"
                    : "Let the model go on"}
                  onClick={() => goOn(s)({ attempt: s.attempt })}
                >
                  {problem !== undefined ? "Try again" : "Let the model go on"}
                </cf-button>
              </div>
            )}
          </section>

          {canTell && (
            <section style="display:grid;gap:0.75rem">
              <h2 style="margin:0;font-size:1.125rem">
                Or you say what happens
              </h2>
              <div style={rowStyle}>
                {openers.map((line) => (
                  <cf-button
                    variant="outline"
                    size="sm"
                    disabled={!ready ||
                      tonight.some((page) => page.text === line)}
                    onClick={() =>
                      tell(s)({ line, ask: ready })}
                  >
                    {line}
                  </cf-button>
                ))}
              </div>
              <cf-message-input
                aria-label="What happens next"
                placeholder={`And then ${s.name}…`}
                buttonText="Tell"
                oncf-send={(e) => tell(s)({ line: e.message, ask: ready })}
              />
              <p style={mutedStyle}>
                Your line goes into the book at once. If no page of the model is
                on its way or waits to be read, the model of this server then
                writes the next one. It gets the hero, at most the last{" "}
                {LOOK_BACK}{" "}
                characters of the story, and late in the evening the wish for a
                quiet end.
              </p>
            </section>
          )}

          {canTell && (
            <div style={rowStyle}>
              {last !== undefined && (
                <cf-button
                  variant="outline"
                  onClick={() => setEvening(s)({ evening: s.evening + 1 })}
                >
                  Good night, until tomorrow
                </cf-button>
              )}
              {last === undefined && s.evening > 1 && (
                // On the right, where a second quick press on "Good night" does
                // not hit it.
                <cf-button
                  variant="outline"
                  style="margin-left:auto"
                  onClick={() => setEvening(s)({ evening: s.evening - 1 })}
                >
                  Not asleep yet, go back
                </cf-button>
              )}
              {last !== undefined && (
                <cf-button
                  variant="ghost"
                  onClick={() => setOut(s)({ page: last, out: true })}
                >
                  Take out the last page
                </cf-button>
              )}
            </div>
          )}

          {canTell && (
            <details>
              <summary>Change the hero</summary>
              <Hero name={s.name} animal={s.animal} trait={s.trait} />
              {told.length > 0 && (
                <div style={rowStyle}>
                  <cf-button
                    variant="outline"
                    onClick={startAnew(s)}
                  >
                    Start an empty book
                  </cf-button>
                  <span style={mutedStyle}>
                    The pages of this one are kept below.
                  </span>
                </div>
              )}
            </details>
          )}

          {canTell && takenOut.length > 0 && (
            <details>
              <summary>Pages that were taken out</summary>
              {takenOut.map((page) => (
                <div style="display:grid;gap:0.5rem;justify-items:start;padding:0.75rem 0">
                  <p style={pageStyle(page.teller)}>{page.text}</p>
                  <cf-button
                    size="sm"
                    variant="outline"
                    aria-label={`Put back: ${page.text}`}
                    onClick={() => setOut(s)({ page, out: false })}
                  >
                    Put back
                  </cf-button>
                </div>
              ))}
            </details>
          )}
        </div>
      </cf-theme>
    ),
  };
});
