/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The medicines that one person takes every day. The page shows today's doses
 * from morning to night. A press marks a dose as taken, and another press takes
 * that back. The page counts what is left, and warns when it lasts less than a
 * week.
 *
 * Practice for level 4. Uses what 07, 08, 09, 13 and 20 show. 09 counts days
 * in UTC, where a new day begins in the evening in New York. Here the day is
 * the one where the person lives, and `clock.ts` computes it. `medicine.ts` has
 * the starting rows and the calculations, `actions.ts` the handlers, and
 * `styles.ts` the look.
 *
 * Everybody who has access to the space of this page can read all of it. So
 * give it a space of its own, and share that only with people who may know.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  add,
  change,
  clearExamples,
  forget,
  mark,
  move,
  plan,
  remove,
  select,
  type State,
  undo,
} from "./actions.ts";
import { clockIn, inWords, type TimeOfDay } from "./clock.ts";
import {
  amount,
  isLow,
  isPlanned,
  isShown,
  isTaken,
  lasts,
  type Medicine,
  progress,
  supply,
} from "./medicine.ts";
import {
  choiceStyle,
  circleStyle,
  COLUMN,
  doseStyle,
  FIELD,
  FIELDS,
  LABEL,
  MUTED,
  NOTICE,
  PAGE,
  PART_OF_DAY,
  ROW,
  sky,
  skyStyle,
  WARNING,
} from "./styles.ts";

/** A medicine in the list of one time of day. */
type Dose = { medicine: Medicine; time: TimeOfDay };

export default pattern((s: PatternState<State>, { time }) => {
  // The page is computed again every quarter of an hour, and so it changes to
  // the new day while it is open. A whole hour would be too long, because the
  // clocks in India are half an hour off, and those in Nepal a quarter.
  const now = time({ minutes: 15 });
  // Once for the page. In the filter of `taken` it would be computed for each
  // row, and a page that needs too much work for its rows does not open.
  const clock = clockIn(s.zone, now);
  const today = clock.day;
  const medicines = s.medicines.filter((m) => m.removed !== true);
  const removed = s.medicines.find((m) => m.removed === true);
  const taken = s.taken.filter((one) =>
    one.day === today && one.medicine.removed !== true
  );

  // One list for each time of day, because a list inside a list cannot use the
  // element around it. `day-plan` explains this. Here one medicine can be in
  // several lists, so each dose carries its time.
  const morning = s.medicines.filter((m) => isShown(taken, m, "Morning"))
    .map((medicine): Dose => ({ medicine, time: "Morning" }));
  const noon = s.medicines.filter((m) => isShown(taken, m, "Noon"))
    .map((medicine): Dose => ({ medicine, time: "Noon" }));
  const evening = s.medicines.filter((m) => isShown(taken, m, "Evening"))
    .map((medicine): Dose => ({ medicine, time: "Evening" }));
  const bedtime = s.medicines.filter((m) => isShown(taken, m, "Bedtime"))
    .map((medicine): Dose => ({ medicine, time: "Bedtime" }));
  const planned = morning.length + noon.length + evening.length +
    bedtime.length;
  const summary = progress(taken.length, planned);
  const low = medicines.filter((m) => isLow(m))
    .map((m) => `${m.name}: ${lasts(m)}`);
  const times: TimeOfDay[] = ["Morning", "Noon", "Evening", "Bedtime"];
  const examples = medicines.filter((m) => m.example === true).length;
  return {
    doses: [...morning, ...noon, ...evening, ...bedtime]
      .map((dose) => ({ name: dose.medicine.name, time: dose.time })),
    summary,
    low,
    medicines,
    now: clock,
    mark: mark(s),
    move: move(s),
    add: add(s),
    change: change(s),
    [TITLE]: "My medicines",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1d6b62", dark: "#7fd3c6" } }}>
        <div style={PAGE}>
          <section aria-label="Today" style={`flex:3 1 21rem;${COLUMN}`}>
            {
              /* At the top, because everything moves up when it goes. Further
              down, the second of two quick presses would mark a dose. */
            }
            {examples > 0 && (
              <div style={NOTICE}>
                <span style="flex:1 1 12rem">
                  {examples} of these medicines are examples and not advice.
                </span>
                <cf-button variant="outline" onClick={clearExamples(s)}>
                  Remove the examples
                </cf-button>
              </div>
            )}

            <header style="display:grid;gap:0.375rem">
              <h1 style="margin:0;font-size:1.75rem;line-height:1.2">
                {inWords(today)}
              </h1>
              <label style={`font-size:0.9375rem;${MUTED}`}>
                {clock.time} in{" "}
                <select
                  aria-label="Where you are"
                  value={s.zone}
                  onChange={(e) =>
                    move(s)({ zone: e.value })}
                >
                  <option value="Pacific/Honolulu">Honolulu</option>
                  <option value="America/Los_Angeles">Los Angeles</option>
                  <option value="America/Denver">Denver</option>
                  <option value="America/Chicago">Chicago</option>
                  <option value="America/New_York">New York</option>
                  <option value="America/Sao_Paulo">São Paulo</option>
                  <option value="Europe/London">London</option>
                  <option value="Africa/Lagos">Lagos</option>
                  <option value="Europe/Berlin">Berlin</option>
                  <option value="Africa/Nairobi">Nairobi</option>
                  <option value="Asia/Dubai">Dubai</option>
                  <option value="Asia/Kolkata">Delhi</option>
                  <option value="Asia/Kathmandu">Kathmandu</option>
                  <option value="Asia/Singapore">Singapore</option>
                  <option value="Asia/Tokyo">Tokyo</option>
                  <option value="Australia/Sydney">Sydney</option>
                  <option value="Pacific/Auckland">Auckland</option>
                </select>
              </label>
              <strong role="status">{summary}</strong>
            </header>

            {low.length > 0 && (
              <p role="status" style={WARNING}>
                <strong>Running low.</strong> {low.join(", ")}
              </p>
            )}

            <div>
              {times.map((time) => {
                const doses = time === "Morning"
                  ? morning
                  : time === "Noon"
                  ? noon
                  : time === "Evening"
                  ? evening
                  : bedtime;
                return doses.length > 0 && (
                  <section aria-label={time} style={PART_OF_DAY}>
                    <h2 style={skyStyle(time)}>
                      <span aria-hidden="true" style="font-size:1.5rem">
                        {sky(time)}
                      </span>
                      {time}
                    </h2>
                    <div style={`padding:0.25rem 0;${COLUMN};gap:0.5rem`}>
                      {doses.map((dose) => {
                        const done = isTaken(taken, dose.medicine, dose.time);
                        return (
                          <button
                            type="button"
                            role="checkbox"
                            aria-checked={done}
                            aria-label={`${dose.medicine.name}, ${dose.time}`}
                            style={doseStyle(done, dose.time === clock.time)}
                            onClick={() =>
                              mark(s)({
                                medicine: dose.medicine,
                                time: dose.time,
                                day: today,
                                taken: !done,
                              })}
                          >
                            <span aria-hidden="true" style={circleStyle(done)}>
                              {done && "✓"}
                            </span>
                            <span style="flex:1;min-width:0;display:grid">
                              <strong>{dose.medicine.name}</strong>
                              <span>{amount(dose.medicine)}</span>
                            </span>
                            {done && "Taken"}
                          </button>
                        );
                      })}
                    </div>
                  </section>
                );
              })}
            </div>
          </section>

          <section aria-label="At home" style={`flex:2 1 18rem;${COLUMN}`}>
            <h2 style="margin:0;font-size:1.25rem">At home</h2>
            {removed !== undefined && (
              <div role="status" style={NOTICE}>
                <span style="flex:1 1 8rem">Removed: {removed.name}</span>
                <cf-button variant="outline" onClick={undo(s)}>Undo</cf-button>
                <cf-button variant="ghost" onClick={forget(s)}>
                  Delete for good
                </cf-button>
              </div>
            )}
            {medicines.map((medicine) => (
              <div style={ROW}>
                <div style="display:flex;align-items:center;gap:0.5rem">
                  <div style="flex:1;min-width:0;display:grid">
                    <strong>{medicine.name}</strong>
                    <span style={MUTED}>{supply(medicine)}</span>
                  </div>
                  <cf-button
                    variant="ghost"
                    aria-label={`Change ${medicine.name}`}
                    onClick={() => select(s)({ medicine })}
                  >
                    Change
                  </cf-button>
                </div>
                {s.selected === medicine && (
                  <div
                    role="group"
                    aria-label={`Fields of ${medicine.name}`}
                    style={FIELDS}
                  >
                    <label style={LABEL}>
                      Name
                      <input
                        aria-label="Name"
                        style={FIELD}
                        value={medicine.name}
                        onChange={(e) => change(s)({ medicine, name: e.value })}
                      />
                    </label>
                    <label style={LABEL}>
                      Strength
                      <input
                        aria-label="Strength"
                        placeholder="10 mg"
                        style={FIELD}
                        value={medicine.strength}
                        onChange={(e) =>
                          change(s)({ medicine, strength: e.value })}
                      />
                    </label>
                    <label style={LABEL}>
                      How many each time
                      <input
                        aria-label="How many each time"
                        style={FIELD}
                        value={String(medicine.each)}
                        onChange={(e) => change(s)({ medicine, each: e.value })}
                      />
                    </label>
                    <label style={LABEL}>
                      How many are left
                      <input
                        aria-label="How many are left"
                        placeholder="30"
                        style={FIELD}
                        value={medicine.left === undefined
                          ? ""
                          : String(medicine.left)}
                        onChange={(e) => change(s)({ medicine, left: e.value })}
                      />
                    </label>
                    <div
                      role="group"
                      aria-label="When it is taken"
                      style="grid-column:1 / -1;display:flex;flex-wrap:wrap;gap:0.5rem"
                    >
                      {times.map((time) => (
                        <button
                          type="button"
                          aria-label={`Planned: ${time}`}
                          aria-pressed={isPlanned(medicine, time)}
                          style={choiceStyle(isPlanned(medicine, time))}
                          onClick={() =>
                            plan(s)({
                              medicine,
                              time,
                              on: !isPlanned(medicine, time),
                            })}
                        >
                          {time}
                        </button>
                      ))}
                    </div>
                    <div style="grid-column:1 / -1;display:flex;gap:0.5rem">
                      <cf-button
                        onClick={() => select(s)({ medicine: undefined })}
                      >
                        Done
                      </cf-button>
                      <cf-button
                        variant="ghost"
                        color="neutral"
                        aria-label={`Remove ${medicine.name}`}
                        onClick={() => remove(s)({ medicine })}
                      >
                        Remove
                      </cf-button>
                    </div>
                  </div>
                )}
              </div>
            ))}
            <cf-message-input
              aria-label="Name of a new medicine"
              placeholder="Add a medicine by its name"
              buttonText="Add"
              oncf-send={(e) => add(s)({ name: e.message })}
            />
            <p style={`margin:0;font-size:0.875rem;${MUTED}`}>
              This is your own list. The page knows nothing about medicines, and
              everybody who can open it can read it. A new day begins at four in
              the morning.
            </p>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
