/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Turns a blunt note into a kind letter, and leaves the decision to its writer.
 *
 * New here: `generateText`, which asks a language model, its `key`, which lets
 * the same question be asked again, and a suggestion that stands beside the
 * person's own text and replaces it only on a press.
 */

import {
  type Default,
  generateText,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  type Advice,
  explain,
  instructions,
  type Tone,
  wordsOf,
} from "./words.ts";

/** Each person who opens the page has a letter of their own. */
interface State {
  letter: PerUser<
    Default<
      string,
      "The drums at 11 pm have to stop. That was the third time this week and it is ridiculous. I never sleep before my early shift. Saturday afternoon is fine."
    >
  >;
  tone: PerUser<Default<Tone, "warm">>;

  /**
   * The text and the tone that the model got. They are kept apart from the
   * letter, so that typing asks nothing. Without a text there is no request.
   */
  asked?: PerUser<string>;
  askedTone: PerUser<Default<Tone, "warm">>;

  /** Counts the questions. Each one has a number that was not used before. */
  attempt: PerUser<Default<number, 0>>;

  /** The last suggestion that was taken, and the person's words before it. */
  taken?: PerUser<string>;
  ownWords?: PerUser<string>;
}

const write = handler<{ value: string }, State>(({ value }, s) => {
  s.letter = value;
});

const chooseTone = handler<{ tone: Tone }, State>(({ tone }, s) => {
  s.tone = tone;
});

/**
 * Each question costs money. `attempt` is the last one that the page knew, so
 * the second of two quick presses asks nothing.
 */
const ask = handler<{ attempt: number }, State>(({ attempt }, s) => {
  if (attempt !== s.attempt) return;
  if (s.letter.trim() === "") throw new Error("Write what you want to say.");
  s.asked = s.letter;
  s.askedTone = s.tone;
  s.attempt += 1;
});

const dismiss = handler<void, State>((_, s) => {
  s.asked = undefined;
});

/** Takes the suggestion that the page showed, and keeps the person's words. */
const accept = handler<{ text: string }, State>(({ text }, s) => {
  // A second suggestion replaces the first one, which is not their own.
  if (s.letter !== s.taken) s.ownWords = s.letter;
  s.letter = text;
  s.taken = text;
  s.asked = undefined;
});

const takeBack = handler<void, State>((_, s) => {
  if (s.ownWords === undefined) return;
  s.letter = s.ownWords;
  s.ownWords = undefined;
});

export default pattern((s: PatternState<State>) => {
  const answer = generateText({
    system: instructions(s.askedTone),
    prompt: s.asked,
    key: s.attempt,
  });
  const suggestion = answer.result;

  const tones: Tone[] = ["warm", "formal", "brief"];
  const advice: Advice[] = [
    { phrase: "always", tip: "Name the last time it happened." },
    { phrase: "never", tip: "Say what you miss." },
    { phrase: "have to", tip: "Say what you would like, and why." },
    { phrase: "has to", tip: "Say what you would like, and why." },
    { phrase: "must", tip: "Say what you would like, and why." },
    { phrase: "ridiculous", tip: "Describe it and leave the judgment out." },
    { phrase: "obviously", tip: "Leave it out. The sentence works without." },
    {
      phrase: "third time",
      tip: "One evening is enough. Nobody likes a count.",
    },
    { phrase: "immediately", tip: "Name a day that works for you." },
  ];
  const words = wordsOf(s.letter);
  const phrases = advice
    .filter((each) => words.includes(` ${each.phrase} `))
    .map((each) => each.phrase);

  return {
    letter: s.letter,
    askedTone: s.askedTone,
    attempt: s.attempt,
    waiting: answer.pending,
    problem: answer.error,
    suggestion,
    phrases,
    write: write(s),
    ask: ask(s),
    [TITLE]: "Kind words",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#7a4b8f", dark: "#d3a9e6" } }}>
        <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(18rem, 1fr));align-items:start;gap:2rem;width:100%;max-width:76rem;box-sizing:border-box;margin:0 auto;padding:2rem 1rem">
          <section style="display:grid;gap:1rem">
            <h1 style="margin:0;font-size:1.25rem">What I want to say</h1>
            <cf-textarea
              aria-label="Your note"
              rows={9}
              size="lg"
              value={s.letter}
              oncf-input={write(s)}
            />
            {s.ownWords !== undefined && (
              <cf-button variant="ghost" onClick={takeBack(s)}>
                Put my own words back
              </cf-button>
            )}
            <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem">
              <span>Make it</span>
              {tones.map((tone) => (
                <cf-button
                  variant="outline"
                  color={s.tone === tone ? "primary" : "neutral"}
                  aria-pressed={s.tone === tone}
                  onClick={() => chooseTone(s)({ tone })}
                >
                  {tone}
                </cf-button>
              ))}
            </div>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              <cf-button
                color="primary"
                variant="solid"
                disabled={answer.pending}
                onClick={() =>
                  ask(s)({ attempt: s.attempt })}
              >
                Suggest a kinder letter
              </cf-button>
              <cf-copy-button text={s.letter} variant="outline" size="sm">
                Copy
              </cf-copy-button>
            </div>
            <p style="margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
              Your note goes to the language model of this server when you ask.
            </p>
          </section>

          <section
            aria-label="Suggested letter"
            style="display:flex;flex-direction:column;gap:1rem;min-height:20rem;padding:1.5rem;border:1px solid var(--cf-theme-color-border);box-shadow:0 6px 20px rgba(0, 0, 0, 0.12)"
          >
            <div style="align-self:flex-end;color:var(--cf-theme-color-primary)">
              <svg
                viewBox="0 0 48 56"
                width="48"
                height="56"
                aria-hidden="true"
              >
                <path
                  d="M2 2h44v52H2zM24 41C42 28 36 15 29 16q-4 1-5 5-1-4-5-5C12 15 6 28 24 41z"
                  fill="currentColor"
                />
              </svg>
            </div>
            <cf-theme theme={{ fontFamily: "Georgia, serif" }}>
              {suggestion !== undefined && (
                <p style="margin:0;white-space:pre-wrap;font-size:1.125rem;line-height:1.6">
                  {suggestion}
                </p>
              )}
            </cf-theme>
            {suggestion === undefined && answer.error === undefined && (
              <svg viewBox="0 0 300 92" width="100%" aria-hidden="true">
                <path
                  d="M0 6h90M0 32h290M0 58h270M0 84h180"
                  stroke="currentColor"
                  strokeWidth="6"
                  opacity={answer.pending ? 0.3 : 0.1}
                />
              </svg>
            )}
            {answer.pending
              ? <p role="status" style="margin:0">Writing a letter…</p>
              : answer.error !== undefined
              ? (
                <div style="display:grid;justify-items:start;gap:1rem">
                  <p role="status" style="margin:0">{explain(answer.error)}</p>
                  <cf-button
                    variant="outline"
                    onClick={() => ask(s)({ attempt: s.attempt })}
                  >
                    Try again
                  </cf-button>
                </div>
              )
              : suggestion !== undefined
              ? (
                <div style="display:grid;gap:1.5rem">
                  {s.letter !== s.asked && (
                    <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                      You have changed your note since this was written.
                    </p>
                  )}
                  <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                    <cf-button
                      color="primary"
                      variant="solid"
                      onClick={() => accept(s)({ text: suggestion })}
                    >
                      Use this letter
                    </cf-button>
                    <cf-button
                      variant="outline"
                      onClick={() => ask(s)({ attempt: s.attempt })}
                    >
                      Write another
                    </cf-button>
                    <cf-button variant="ghost" onClick={dismiss(s)}>
                      Keep my note
                    </cf-button>
                  </div>
                </div>
              )
              : (
                <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                  A kinder version of your note appears here. Your note stays as
                  it is until you take the letter.
                </p>
              )}
          </section>

          <section style="display:grid;gap:0.75rem">
            <h2 style="margin:0;font-size:1rem">Words to look at again</h2>
            <ul style="display:grid;gap:0.5rem;margin:0;padding:0">
              {advice.map((each) => (
                words.includes(` ${each.phrase} `) && (
                  <li style="display:block;padding-left:0.75rem;border-left:3px solid var(--cf-theme-color-primary)">
                    <strong>“{each.phrase}”</strong> can sound harsh. {each.tip}
                  </li>
                )
              ))}
            </ul>
            {phrases.length === 0 && (
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                None of the words that often sound harsh are in your note.
              </p>
            )}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
