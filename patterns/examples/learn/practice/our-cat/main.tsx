/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Several people look after one cat. The page first answers the question at the
 * door: has she been fed, by whom and when? Below are her weight as a curve, the
 * visits to the vet with the next date of each vaccination, and a sheet for a
 * neighbor who looks after her during a holiday.
 *
 * Practice for level 5. Uses what 11, 12, 21 and 36 show, and the day where the
 * cat lives, as `medicines` does. `actions.ts` has the handlers, `clock.ts` the
 * meals of a day, `weight.ts` the curve, and `cat.tsx` the drawing.
 *
 * What does not work or is not protected:
 * - Everybody who can open the page can read all of it, also the sheet. Write no
 *   code of an alarm there, and nothing else that the neighbor should not keep.
 * - Anybody who may write can join under any name, and can say that they fed
 *   the cat when they did not.
 * - The page cannot know where the cat lives. Until somebody chooses a place, at
 *   the end of the page, the meals and days are those of New York.
 * - The page cannot remind anybody. It shows a late meal only to who looks.
 * - It keeps the last 100 meals. Nobody can enter a meal for an earlier time.
 * - What somebody removes is gone. There is no button to bring it back.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import {
  addLine,
  addVisit,
  chooseNext,
  chooseVisited,
  chooseWeighed,
  clearNext,
  clearVisit,
  clearWeight,
  feed,
  leave,
  openLine,
  openMeal,
  openPerson,
  openVisit,
  openWeight,
  removeAnyFeeding,
  removeAnyLine,
  removeAnyVisit,
  removeAnyWeight,
  removeFeeding,
  removeLine,
  removePerson,
  removeVisit,
  removeWeight,
  setCat,
  setZone,
  type State,
  typeKg,
  typeReason,
  typeVaccine,
  weigh,
} from "./actions.ts";
import { About } from "./about.tsx";
import { Cat } from "./cat.tsx";
import { clockIn, dateText, dayIn, mealAt, whenText } from "./clock.ts";
import { Crew } from "./crew.tsx";
import { Curve } from "./curve.tsx";
import { who } from "./rows.ts";
import { Sheet } from "./sheet.tsx";
import {
  answerStyle,
  CARD,
  COLUMNS,
  FIELD,
  FORM,
  GROW,
  HEADING,
  LABEL,
  LIST,
  MORE,
  OPEN,
  PAGE,
  QUIET,
  REMOVE,
  ROW,
  SUBMIT,
} from "./styles.ts";
import { VetBook } from "./vet-book.tsx";
import { soon } from "./vet.ts";
import { kg } from "./weight.ts";

/** What the page says at the door. */
function answer(count: number): string {
  if (count === 0) return "Not yet";
  return count === 1 ? "Yes" : `Yes, ${count} times`;
}

export default pattern((s: PatternState<State>, { viewer, time }) => {
  const role = myRole();
  const isOwner = role === "owner";
  const canWrite = role === "owner" || role === "writer";
  // Somebody who can only read now may have joined before. They get no controls.
  const joined = canWrite && s.people.some((p) => p.principal === viewer);

  // The page is computed again every quarter of an hour, so the next meal comes
  // up while it is open.
  const now = time({ minutes: 15 });
  const zone = s.zone;
  const today = dayIn(zone, now);
  const meal = mealAt(zone, now, s.meals);
  const hour = clockIn(zone, now).hour;
  const recent = s.feedings.slice(-10);
  const given = recent.filter((f) =>
    mealAt(zone, f.at, s.meals).number >= meal.number
  );
  const last = recent.at(-1);

  // Days that are written like "2027-01-23" sort correctly as texts. Of two
  // weights on one day, the later entry comes first.
  const weights = s.weights.toReversed()
    .toSorted((a, b) => a.day < b.day ? 1 : a.day > b.day ? -1 : 0);
  // The name of a cf-button does not follow its text, so it is the label too.
  const feedLabel = given.length === 0
    ? "I fed the cat"
    : "I fed the cat again";
  const vaccinations = soon(s.visits, today, 30);

  return {
    answer: answer(given.length),
    meal: meal.name,
    given: given.map((f) => ({
      feeding: f,
      who: who(s.people, f.by),
      when: whenText(zone, f.at, now),
    })),
    last: last === undefined ? "" : whenText(zone, last.at, now),
    feedings: s.feedings,
    weights,
    visits: s.visits,
    vaccinations,
    lines: s.lines,
    people: s.people,
    cat: s.cat,
    meals: s.meals,
    zone,
    join: join(s),
    feed: feed(s),
    removeFeeding: removeFeeding(s),
    removeAnyFeeding: removeAnyFeeding(s),
    weigh: weigh(s),
    removeWeight: removeWeight(s),
    removeAnyWeight: removeAnyWeight(s),
    addVisit: addVisit(s),
    removeVisit: removeVisit(s),
    removeAnyVisit: removeAnyVisit(s),
    addLine: addLine(s),
    removeLine: removeLine(s),
    removeAnyLine: removeAnyLine(s),
    leave: leave(s),
    removePerson: removePerson(s),
    setCat: setCat(s),
    setZone: setZone(s),
    [TITLE]: `Our cat ${s.cat}`,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a04a1c", dark: "#f3b183" } }}>
        <div style={PAGE}>
          <section aria-label="Meals" style={COLUMNS}>
            <div style="flex:1 1 18rem;min-width:0;display:grid;gap:0.75rem">
              <h1 style="margin:0;font-size:1.25rem">
                Has {s.cat} had {meal.name}?
              </h1>
              <p role="status" style={answerStyle(given.length)}>
                {answer(given.length)}
              </p>
              {given.map((f) => (
                <p style="margin:0;font-size:1.125rem">
                  {f.by === viewer ? "You" : who(s.people, f.by)},{" "}
                  {whenText(zone, f.at, now)}
                </p>
              ))}
              {given.length === 0 && (
                <p style="margin:0">
                  {last === undefined
                    ? "Nobody has written down a meal."
                    : `The last meal was from ${
                      last.by === viewer ? "you" : who(s.people, last.by)
                    }, ${whenText(zone, last.at, now)}.`}
                </p>
              )}
              {joined && (
                <cf-button
                  size="lg"
                  color="primary"
                  variant={given.length === 0 ? "solid" : "outline"}
                  aria-label={feedLabel}
                  onClick={feed(s)}
                >
                  {feedLabel}
                </cf-button>
              )}
              {!canWrite && (
                <p style={QUIET}>
                  You can read this page, but not write on it.
                </p>
              )}
              <Join
                why="Join to write down meals. The others see your name beside them."
                people={s.people}
                profile={s.profile}
                join={join(s)}
              />
              {vaccinations !== "" && (
                <p role="status" style="margin:0">
                  Vaccination: {vaccinations}
                </p>
              )}
              {recent.length > 0 && (
                <details>
                  <summary>The last meals</summary>
                  <ul style={`${LIST};padding-top:0.5rem`}>
                    {recent.toReversed().map((f) => (
                      <li style={ROW}>
                        <span style={GROW}>
                          {who(s.people, f.by)}, {whenText(zone, f.at, now)}
                        </span>
                        {canWrite && (isOwner || f.by === viewer) && (
                          <div style={MORE}>
                            <button
                              type="button"
                              style={OPEN}
                              aria-label={`More: the meal from ${
                                whenText(zone, f.at, now)
                              }`}
                              aria-expanded={s.openMeal === f}
                              onClick={() =>
                                openMeal(s)({ meal: f })}
                            >
                              More
                            </button>
                            {s.openMeal === f && (
                              <button
                                type="button"
                                style={REMOVE}
                                aria-label="Remove this meal"
                                onClick={isOwner
                                  ? () => removeAnyFeeding(s)({ feeding: f })
                                  : () =>
                                    removeFeeding(s)({ feeding: f })}
                              >
                                Remove
                              </button>
                            )}
                          </div>
                        )}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
            </div>
            <div style="flex:1 1 20rem;min-width:0">
              <Cat
                fed={given.length > 0}
                night={hour < 6 || hour >= 18}
                fur={s.fur}
                label={given.length > 0
                  ? "The cat sleeps beside a full bowl"
                  : "The cat sits beside an empty bowl"}
              />
            </div>
          </section>

          <div style={COLUMNS}>
            <section aria-label="Weight" style={CARD}>
              <h2 style={HEADING}>Weight</h2>
              <Curve weights={s.weights} today={today} />
              {joined && (
                <form
                  role="form"
                  aria-label="Add a weight"
                  onSubmit={() => clearWeight(s)({ today })}
                  style={FORM}
                >
                  <label style={LABEL}>
                    Kilograms
                    <input
                      aria-label="Kilograms"
                      placeholder="4.35"
                      style={FIELD}
                      value={s.typedKg}
                      onInput={typeKg(s)}
                    />
                  </label>
                  <label style={LABEL}>
                    Day
                    <input
                      type="date"
                      aria-label="Day of the weight"
                      style={FIELD}
                      value={s.weighedOn ?? today}
                      onInput={chooseWeighed(s)}
                    />
                  </label>
                  <button type="submit" style={SUBMIT} onClick={weigh(s)}>
                    Save weight
                  </button>
                </form>
              )}
              {weights.length > 0 && (
                <details>
                  <summary>The last weights</summary>
                  <ul style={`${LIST};padding-top:0.5rem`}>
                    {weights.slice(0, 10).map((w) => (
                      <li style={ROW}>
                        <span style={GROW}>
                          {kg(w.grams)}, {dateText(w.day)}
                          <span style={QUIET}>, {who(s.people, w.by)}</span>
                        </span>
                        {canWrite && (isOwner || w.by === viewer) && (
                          <div style={MORE}>
                            <button
                              type="button"
                              style={OPEN}
                              aria-label={`More: the weight of ${w.day}`}
                              aria-expanded={s.openWeight === w}
                              onClick={() =>
                                openWeight(s)({ weight: w })}
                            >
                              More
                            </button>
                            {s.openWeight === w && (
                              <button
                                type="button"
                                style={REMOVE}
                                aria-label={`Remove the weight of ${w.day}`}
                                onClick={isOwner
                                  ? () => removeAnyWeight(s)({ weight: w })
                                  : () => removeWeight(s)({ weight: w })}
                              >
                                Remove
                              </button>
                            )}
                          </div>
                        )}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
            </section>

            <section aria-label="Vet" style={CARD}>
              <h2 style={HEADING}>Vet</h2>
              <VetBook
                visits={s.visits}
                people={s.people}
                today={today}
                opened={s.openVisit}
                open={openVisit(s)}
                remove={removeVisit(s)}
                removeAny={removeAnyVisit(s)}
              />
              {joined && (
                <form
                  role="form"
                  aria-label="Add a visit"
                  onSubmit={() => clearVisit(s)({ today })}
                  style={FORM}
                >
                  <label style={LABEL}>
                    Day
                    <input
                      type="date"
                      aria-label="Day of the visit"
                      style={FIELD}
                      value={s.visitedOn ?? today}
                      onInput={chooseVisited(s)}
                    />
                  </label>
                  <label style={LABEL}>
                    What for
                    <input
                      aria-label="What for"
                      placeholder="Yearly check"
                      style={FIELD}
                      value={s.reason}
                      onInput={typeReason(s)}
                    />
                  </label>
                  <label style={LABEL}>
                    Vaccination
                    <input
                      aria-label="Vaccination"
                      placeholder="Rabies"
                      style={FIELD}
                      value={s.vaccine}
                      onInput={typeVaccine(s)}
                    />
                  </label>
                  <label style={LABEL}>
                    Next one on
                    <input
                      type="date"
                      aria-label="Next vaccination"
                      style={FIELD}
                      value={s.next}
                      onInput={chooseNext(s)}
                    />
                  </label>
                  {s.next !== "" && (
                    <cf-button
                      variant="ghost"
                      size="sm"
                      onClick={clearNext(s)}
                    >
                      No next vaccination
                    </cf-button>
                  )}
                  <button type="submit" style={SUBMIT} onClick={addVisit(s)}>
                    Save visit
                  </button>
                </form>
              )}
            </section>
          </div>

          <Sheet
            cat={s.cat}
            meals={s.meals}
            lines={s.lines}
            people={s.people}
            opened={s.openLine}
            open={openLine(s)}
            add={addLine(s)}
            remove={removeLine(s)}
            removeAny={removeAnyLine(s)}
          />

          <Crew
            cat={s.cat}
            people={s.people}
            opened={s.openPerson}
            open={openPerson(s)}
            leave={leave(s)}
            remove={removePerson(s)}
          />
          {joined && (
            <About
              cat={s.cat}
              fur={s.fur}
              meals={s.meals}
              zone={zone}
              change={setCat(s)}
              move={setZone(s)}
            />
          )}
        </div>
      </cf-theme>
    ),
  };
});
