/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A circle of friends asks "Do you know anyone who …?". Each question is
 * compared with the viewer's own notebook, while the page is drawn for that
 * viewer. Nothing on the page tells the others that somebody has a suggestion.
 */

import {
  isUnavailable,
  pattern,
  type PatternState,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { ago } from "./calendar.ts";
import {
  ask,
  choose,
  introduce,
  keep,
  setHints,
  setLine,
  setText,
  setWhy,
  type State,
  takeBack,
  takeDown,
  thank,
} from "./circle.ts";
import { Sketch, SmallSketch } from "./drawings.tsx";
import { score } from "./match.ts";
import {
  INK_BUTTON,
  SANS,
  SHARED_FIELD,
  SOLID_BUTTON,
  STITCHED,
  WRITING,
} from "./styles.ts";

/** The five strong colors of the posters. */
function ground(index: number): string {
  if (index === 1) return "#ff9d8a";
  if (index === 2) return "#9fd3ff";
  if (index === 3) return "#a5e3b8";
  return index === 4 ? "#cdb9ff" : "#ffcf33";
}

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const card = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  const signed = card !== undefined &&
    principalOf(card.principal, "represents-principal") === viewer;
  const people = s.pocket === undefined || isUnavailable(s.pocket.book)
    ? []
    : s.pocket.book.people;
  // A chosen question that was taken down gives way to none. Another one would
  // stand above a text that the viewer wrote for the first.
  // A tab can have a question without `turned`, from before this pattern had it.
  const turned = s.turned || s.open !== undefined;
  const lead = turned
    ? s.questions.find((q) => q === s.open)
    : s.questions.filter((q) => q.thanks === "").at(-1);
  const wanted = lead === undefined ? "" : lead.clues;
  const known = people.map((person) => ({
    name: person.name,
    note: person.note,
    year: person.year,
    hits: score(person.words, wanted),
  })).filter((person) => person.hits > 0).toSorted((a, b) => b.hits - a.hits);
  const mine = lead !== undefined && lead.by === viewer;
  // The chosen question, or none once it is closed.
  const answerable = s.questions.filter((q) => q === lead && q.thanks === "");
  return {
    questions: s.questions,
    introductions: s.introductions,
    keep: keep(s),
    ask: ask(s),
    choose: choose(s),
    introduce: introduce(s),
    thank: thank(s),
    takeBack: takeBack(s),
    takeDown: takeDown(s),
    [TITLE]: "Do you know anyone who…?",
    [UI]: (
      <div
        style={`${SANS};margin:-24px calc(50% - 50vw) -48px;min-height:100vh;background-color:#fffaf0`}
      >
        <div style="box-sizing:border-box;max-width:1180px;margin:0 auto;padding:22px 24px 0">
          <p style="margin:0 0 14px;font-size:17px;line-height:24px">
            <strong>{s.circle}</strong> asks: do you know anyone who …
          </p>
          <div style="display:flex;gap:10px;align-items:flex-end;overflow-x:auto">
            {s.questions.toReversed().filter((q) => q.thanks === "").map((
              q,
            ) => (
              <button
                type="button"
                aria-pressed={q === lead}
                onClick={() => choose(s)({ question: q })}
                style={`display:flex;flex-direction:column;align-items:flex-start;flex:1 0 176px;box-sizing:border-box;min-height:${
                  q === lead ? 204 : 190
                }px;margin:0;padding:14px 16px 16px;border:0;border-radius:16px 16px 0 0;background-color:${
                  ground(q.ground)
                };color:#1c1530;font-family:inherit;text-align:left;cursor:pointer`}
              >
                <SmallSketch drawing={q.drawing} />
                <span style="display:block;margin:10px 0 6px;font-size:19px;line-height:22px;font-weight:800;letter-spacing:-0.01em">
                  {q.text}?
                </span>
                <span style="display:block;font-size:14px;line-height:18px;font-weight:600">
                  {q.by === viewer ? "You ask" : `${q.name} asks`}
                </span>
                {q.by !== viewer &&
                  people.some((person) => score(person.words, q.clues) > 0) &&
                  (
                    <span style="display:block;margin:10px 0 0;padding:4px 10px;border:2px dashed #c79bd2;border-radius:10px;background-color:#3b1c44;color:#ffffff;font-size:14px;line-height:18px;font-weight:700">
                      Someone you know?
                    </span>
                  )}
              </button>
            ))}
          </div>
        </div>
        <div
          style={`background-color:${
            ground(lead === undefined ? 0 : lead.ground)
          };transition:background-color 400ms`}
        >
          <div style="box-sizing:border-box;max-width:1180px;margin:0 auto;padding:34px 24px 44px">
            <div style="display:flex;flex-wrap:wrap;gap:36px;align-items:flex-start">
              <section style="flex:1 1 520px;min-width:0">
                <h1 style="margin:0;font-size:calc(34px + 2.4vw);line-height:1.04;font-weight:800;letter-spacing:-0.03em">
                  Do you know anyone who{" "}
                  {lead === undefined ? "…" : `${lead.text}?`}
                </h1>
                {lead === undefined && turned && (
                  <p style="margin:22px 0 0;font-size:19px;line-height:27px">
                    This question was taken down.
                  </p>
                )}
                {lead !== undefined && (
                  <div>
                    <div style="display:flex;gap:22px;align-items:center;margin:22px 0 0">
                      <div style="flex:0 0 112px;width:112px;height:112px">
                        <Sketch drawing={lead.drawing} />
                      </div>
                      <div style="min-width:0">
                        <p style="margin:0;font-size:19px;line-height:27px">
                          {lead.why}
                        </p>
                        <p style="margin:6px 0 0;font-size:16px;line-height:22px;font-weight:700">
                          {mine ? "You" : lead.name} asked{" "}
                          {ago(lead.day, utcDay)}
                        </p>
                      </div>
                    </div>
                    <ul style="margin:26px 0 0;padding:0">
                      {s.introductions.filter((i) => i.question === lead).map((
                        i,
                      ) => (
                        <li style="display:block;margin:0 0 12px;padding:16px 20px;border-radius:14px;background-color:#ffffff">
                          <p style="margin:0;font-size:20px;line-height:28px">
                            {i.text}
                          </p>
                          <p style="margin:4px 0 0;font-size:15px;line-height:20px;font-weight:700">
                            {i.name}
                          </p>
                          {i.by === viewer && (
                            <button
                              type="button"
                              onClick={() => takeBack(s)({ introduction: i })}
                              style="margin:6px 0 0;padding:4px 0;border:0;background-color:transparent;font-family:inherit;font-size:15px;color:#1c1530;text-decoration:underline;cursor:pointer"
                            >
                              Take it back
                            </button>
                          )}
                        </li>
                      ))}
                    </ul>
                    {mine && lead.thanks === "" && (
                      <p style="margin:18px 0 0;max-width:560px;font-size:16px;line-height:23px">
                        Your friends can see this. The page does not show you
                        who has read it or who has thought of somebody.
                      </p>
                    )}
                    {lead.thanks !== "" && (
                      <p style="margin:20px 0 0;max-width:640px;font-size:17px;line-height:24px">
                        This question is closed. “{lead.thanks}”
                      </p>
                    )}
                    {answerable.map((q) => (
                      <div style="margin:20px 0 0;max-width:640px">
                        {!signed && !mine && (
                          <p style="margin:0;font-size:16px;line-height:23px">
                            {q.name}{" "}
                            should know who is writing. To introduce somebody,
                            make a profile on your home page first.
                          </p>
                        )}
                        {(signed || mine) && (
                          <div>
                            <p style="margin:0 0 6px;font-size:17px;line-height:24px;font-weight:700">
                              {mine
                                ? "How did it go?"
                                : `Introduce someone to ${q.name}`}
                            </p>
                            <textarea
                              aria-label={mine
                                ? "How did it go?"
                                : `Introduce someone to ${q.name}`}
                              rows={2}
                              value={s.line}
                              onChange={setLine(s)}
                              style={SHARED_FIELD}
                            />
                            <div style="display:flex;flex-wrap:wrap;gap:12px;margin:12px 0 0">
                              {!mine && (
                                <button
                                  type="button"
                                  data-pending-group="tell"
                                  data-pending-text={`Telling ${q.name} …`}
                                  onClick={() =>
                                    introduce(s)({
                                      question: q,
                                      text: s.line,
                                    })}
                                  style={SOLID_BUTTON}
                                >
                                  Tell {q.name}
                                </button>
                              )}
                              {mine && (
                                <button
                                  type="button"
                                  onClick={() =>
                                    thank(s)({ question: q, text: s.line })}
                                  style={SOLID_BUTTON}
                                >
                                  Close the question
                                </button>
                              )}
                              {mine && (
                                <button
                                  type="button"
                                  onClick={() => takeDown(s)({ question: q })}
                                  style={INK_BUTTON}
                                >
                                  Take the question down
                                </button>
                              )}
                              <span
                                data-pending-output="tell"
                                style="align-self:center;font-size:16px;line-height:24px"
                              />
                            </div>
                          </div>
                        )}
                      </div>
                    ))}
                  </div>
                )}
              </section>

              <aside
                aria-label="Only for you"
                style={`${STITCHED};flex:1 1 320px;min-width:0;margin:9px;padding:24px 24px 28px`}
              >
                <p style="margin:0 0 14px;font-size:15px;line-height:20px;font-weight:700;color:#f0c9f7">
                  Your inside pocket. Only you can see this.
                </p>
                {s.pocket === undefined && (
                  <div>
                    <p style="margin:0 0 16px;font-size:19px;line-height:27px">
                      Keep a few lines about the people you know. When a friend
                      asks, this page looks them up here for you, and tells
                      nobody.
                    </p>
                    <p style="margin:0 0 16px;font-size:16px;line-height:23px">
                      The button makes a notebook in a new space of your own.
                      Nobody here can open it.
                    </p>
                    {s.notebookRoot !== "" && (
                      <cf-space-act
                        act="create"
                        root={s.notebookRoot}
                        verb="keep"
                        subjects={[]}
                      />
                    )}
                  </div>
                )}
                {s.pocket !== undefined && lead !== undefined && (
                  <div>
                    <div>
                      <p style="margin:0 0 14px;font-size:24px;line-height:30px;font-weight:800">
                        {people.length === 0
                          ? "Your notebook is empty so far."
                          : known.length === 0
                          ? "Nobody in your notebook comes to mind."
                          : "You may know someone."}
                      </p>
                      {known.length > 0 && (
                        <p style="margin:0 0 14px;font-size:17px;line-height:24px">
                          Ask them first if you like. {lead.name}{" "}
                          only learns what you write to them. If you would
                          rather not, leave it: nobody is told that somebody
                          came to mind.
                        </p>
                      )}
                      {[0, 1, 2].map((k) => {
                        const person = known.at(k);
                        return person === undefined
                          ? null
                          : (
                            <div style="margin:0 0 14px;padding:14px 18px 16px;border-left:3px solid #f0a3b0;border-radius:4px;background-color:#fdfdff;color:#22408c">
                              <p style={`${WRITING};margin:0`}>
                                <strong style="color:#14265c">
                                  {person.name}
                                </strong>
                                : {person.note}
                              </p>
                              <p style="margin:4px 0 0;font-size:15px;line-height:20px;color:#5c6683">
                                You wrote this in {person.year}.
                              </p>
                            </div>
                          );
                      })}
                    </div>
                    <a
                      href={s.pocket}
                      style="padding:10px 4px;font-size:16px;line-height:24px;font-weight:700;color:#ffffff"
                    >
                      Open your notebook
                    </a>
                  </div>
                )}
              </aside>
            </div>
          </div>
        </div>

        <div style="box-sizing:border-box;max-width:1180px;margin:0 auto;padding:36px 24px 72px">
          <section style="max-width:760px">
            <h2 style="margin:0 0 14px;font-size:26px;line-height:32px;font-weight:800;letter-spacing:-0.01em">
              And you, whom are you looking for?
            </h2>
            {signed
              ? (
                <div>
                  <label style="display:block;margin:0 0 14px;font-size:17px;line-height:24px;font-weight:700">
                    Do you know anyone who
                    <input
                      aria-label="Do you know anyone who"
                      value={s.text}
                      placeholder="can read old German handwriting"
                      onChange={setText(s)}
                      style={SHARED_FIELD}
                    />
                  </label>
                  <label style="display:block;margin:0 0 14px;font-size:17px;line-height:24px;font-weight:700">
                    What is it for?
                    <input
                      aria-label="What is it for?"
                      value={s.why}
                      placeholder="We found my grandmother’s letters in the attic."
                      onChange={setWhy(s)}
                      style={SHARED_FIELD}
                    />
                  </label>
                  <label style="display:block;margin:0 0 14px;font-size:17px;line-height:24px;font-weight:700">
                    Which words might be in somebody’s notes?
                    <input
                      aria-label="Which words might be in somebody’s notes?"
                      value={s.hints}
                      placeholder="handwriting, history, archive, translator"
                      onChange={setHints(s)}
                      style={SHARED_FIELD}
                    />
                    <span style="display:block;margin:6px 0 0;font-size:16px;line-height:23px;font-weight:400">
                      These words go to all your friends with the question, so
                      that their own pages can look for them.
                    </span>
                  </label>
                  <button
                    type="button"
                    onClick={() =>
                      ask(s)({ text: s.text, why: s.why, hints: s.hints })}
                    style={SOLID_BUTTON}
                  >
                    Ask {s.circle}
                  </button>
                </div>
              )
              : (
                <p style="margin:0;font-size:17px;line-height:25px">
                  Your friends should know who is asking. Make a profile on your
                  home page, then come back.
                </p>
              )}
          </section>

          {s.questions.some((q) => q.thanks !== "") && (
            <section style="margin:52px 0 0">
              <h2 style="margin:0 0 8px;font-size:26px;line-height:32px;font-weight:800;letter-spacing:-0.01em">
                Somebody did
              </h2>
              {s.questions.filter((q) => q.thanks !== "").map((q) => (
                <div style="max-width:760px;padding:18px 0;border-top:2px solid #1c1530">
                  <p style="margin:0;font-size:21px;line-height:30px">
                    “{q.thanks}”
                  </p>
                  <p style="margin:4px 0 0;font-size:15px;line-height:21px;font-weight:700">
                    {q.name}, who needed someone who {q.text}
                  </p>
                </div>
              ))}
            </section>
          )}
        </div>
      </div>
    ),
  };
});
