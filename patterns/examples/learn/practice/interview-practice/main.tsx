/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Practice for a job interview, an oral exam or a talk with the landlord. The
 * page asks one question at a time and keeps each answer. A language model can
 * say what was good and what to try next, and it asks the next question.
 *
 * Practice for level 7. Uses what 04, 18, 26, 32 and 34 show. `questions.ts` has
 * questions that need no model, `rounds.ts` what the model gets and how its
 * reply is read, `actions.ts` the handlers and `parts.tsx` what nobody presses.
 *
 * A reply of the model is stored as text and changes no answer. Not protected:
 * everybody who can open the page can read all answers, and a writer can send a
 * reply that no model wrote. So give the page a space of its own.
 */

import {
  generateText,
  myRole,
  once,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  answer,
  ask,
  choose,
  chooseKind,
  clearStart,
  fromList,
  openTalk,
  removeRound,
  removeTalk,
  setAbout,
  setStarting,
  showMore,
  start,
  type State,
  takeReply,
  writeAbout,
  writeDraft,
} from "./actions.ts";
import {
  Example,
  FirstQuestions,
  Heading,
  Note,
  WhatIsSent,
} from "./parts.tsx";
import { type Kind, kindName, sampleOf, tipFor } from "./questions.ts";
import {
  ago,
  draftOf,
  instructions,
  LONGEST_ANSWER,
  nameOf,
  openQuestion,
  shortName,
  tooLong,
} from "./rounds.ts";
import {
  answerStyle,
  buttonStyle,
  cardStyle,
  fieldStyle,
  headingStyle,
  labelStyle,
  mutedStyle,
  pageStyle,
  questionStyle,
  roundStyle,
  rowStyle,
  sidesStyle,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { time }) => {
  const take = takeReply(s);
  const prompt = s.asked?.sent;
  const reply = generateText({
    system: instructions(),
    prompt,
    key: s.attempt,
  });
  // Stores the reply, also when nobody has the page open.
  const stored = once(
    take,
    reply.result !== undefined || reply.error !== undefined
      ? {
        attempt: s.attempt,
        reply: reply.result ?? "",
        problem: reply.error ?? "",
      }
      : undefined,
    s.attempt,
  );

  const now = time({ hours: 1 });
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  // While somebody starts a new practice, the page shows no other one.
  const talk = s.starting ? undefined : s.open;
  const rounds = s.rounds.filter((round) => round.talk === talk);
  const last = rounds.at(-1);
  const question = openQuestion(talk, rounds, s.asked);
  const tip = talk === undefined ? "" : tipFor(talk.kind, question);
  const draft = talk === undefined ? "" : draftOf(talk, question);
  // An answer that was begun for another question waits, and the card shows no
  // field meanwhile. So it is not stored with the wrong question.
  const waits = talk !== undefined && talk.draft !== "" &&
    talk.draftFor !== question;
  const kinds: Kind[] = ["job", "exam", "landlord", "other"];

  return {
    talk: talk === undefined ? undefined : nameOf(talk),
    talks: s.talks,
    question,
    rounds,
    waiting: s.asked !== undefined,
    prompt,
    attempt: s.attempt,
    stored: stored.pending,
    start: start(s),
    answer: answer(s),
    ask: ask(s),
    fromList: fromList(s),
    removeTalk: removeTalk(s),
    // `once` can only call a verb that the pattern returns.
    take,
    [TITLE]: talk === undefined ? "Interview practice" : nameOf(talk),
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#96500f", dark: "#f0b878" } }}>
        <div style={pageStyle}>
          <Heading
            talk={talk}
            thinking={talk !== undefined && question === ""}
          />

          {canWrite && talk === undefined && (
            <section aria-label="New practice" style={cardStyle}>
              <h2 style={headingStyle}>What do you practice for?</h2>
              <div role="group" aria-label="Kind" style={rowStyle}>
                {kinds.map((kind) => (
                  <cf-button
                    variant={s.kind === kind ? "solid" : "outline"}
                    aria-pressed={s.kind === kind}
                    onClick={() => chooseKind(s)({ kind })}
                  >
                    {kindName(kind)}
                  </cf-button>
                ))}
              </div>
              <form
                role="form"
                aria-label="Start a practice"
                onSubmit={clearStart(s)}
                style="display:grid;gap:0.75rem"
              >
                <label style={labelStyle}>
                  What is it about? You can leave this empty.
                  <input
                    aria-label="What it is about"
                    placeholder={sampleOf(s.kind).about}
                    value={s.about}
                    onInput={writeAbout(s)}
                    style={fieldStyle}
                  />
                </label>
                <div style={rowStyle}>
                  <button
                    type="submit"
                    style={buttonStyle}
                    onClick={() =>
                      start(s)({})}
                  >
                    Start
                  </button>
                  {s.open !== undefined && (
                    <cf-button
                      variant="ghost"
                      onClick={() => setStarting(s)({ starting: false })}
                    >
                      Go back
                    </cf-button>
                  )}
                </div>
              </form>
              <FirstQuestions kind={s.kind} />
            </section>
          )}

          {talk === undefined && <Example kind={s.kind} />}

          {rounds.length > s.shown && (
            <div>
              <cf-button variant="outline" size="sm" onClick={showMore(s)}>
                Show earlier rounds
              </cf-button>
            </div>
          )}
          {rounds.slice(-s.shown).map((round) => (
            <article aria-label={round.question} style={roundStyle}>
              <h2 style={questionStyle(false)}>{round.question}</h2>
              <span style={mutedStyle}>
                {round.nth > 1 ? `Try number ${round.nth}` : "Answered"}{" "}
                {ago(round.time, now)}
              </span>
              <div style={sidesStyle}>
                <p style={answerStyle}>{round.answer}</p>
                <Note round={round} waiting={round === s.asked} />
              </div>
              {canWrite && (
                <div style={rowStyle}>
                  {round.question === question
                    ? (
                      <span style={mutedStyle}>
                        This question is on the card below.
                      </span>
                    )
                    : (
                      <cf-button
                        variant="outline"
                        size="sm"
                        aria-label={`Try again: ${round.question}`}
                        onClick={() =>
                          choose(s)({
                            talk: round.talk,
                            question: round.question,
                          })}
                      >
                        Try again
                      </cf-button>
                    )}
                  {round !== s.asked && (
                    <cf-button
                      variant="ghost"
                      size="sm"
                      aria-label={`Ask the model about: ${round.question}`}
                      onClick={() => ask(s)({ round, attempt: s.attempt })}
                    >
                      {round.sent === ""
                        ? "Ask the model"
                        : "Ask the model again"}
                    </cf-button>
                  )}
                  <details>
                    <summary style={mutedStyle}>More</summary>
                    <cf-button
                      variant="outline"
                      size="sm"
                      aria-label={`Throw away for good: ${round.question}`}
                      onClick={() =>
                        removeRound(s)({ round })}
                    >
                      Throw this round away for good
                    </cf-button>
                  </details>
                </div>
              )}
            </article>
          ))}

          {talk !== undefined && question === "" && (
            <section aria-label="Next question" style={cardStyle}>
              <p role="status" style={mutedStyle}>
                The next question comes with what the model says about your
                answer.
              </p>
              {canWrite && (
                <div style="display:flex;justify-content:flex-end">
                  <cf-button
                    variant="outline"
                    onClick={() => fromList(s)({ talk, instead: "" })}
                  >
                    Do not wait, ask from the list
                  </cf-button>
                </div>
              )}
            </section>
          )}

          {talk !== undefined && question !== "" && (
            <section aria-label="Next question" style={cardStyle}>
              <span style={mutedStyle}>
                {rounds.some((round) =>
                    round.question === question
                  )
                  ? "The question once more"
                  : tip !== ""
                  ? "The next question, from the list"
                  : "The next question, from the model"}
              </span>
              <h2 style={questionStyle(true)}>{question}</h2>
              {tip !== "" && <p style={mutedStyle}>Tip: {tip}</p>}
              {last !== undefined && last.next !== "" &&
                last.next !== question && canWrite && (
                <div style={rowStyle}>
                  <span style={mutedStyle}>
                    The model asks: “{last.next}”
                  </span>
                  <cf-button
                    variant="outline"
                    size="sm"
                    onClick={() => choose(s)({ talk, question: last.next })}
                  >
                    Answer that one
                  </cf-button>
                </div>
              )}
              {canWrite && waits && (
                <div style={rowStyle}>
                  <span role="status" style={mutedStyle}>
                    Your answer to “{talk.draftFor}” is not finished.
                  </span>
                  <cf-button
                    variant="outline"
                    onClick={() => choose(s)({ talk, question: talk.draftFor })}
                  >
                    Go back to it
                  </cf-button>
                  <cf-button
                    variant="ghost"
                    onClick={() => writeDraft(s)({ talk, question, value: "" })}
                  >
                    Throw it away
                  </cf-button>
                </div>
              )}
              {canWrite && !waits && (
                <div style="display:grid;gap:0.75rem">
                  {/* Each practice has a field of its own, so no text moves along. */}
                  {s.talks.filter((one) => one === talk).map((one) => (
                    <cf-textarea
                      aria-label="Your answer"
                      placeholder="Say it aloud first, and then write it down."
                      rows={5}
                      size="lg"
                      value={draft}
                      oncf-input={(e) =>
                        writeDraft(s)({ talk: one, question, value: e.value })}
                    />
                  ))}
                  {draft.length > LONGEST_ANSWER && (
                    <p role="status" style={mutedStyle}>
                      {tooLong(draft.length)}
                    </p>
                  )}
                  <div style={rowStyle}>
                    <cf-button
                      size="lg"
                      color="primary"
                      variant="solid"
                      onClick={() =>
                        answer(s)({ question, ask: true })}
                    >
                      Answer and ask the model
                    </cf-button>
                    <cf-button
                      size="lg"
                      variant="outline"
                      onClick={() => answer(s)({ question, ask: false })}
                    >
                      Only keep my answer
                    </cf-button>
                    <cf-button
                      variant="ghost"
                      onClick={() => fromList(s)({ talk, instead: question })}
                    >
                      Another question
                    </cf-button>
                  </div>
                  <WhatIsSent instructions={instructions()} />
                </div>
              )}
            </section>
          )}

          {canWrite && talk !== undefined && (
            <details>
              <summary>Change this practice, or open another one</summary>
              <div style="display:grid;gap:0.75rem;padding-top:0.75rem">
                <span>What it is about</span>
                <cf-input
                  aria-label="What this practice is about"
                  placeholder={sampleOf(talk.kind).about}
                  value={talk.about}
                  oncf-change={(e) => setAbout(s)({ talk, value: e.value })}
                />
                <div style={rowStyle}>
                  {s.talks.map((one) => (
                    <cf-button
                      size="sm"
                      variant={one === talk ? "solid" : "outline"}
                      aria-pressed={one === talk}
                      onClick={() => openTalk(s)({ talk: one })}
                    >
                      {shortName(one)}
                    </cf-button>
                  ))}
                </div>
                <div style={rowStyle}>
                  <cf-button
                    variant="outline"
                    onClick={() => setStarting(s)({ starting: true })}
                  >
                    Practice something else
                  </cf-button>
                  {rounds.length === 0 && (
                    <cf-button
                      variant="ghost"
                      onClick={() => removeTalk(s)({ talk })}
                    >
                      Remove this empty practice
                    </cf-button>
                  )}
                </div>
              </div>
            </details>
          )}

          <p style={mutedStyle}>
            Everybody who can open this page can read your answers.
          </p>
        </div>
      </cf-theme>
    ),
  };
});
