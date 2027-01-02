/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A word of five letters for each day, and six tries to find it. Each person
 * has their own tries. The words stand in `words.ts`, so anybody who wants to
 * cheat can.
 *
 * Practice for level 4. Uses what 05, 09, 12, 13, 16 and 18 show. `marks.ts`
 * compares a guess with the word.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { absentOf, marksOf, placesOf, spoken, strayOf } from "./marks.ts";
import {
  bigStyle,
  groundStyle,
  keyStyle,
  letterStyle,
  mutedStyle,
  stepStyle,
} from "./styles.ts";
import { wordOf } from "./words.ts";

const TRIES = 6;

/** The meaning of the word is shown after this many tries. */
const TRIES_BEFORE_HINT = 4;

interface Try {
  /** The day in UTC, counted from January 1, 1970. */
  day: number;

  guess: string;
  right: boolean;
}

interface State {
  /** The tries of all days, because the streak needs the earlier ones. */
  tries: PerUser<Default<Try[], []>>;
}

/**
 * `day` is the day of the puzzle on the page. At midnight the word changes, and
 * a guess for the old word must not count as a try for the new one.
 */
const guess = handler<{ text: string; day: number }, State>((e, s, ctx) => {
  const word = e.text.trim().toUpperCase();
  if (!/^[A-Z]{5}$/.test(word)) {
    throw new Error("Write one word with five letters from A to Z.");
  }
  if (e.day !== ctx.utcDay) throw new Error("A new word has begun.");
  const today = s.tries.filter((one) => one.day === e.day);
  // The second of two quick presses sends the same word again.
  if (today.at(-1)?.guess === word) return;
  if (today.some((one) => one.guess === word)) {
    throw new Error("You have tried this word already.");
  }
  if (today.length >= TRIES || today.some((one) => one.right)) {
    throw new Error("This puzzle is over. The next word comes tomorrow.");
  }
  s.tries.push({
    day: e.day,
    guess: word,
    right: word === wordOf(e.day).word,
  });
});

/**
 * The days in a row with a word found, from the days in the order of playing.
 * Yesterday is enough until the word of today is found.
 */
function streakOf(solved: readonly number[], today: number): number {
  let next = solved.at(-1) === today ? today : today - 1;
  let streak = 0;
  for (const day of solved.toReversed()) {
    if (day !== next) break;
    streak++;
    next--;
  }
  return streak;
}

export default pattern((s: PatternState<State>, { time, utcDay }) => {
  const { word, meaning } = wordOf(utcDay);
  const guesses = s.tries.filter((one) => one.day === utcDay)
    .map((one) => one.guess);
  const solved = s.tries.filter((one) => one.right).map((one) => one.day);
  const found = guesses.includes(word);
  const over = found || guesses.length >= TRIES;
  const streak = streakOf(solved, utcDay);
  const hours = Math.ceil(24 - (time({ hours: 1 }) % 86400) / 3600);
  return {
    guesses,
    marks: guesses.map((one) => spoken(one, word)),
    places: placesOf(guesses, word),
    stray: strayOf(guesses, word),
    absent: absentOf(guesses, word),
    hint: guesses.length >= TRIES_BEFORE_HINT ? meaning : undefined,
    answer: over ? word : undefined,
    streak,
    guess: guess(s),
    [TITLE]: "Word of the day",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a2f6b", dark: "#efa3d2" } }}>
        <div style="display:flex;flex-wrap:wrap;gap:2rem 4rem;box-sizing:border-box;width:100%;max-width:56rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <section
            aria-label="Tries"
            style="flex:0 1 21.5rem;min-width:0;display:flex;flex-direction:column"
          >
            <h1 style="margin:0 0 0.25rem;font-size:1.5rem">
              Word of the day
            </h1>
            <p style={`${mutedStyle};padding-bottom:0.75rem`}>
              Five letters, and six steps down to it. Any five letters count as
              a try.
            </p>
            {[0, 1, 2, 3, 4, 5].map((step) => (
              <div
                role="group"
                aria-label={guesses[step] === undefined
                  ? `Try ${step + 1}, empty`
                  : `Try ${step + 1}: ${spoken(guesses[step] ?? "", word)}`}
                style="display:flex"
              >
                <div style={groundStyle(step)} />
                <div style={stepStyle(!over && step === guesses.length)}>
                  {[0, 1, 2, 3, 4].map((place) => (
                    <span
                      aria-hidden="true"
                      style={letterStyle(
                        marksOf(guesses[step] ?? "", word)[place],
                      )}
                    >
                      {(guesses[step] ?? "•••••")[place]}
                    </span>
                  ))}
                </div>
              </div>
            ))}
            {!over && (
              <div style="margin:1.25rem 0 0">
                <cf-message-input
                  aria-label="Your guess"
                  placeholder="Five letters"
                  buttonText="Try it"
                  oncf-send={(e) => guess(s)({ text: e.message, day: utcDay })}
                />
              </div>
            )}
          </section>
          <section
            aria-label="What you know"
            style="flex:1 1 16rem;min-width:0;display:flex;flex-direction:column;gap:1.25rem"
          >
            <div role="status">
              {over
                ? (
                  <div>
                    <p style="margin:0">
                      {found
                        ? `Found with try ${guesses.length} of ${TRIES}`
                        : "Not found this time. The word is"}
                    </p>
                    <p style={bigStyle}>{word}</p>
                    <p style="margin:0;font-size:1.125rem">{meaning}</p>
                  </div>
                )
                : (
                  <div>
                    <p style="margin:0">So far you know</p>
                    <p style={bigStyle}>{placesOf(guesses, word)}</p>
                    {guesses.length >= TRIES_BEFORE_HINT
                      ? <p style="margin:0;font-size:1.125rem">{meaning}</p>
                      : (
                        <p style={mutedStyle}>
                          After {TRIES_BEFORE_HINT}{" "}
                          tries, the meaning of the word appears here.
                        </p>
                      )}
                  </div>
                )}
            </div>
            <div style="display:grid;grid-template-columns:2.25rem minmax(0, 1fr);align-items:center;gap:0.5rem 0.75rem">
              <span aria-hidden="true" style={keyStyle("in place")}>A</span>
              <span>In the right place</span>
              <span aria-hidden="true" style={keyStyle("elsewhere")}>A</span>
              <span>
                In another place <strong>{strayOf(guesses, word)}</strong>
              </span>
              <span aria-hidden="true" style={keyStyle("absent")}>A</span>
              <span>
                Not in the word <strong>{absentOf(guesses, word)}</strong>
              </span>
            </div>
            <p style={mutedStyle}>
              {streak === 0
                ? "Find the word to begin a streak."
                : streak === 1
                ? "Found on 1 day."
                : `Found on ${streak} days in a row.`} The next word comes in
              {" "}
              {hours === 1 ? "1 hour" : `${hours} hours`}, at midnight UTC.
            </p>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
