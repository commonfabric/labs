/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Friends look for an evening for a dinner. A tap on a day of the calendar says
 * "I can", and proposes the day if it is new. The page shows which evening suits
 * most, who is missing on it, and who has not answered. When the host settles the
 * date, the page turns into the invitation, on which each friend can still say
 * whether they come.
 *
 * Practice for level 5. Uses what 11, 12, 21 and 22 show, and the stored groups
 * of `day-plan`. An owner of the space is the host. Nobody can change the answers
 * of somebody else, and that includes the host. The host can take an evening off
 * the list, and its answers come back if somebody proposes the same day again.
 *
 * What does not work, or is not protected:
 * - Everybody in the space sees all answers.
 * - People choose their own names, so somebody could call themselves Ben.
 * - The host cannot take a person off the page. Somebody who never answers stays
 *   in "No answer yet".
 * - Days are counted in UTC. So that nobody loses an evening too early, each one
 *   stays on the list for one day longer.
 */

import {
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
  leave,
  reopen,
  setTitle,
  settle,
  setWhere,
  takeBack,
  takeOff,
  turn,
} from "./actions.ts";
import {
  dateOf,
  firstDay,
  inWords,
  isOver,
  monthName,
  monthOf,
  nextFriday,
} from "./dates.ts";
import {
  bestDays,
  calendarHint,
  type Can,
  labelOf,
  namesFor,
  namesWaiting,
  signOf,
  type State,
  waitingText,
} from "./dinner.ts";
import { Invitation } from "./invitation.tsx";
import { Example, Leaf } from "./leaf.tsx";
import { Names, Result } from "./names.tsx";
import {
  binding,
  cell,
  choice,
  field,
  heading,
  opener,
  page,
  paper,
  quiet,
  section,
  turnStyle,
  week,
  weekday,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const role = myRole();
  const hosts = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  // Somebody who can only read now may have joined before. They get no controls.
  const joined = canWrite && s.people.some((p) => p.principal === viewer);
  const settled = s.settled;
  const searching = settled === undefined;
  const cans: Can[] = ["yes", "maybe", "no"];

  // How many people have said what about which day, such as 3 for "19678 yes".
  // This takes one pass through the answers, and not one for each button.
  const counts = new Map<string, number>();
  for (const a of s.answers) {
    const key = `${a.day} ${a.can}`;
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const mine = s.answers.filter((a) => a.by === viewer);

  const evenings = s.evenings
    .filter((e) => e.off !== true && !isOver(e.day, utcDay))
    .toSorted((a, b) => a.day - b.day);
  const leading = bestDays(evenings, s.answers);
  const best = leading.at(0);
  const waiting = evenings.filter((e) => !mine.some((a) => a.day === e.day));

  // After the host has settled the date, friends answer only for that evening.
  const canAnswer = settled === undefined || !isOver(settled, utcDay);
  const saidSettled = mine.find((a) => a.day === settled)?.can;

  // Late in a month, the calendar opens on the next one.
  const month = s.month ?? monthOf(utcDay + 7);
  const first = firstDay(month);
  const days = dateOf(first).daysInMonth;

  const joinHere = join(s);
  const say = answer(s);
  const back = takeBack(s);
  const off = takeOff(s);
  const settleOn = settle(s);
  const search = reopen(s);
  const turnBy = turn(s);
  const rename = setTitle(s);

  return {
    title: s.title,
    where: s.where,
    people: s.people.map((p) => ({ name: nameOf(p) })),
    evenings: evenings.map((e) => ({
      when: inWords(e.day),
      yes: namesFor(s.people, s.answers, e.day, "yes"),
      maybe: namesFor(s.people, s.answers, e.day, "maybe"),
      no: namesFor(s.people, s.answers, e.day, "no"),
      waiting: namesWaiting(s.people, s.answers, e.day),
    })),
    best: leading.map((day) => inWords(day)).join(" or "),
    settled: settled === undefined ? "" : inWords(settled),
    month: `${monthName(month)} ${Math.floor(month / 12)}`,
    answers: s.answers,
    join: joinHere,
    answer: say,
    takeBack: back,
    takeOff: off,
    settle: settleOn,
    reopen: search,
    setTitle: rename,
    turn: turnBy,
    [TITLE]: s.title,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#4b6a14", dark: "#bcd97a" } }}>
        <div style={page(searching)}>
          {searching && (
            <header>
              <h1 style="margin:0;font-size:1.625rem;line-height:1.2">
                {s.title}
              </h1>
              <p style={`margin:0.25rem 0 0;${quiet}`}>
                {s.where === "" ? "Which evening suits everybody?" : s.where}
              </p>
            </header>
          )}

          {canAnswer && (
            <Join
              why="Say who you are to answer. The others see your name."
              people={s.people}
              profile={s.profile}
              join={joinHere}
            />
          )}

          {
            /* This stands above the invitation, which changes its height with
            an answer. The buttons would move under the next tap. */
          }
          {settled !== undefined && canAnswer && joined && (
            <section aria-label="Your answer" style={section}>
              <h2 style={heading}>Can you come on {inWords(settled)}?</h2>
              <div style="display:flex;gap:0.375rem">
                {cans.map((can) => (
                  <button
                    type="button"
                    aria-label={`${labelOf(can)}: ${inWords(settled)}`}
                    aria-pressed={saidSettled === can}
                    style={choice(can, saidSettled === can)}
                    onClick={() => say({ day: settled, can })}
                  >
                    {labelOf(can)}
                  </button>
                ))}
              </div>
            </section>
          )}

          {settled !== undefined && (
            <Invitation
              title={s.title}
              where={s.where}
              day={settled}
              people={s.people}
              answers={s.answers}
            />
          )}

          {searching && (
            <div style="display:flex;flex-wrap:wrap;gap:1.25rem">
              <div style={`flex:1 1 18rem;${section};gap:1.25rem`}>
                {
                  /* Nothing above the calendar changes with an answer, and
                  the column beside it is never empty. Otherwise the calendar
                  would move under the next tap. */
                }
                <section aria-label="Calendar" style={paper}>
                  <div style={binding}>
                    <button
                      type="button"
                      aria-label="Month before"
                      disabled={month <= monthOf(utcDay)}
                      style={turnStyle(month <= monthOf(utcDay))}
                      onClick={() => turnBy({ shown: month, by: -1 })}
                    >
                      ‹
                    </button>
                    <h2 role="status" style={heading}>
                      {monthName(month)} {Math.floor(month / 12)}
                    </h2>
                    <button
                      type="button"
                      aria-label="Month after"
                      disabled={month >= monthOf(utcDay) + 11}
                      style={turnStyle(month >= monthOf(utcDay) + 11)}
                      onClick={() =>
                        turnBy({ shown: month, by: 1 })}
                    >
                      ›
                    </button>
                  </div>
                  <div style={week}>
                    {["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(
                      (name) => <span style={weekday}>{name}</span>,
                    )}
                    {s.numbers.map(({ n }) => {
                      const day = first + n - 1;
                      const on = evenings.some((e) => e.day === day);
                      const said = mine.find((a) => a.day === day)?.can;
                      return n <= days && (
                        <button
                          type="button"
                          aria-label={`${on ? "I can" : "Propose"}: ${
                            inWords(day)
                          }`}
                          aria-pressed={on && said === "yes"}
                          disabled={!joined || isOver(day, utcDay)}
                          style={cell(
                            n === 1 ? dateOf(first).dayOfWeek : 0,
                            !joined || isOver(day, utcDay),
                            on,
                            leading.includes(day),
                          )}
                          onClick={() => say({ day, can: "yes" })}
                        >
                          <span>{n}</span>
                          {on && joined && (
                            <span style="font-size:0.75rem">
                              {signOf(said)}
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                  <p style={`margin:0;padding:0 0.75rem 0.75rem;${quiet}`}>
                    {calendarHint(joined, canWrite)}
                  </p>
                </section>
                {best !== undefined && (
                  <section aria-label="Suits most" style={section}>
                    <Result
                      day={best}
                      others={leading.length - 1}
                      people={s.people}
                      answers={s.answers}
                    />
                    {hosts && (
                      <cf-button
                        color="primary"
                        variant="solid"
                        size="lg"
                        aria-label={`Settle on ${inWords(best)}`}
                        onClick={() => settleOn({ day: best })}
                      >
                        Settle on {inWords(best)}
                      </cf-button>
                    )}
                  </section>
                )}
              </div>

              {evenings.length === 0 && <Example day={nextFriday(utcDay)} />}
              {evenings.length > 0 && (
                <section
                  aria-label="Evenings"
                  style={`flex:1 1 20rem;${section};gap:1.25rem`}
                >
                  <h2 style={heading}>
                    {joined ? waitingText(waiting.length) : "The evenings"}
                  </h2>
                  {evenings.map((e) => {
                    const when = inWords(e.day);
                    const said = mine.find((a) => a.day === e.day)?.can;
                    const all = cans.reduce(
                      (sum, can) =>
                        sum + (counts.get(`${e.day} ${can}`) ?? 0),
                      0,
                    );
                    // The same rule as in `takeBack`.
                    const canTakeBack = joined && e.by === viewer &&
                      all === (said === undefined ? 0 : 1);
                    return (
                      <article
                        aria-label={when}
                        style="display:flex;gap:0.75rem;align-items:flex-start"
                      >
                        <Leaf day={e.day} />
                        <div style={`flex:1;min-width:0;${section};gap:0.5rem`}>
                          <div style="display:flex;gap:0.375rem">
                            {cans.map((can) => (
                              <button
                                type="button"
                                aria-label={`${labelOf(can)}: ${when}`}
                                aria-pressed={said === can}
                                disabled={!joined}
                                style={choice(can, said === can)}
                                onClick={() => say({ day: e.day, can })}
                              >
                                {labelOf(can)}
                                <br />
                                {counts.get(`${e.day} ${can}`) ?? 0}
                              </button>
                            ))}
                          </div>
                          <Names
                            day={e.day}
                            people={s.people}
                            answers={s.answers}
                          />
                          {(hosts || canTakeBack) &&
                            (
                              <details>
                                <summary
                                  aria-label={`More: ${when}`}
                                  style={`${opener};${quiet}`}
                                >
                                  More
                                </summary>
                                <div style="display:flex;flex-wrap:wrap;gap:0.5rem;padding-top:0.5rem">
                                  {hosts && (
                                    <cf-button
                                      variant="outline"
                                      aria-label={`Take this one: ${when}`}
                                      onClick={() => settleOn({ day: e.day })}
                                    >
                                      Take this one
                                    </cf-button>
                                  )}
                                  {hosts
                                    ? (
                                      <cf-button
                                        variant="ghost"
                                        aria-label={`Take off the list: ${when}`}
                                        onClick={() => off({ day: e.day })}
                                      >
                                        Take off the list
                                      </cf-button>
                                    )
                                    : (
                                      <cf-button
                                        variant="outline"
                                        aria-label={`Take back: ${when}`}
                                        onClick={() => back({ day: e.day })}
                                      >
                                        Take back my proposal
                                      </cf-button>
                                    )}
                                </div>
                              </details>
                            )}
                        </div>
                      </article>
                    );
                  })}
                </section>
              )}
            </div>
          )}

          {hosts && (
            <details>
              <summary style={opener}>For the host</summary>
              <div style={`${section};padding:0.75rem 0`}>
                <input
                  aria-label="Title"
                  style={field}
                  value={s.title}
                  onChange={(e) => rename({ text: e.value })}
                />
                <input
                  aria-label="Time and place"
                  placeholder="7 pm, at our place"
                  style={field}
                  value={s.where}
                  onChange={(e) => setWhere(s)({ text: e.value })}
                />
                {!searching && (
                  <div>
                    <cf-button variant="outline" onClick={search}>
                      Look for another evening
                    </cf-button>
                  </div>
                )}
              </div>
            </details>
          )}
          {joined && (
            <details>
              <summary style={opener}>Leave this page</summary>
              <div style={`${section};padding:0.75rem 0`}>
                <span>Your name and your answers go away.</span>
                <div>
                  <cf-button variant="outline" onClick={leave(s)}>
                    Take me off
                  </cf-button>
                </div>
              </div>
            </details>
          )}
        </div>
      </cf-theme>
    ),
  };
});
