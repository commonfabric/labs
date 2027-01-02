/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The medicines that one person takes every day. The page shows today's doses
 * from morning to night. A press marks a dose as taken, and another press takes
 * that back. The page counts what is left, and warns when it lasts less than a
 * week.
 *
 * Practice for level 4. Uses what 07, 08, 09, 13 and 20 show. 09 counts days in
 * UTC, where a new day begins in the evening in New York. Here the day is the one
 * where the person lives, and `clock.ts` computes it. `medicine.ts` has the
 * starting rows and the calculations, `actions.ts` the handlers, and `styles.ts`
 * the look.
 *
 * Everybody who has access to the space of this page can read all of it. So give
 * it a space of its own, and share that only with people who may know.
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
  close,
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
  supplyShare,
} from "./medicine.ts";
import {
  BOX,
  choiceStyle,
  doseStyle,
  FIELD,
  LABEL,
  MUTED,
  skyPath,
  skyStyle,
  supplyStyle,
  TRACK,
} from "./styles.ts";

function progress(done: number, all: number): string {
  if (all === 0) return "Nothing is planned for today";
  return done === all ? "All taken for today" : `${done} of ${all} taken`;
}

export default pattern((s: PatternState<State>, { time }) => {
  // The page is computed again every quarter of an hour, and so it changes to the
  // new day while it is open. A whole hour would be too long, because the clocks
  // in India are half an hour off, and those in Nepal a quarter.
  const now = time({ minutes: 15 });
  // Once for the page. In the filter of `taken` it would be computed for each row,
  // and a page that needs too much work for its rows does not open any more.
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
    .map((medicine) => ({ medicine, time: "Morning" as TimeOfDay }));
  const noon = s.medicines.filter((m) => isShown(taken, m, "Noon"))
    .map((medicine) => ({ medicine, time: "Noon" as TimeOfDay }));
  const evening = s.medicines.filter((m) => isShown(taken, m, "Evening"))
    .map((medicine) => ({ medicine, time: "Evening" as TimeOfDay }));
  const bedtime = s.medicines.filter((m) => isShown(taken, m, "Bedtime"))
    .map((medicine) => ({ medicine, time: "Bedtime" as TimeOfDay }));
  const planned = morning.length + noon.length + evening.length +
    bedtime.length;
  const low = medicines.filter((m) => isLow(m))
    .map((m) => `${m.name}: ${lasts(m)}`);
  const times: TimeOfDay[] = ["Morning", "Noon", "Evening", "Bedtime"];
  const examples = medicines.filter((m) => m.example === true).length;
  return {
    doses: [...morning, ...noon, ...evening, ...bedtime]
      .map((dose) => ({ name: dose.medicine.name, time: dose.time })),
    summary: progress(taken.length, planned),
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
        <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:2rem 2.5rem;box-sizing:border-box;width:100%;max-width:62rem;margin:0 auto;padding:1.5rem 1rem 3rem;overflow-wrap:anywhere">
          <section
            aria-label="Today"
            style="flex:3 1 21rem;min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem"
          >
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
                  <option value="America/Anchorage">Anchorage</option>
                  <option value="America/Los_Angeles">Los Angeles</option>
                  <option value="America/Phoenix">Phoenix</option>
                  <option value="America/Denver">Denver</option>
                  <option value="America/Chicago">Chicago</option>
                  <option value="America/New_York">New York</option>
                  <option value="America/Halifax">Halifax</option>
                  <option value="America/Sao_Paulo">São Paulo</option>
                  <option value="Europe/London">London</option>
                  <option value="Africa/Lagos">Lagos</option>
                  <option value="Europe/Berlin">Berlin</option>
                  <option value="Africa/Johannesburg">Johannesburg</option>
                  <option value="Europe/Athens">Athens</option>
                  <option value="Africa/Nairobi">Nairobi</option>
                  <option value="Asia/Dubai">Dubai</option>
                  <option value="Asia/Karachi">Karachi</option>
                  <option value="Asia/Kolkata">Delhi</option>
                  <option value="Asia/Kathmandu">Kathmandu</option>
                  <option value="Asia/Jakarta">Jakarta</option>
                  <option value="Asia/Singapore">Singapore</option>
                  <option value="Asia/Tokyo">Tokyo</option>
                  <option value="Australia/Sydney">Sydney</option>
                  <option value="Pacific/Auckland">Auckland</option>
                </select>
              </label>
              <strong role="status">
                {progress(taken.length, planned)}
              </strong>
            </header>

            {low.length > 0 && (
              <div
                role="status"
                aria-label="Running low"
                style={`${BOX};border:1px solid var(--cf-theme-color-warning);border-left:0.5rem solid var(--cf-theme-color-warning)`}
              >
                <span>
                  <strong>Running low.</strong> {low.join(", ")}
                </span>
              </div>
            )}

            {examples > 0 && (
              <div
                style={`${BOX};border:1px dashed var(--cf-theme-color-border)`}
              >
                <span style={`flex:1 1 12rem;${MUTED}`}>
                  {examples} of these are examples, and no advice.
                </span>
                <cf-button variant="outline" onClick={clearExamples(s)}>
                  Remove the examples
                </cf-button>
              </div>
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
                  <section
                    aria-label={time}
                    style="display:grid;grid-template-columns:5rem minmax(0, 1fr);gap:0.75rem"
                  >
                    <h2 style={skyStyle(time)}>
                      <svg
                        viewBox="0 0 32 32"
                        width="32"
                        height="32"
                        aria-hidden="true"
                      >
                        <path
                          d={skyPath(time)}
                          fill="none"
                          stroke="currentColor"
                          stroke-width="2"
                          stroke-linecap="round"
                        />
                      </svg>
                      {time}
                    </h2>
                    <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;padding:0.25rem 0">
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
                            <svg
                              viewBox="0 0 32 32"
                              width="32"
                              height="32"
                              aria-hidden="true"
                            >
                              <circle
                                cx="16"
                                cy="16"
                                r="13"
                                fill={done ? "#1d6b62" : "none"}
                                stroke={done ? "#1d6b62" : "currentColor"}
                                stroke-width="2"
                              />
                              <path
                                d={done
                                  ? "M10 16.5 L14.5 21 L22.5 12"
                                  : "M16 3 V29"}
                                fill="none"
                                stroke={done ? "white" : "currentColor"}
                                stroke-width="2"
                              />
                            </svg>
                            <span style="flex:1;min-width:0;display:grid">
                              <strong>{dose.medicine.name}</strong>
                              <span>{amount(dose.medicine)}</span>
                            </span>
                            <span style="white-space:nowrap;font-size:0.875rem">
                              {done ? "Taken" : ""}
                            </span>
                          </button>
                        );
                      })}
                    </div>
                  </section>
                );
              })}
            </div>
          </section>

          <section
            aria-label="At home"
            style="flex:2 1 18rem;min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem"
          >
            <h2 style="margin:0;font-size:1.25rem">At home</h2>
            {removed !== undefined && (
              <div
                role="status"
                style={`${BOX};border:1px solid var(--cf-theme-color-border)`}
              >
                <span style="flex:1 1 8rem">{removed.name} is removed.</span>
                <cf-button variant="outline" onClick={undo(s)}>Undo</cf-button>
                <cf-button
                  variant="ghost"
                  color="neutral"
                  onClick={forget(s)}
                >
                  Delete for good
                </cf-button>
              </div>
            )}
            {medicines.map((medicine) => (
              <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.625rem;padding-bottom:0.75rem;border-bottom:1px solid var(--cf-theme-color-border)">
                <div style="display:flex;align-items:center;gap:0.5rem">
                  <div style="flex:1;min-width:0;display:grid">
                    <strong>{medicine.name}</strong>
                    <span style={MUTED}>
                      {medicine.left === undefined
                        ? ""
                        : `${medicine.left} left, `}
                      {lasts(medicine)}
                    </span>
                  </div>
                  <cf-button
                    variant="ghost"
                    aria-label={`Change ${medicine.name}`}
                    onClick={() => select(s)({ medicine })}
                  >
                    Change
                  </cf-button>
                </div>
                <div style={TRACK}>
                  <div
                    style={supplyStyle(supplyShare(medicine), isLow(medicine))}
                  />
                </div>
                {s.selected === medicine && (
                  <div
                    role="group"
                    aria-label={`Fields of ${medicine.name}`}
                    style="display:grid;grid-template-columns:repeat(2, minmax(0, 1fr));gap:0.75rem;padding:0.5rem 0"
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
                          aria-label={`Take it: ${time}`}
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
                      <cf-button onClick={close(s)}>Done</cf-button>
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
