/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A quiz for a table of friends. Every answer is a number, and the closest one
 * gets a point. The answers stay closed until every player has answered.
 *
 * Practice for level 5. Uses what 04, 21, 22 and 24 show. To install it, give
 * `cf instantiate` the empty list of readers: `--bindings '{"readers":[]}'`.
 *
 * The server keeps an answer from everybody, the owner included, and not only
 * the page. While somebody is still thinking, this is refused to each person:
 *
 *     cf read <address of the quiz>/answers
 *
 * What is not protected:
 *
 * - A player can take back their own answer with `cf undo`. If it was the last
 *   one, this closes the answers that they have seen, and they can answer again.
 * - Everybody can see who has answered and who reads the answers.
 * - An owner can cheat on purpose and make themself a reader with `cf bind`.
 *   The page then warns everybody, until the owner changes it back.
 * - An owner can install a new version of this pattern, and that version can
 *   change the rules and leave out the warning.
 * - The right numbers of the first questions can be read by everybody.
 * - Whoever runs the server can read its files.
 */

import {
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf } from "../../people.ts";
import {
  answer,
  ask,
  draftOf,
  FULL,
  goOnWithout,
  next,
  type State,
  write,
  writeNumber,
  writeQuestion,
} from "./game.ts";
import { numberIn, written } from "./numbers.ts";
import { EVENING, offBy, placeOf, resultOf, TABLE } from "./score.ts";
import {
  card,
  cards,
  column,
  dot,
  goal,
  heading,
  quiet,
  rail,
  stage,
  track,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { viewer }) => {
  const role = myRole();
  const canPlay = role === "owner" || role === "writer";
  const me = s.people.find((p) => p.principal === viewer);

  const question = s.current ?? s.questions.at(0);
  const answered = s.given.includes(viewer);
  const opened = question?.opened === true;
  const left = s.questions.filter((q) => q.opened !== true).length;
  const full = s.stored >= FULL;
  const typed = draftOf(s.draft, s.draftFor, question);
  const draft = numberIn(typed);

  // Only for a reader. The page asks for `answers` nowhere else, because the
  // server refuses the whole page to somebody who may not read them.
  const reads = s.readers.includes(viewer);

  const result = opened && reads ? resultOf(s.answers) : undefined;

  const lockIn = answer(s);
  const goOn = next(s);
  const askHere = ask(s);
  const without = goOnWithout(s);
  return {
    question: question?.text ?? "",
    opened,
    players: s.people.map((p) => ({
      person: p,
      name: nameOf(p),
      answered: s.given.includes(p.principal),
    })),
    questions: s.questions,
    readers: s.readers,
    answers: s.answers,
    join: join(s),
    answer: lockIn,
    next: goOn,
    ask: askHere,
    goOnWithout: without,
    [TITLE]: "Quiz night",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#5b3fa8", dark: "#c3b1ff" } }}>
        <div style="display:grid;gap:1.5rem;width:100%;max-width:42rem;margin:0 auto;padding:1rem;box-sizing:border-box">
          {question !== undefined && (
            <section aria-label="Question" style={stage}>
              <span>
                Question {s.questions.length - left + (opened ? 0 : 1)}
              </span>
              <h1 style="margin:0;font-size:1.75rem;line-height:1.25;overflow-wrap:anywhere">
                {question.text}
              </h1>

              {!opened && me !== undefined && !answered && (
                <div style={column}>
                  {
                    /* Each question has a field of its own. One field for all
                      would keep its text when the others go on, and the next key
                      would store that text for the new question. `oncf-submit`
                      is the Enter key. */
                  }
                  {s.questions.filter((one) => one === question).map((one) => (
                    <cf-input
                      aria-label="Your answer"
                      inputmode="decimal"
                      placeholder="A number"
                      value={typed}
                      oncf-input={(e) =>
                        write(s)({ question: one, value: e.value })}
                      oncf-submit={() =>
                        lockIn({ question: one })}
                    />
                  ))}
                  <p role="status" style="margin:0">
                    {draft === undefined
                      ? "Only numbers count. The closest one gets the point."
                      : `You say ${
                        `${written(draft)} ${question.unit}`.trim()
                      }.`}
                  </p>
                  {s.people.length < 2
                    ? <p style="margin:0">Wait for a second player.</p>
                    : (
                      <div>
                        <cf-button
                          size="lg"
                          color="primary"
                          variant="solid"
                          disabled={draft === undefined}
                          onClick={() => lockIn({ question })}
                        >
                          Lock it in
                        </cf-button>
                      </div>
                    )}
                </div>
              )}
              {!opened && answered && (
                <p role="status" style="margin:0">
                  You said{" "}
                  {isUnavailable(s.mine) ? "something" : written(s.mine)}. It
                  stays closed until everybody has answered.
                </p>
              )}
              {opened && result === undefined && (
                <p role="status" style="margin:0">
                  The players are looking at their answers. Somebody who joins
                  now plays from the next question on.
                </p>
              )}
              {result !== undefined && (
                <p role="status" style="margin:0;font-size:1.25rem">
                  The right number is{" "}
                  <strong>
                    {written(result.truth)} {question.unit}
                  </strong>
                </p>
              )}
            </section>
          )}

          {!opened && s.readers.length > 0 && (
            <p role="alert" aria-label="Opened early" style="margin:0">
              ⚠️ An owner of this space has opened the answers before everybody
              had answered.
            </p>
          )}

          <Join
            why="Every player answers, and the closest number gets the point."
            people={s.people}
            profile={s.profile}
            join={join(s)}
          />
          {!canPlay && <p style={quiet}>You can watch, but not play.</p>}

          {!opened && (
            <section aria-label="Players" style={cards}>
              {s.people.map((person) => {
                const done = s.given.includes(person.principal);
                // Computed before `nameOf()` reads the profile. A component
                // takes no value that depends on a private one.
                const drop = `Go on without ${person.name}`;
                return (
                  <div
                    role="group"
                    aria-label={nameOf(person)}
                    style={card(done)}
                  >
                    <span aria-hidden="true" style="font-size:2rem">
                      {done ? "✉️" : "💭"}
                    </span>
                    <strong style="overflow-wrap:anywhere">
                      {nameOf(person)}
                    </strong>
                    <span>{done ? "Locked in" : "Thinking"}</span>
                    {role === "owner" && !done && s.given.length > 0 && (
                      <cf-button
                        size="sm"
                        variant="ghost"
                        aria-label={drop}
                        onClick={() => without({ person })}
                      >
                        Go on without
                      </cf-button>
                    )}
                  </div>
                );
              })}
            </section>
          )}

          {result !== undefined && question !== undefined && (
            <section aria-label="Answers" style={column}>
              {s.answers.slice(-TABLE).filter((a) =>
                a.question === question
              )
                .map((a) => ({
                  by: a.by,
                  number: a.number,
                  right: a.right === true,
                  off: offBy(a, result.truth),
                }))
                .toSorted((a, b) => a.off - b.off)
                .map((a) => {
                  const person = s.people.find((p) => p.principal === a.by);
                  const name = person === undefined ? "Gone" : nameOf(person);
                  const mark = a.right
                    ? ", asked"
                    : a.off === result.best
                    ? ", closest"
                    : "";
                  return (
                    <div
                      role="group"
                      aria-label={`${name}: ${written(a.number)}${mark}`}
                      style={track}
                    >
                      <span style="min-width:0;overflow-wrap:anywhere">
                        {name}
                        {mark}
                      </span>
                      <strong style="text-align:right;overflow-wrap:anywhere">
                        {written(a.number)}
                      </strong>
                      <div style={rail}>
                        <div style={goal(placeOf(result.truth, result))} />
                        <div style={dot(placeOf(a.number, result))} />
                      </div>
                    </div>
                  );
                })}
            </section>
          )}

          {result !== undefined && (
            <section aria-label="Points" style={column}>
              <h2 style={heading}>Points in the last {EVENING} questions</h2>
              {s.people.map((person) => (
                <div
                  role="group"
                  aria-label={`Points of ${nameOf(person)}`}
                  style="display:flex;justify-content:space-between;gap:1rem"
                >
                  <span style="min-width:0;overflow-wrap:anywhere">
                    {nameOf(person)}
                  </span>
                  <strong>
                    {result.won.filter((by) => by === person.principal).length}
                  </strong>
                </div>
              ))}
            </section>
          )}

          {opened && !full && me !== undefined && question !== undefined &&
            left > 0 && (
            <div>
              <cf-button
                size="lg"
                color="primary"
                variant="solid"
                onClick={() => goOn({ after: question })}
              >
                Next question
              </cf-button>
            </div>
          )}
          {opened && full && (
            <p role="status" style="margin:0">
              This quiz is full. Begin a new one for more questions.
            </p>
          )}
          {opened && !full && me !== undefined && (
            <section aria-label="Your own question" style={column}>
              <h2 style={heading}>
                {left > 0 ? "Or ask one yourself" : "Now ask one yourself"}
              </h2>
              <cf-input
                aria-label="Your question"
                placeholder="How many books are on that shelf?"
                value={s.newQuestion}
                oncf-input={writeQuestion(s)}
              />
              <cf-input
                aria-label="The right number"
                inputmode="decimal"
                placeholder="The right number"
                value={s.newNumber}
                oncf-input={writeNumber(s)}
                oncf-submit={() =>
                  askHere({})}
              />
              <div>
                <cf-button
                  color="primary"
                  variant="outline"
                  onClick={() =>
                    askHere({})}
                >
                  Ask it
                </cf-button>
              </div>
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
