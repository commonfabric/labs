/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Says what a car or a bicycle needs next. A service is due after some months or
 * after some kilometers, whichever comes first. Readings of the odometer tell how
 * far the vehicle goes on a usual day, and so on which day the distance is used
 * up.
 *
 * Practice for level 3. Uses what 08, 09, 10, 11, 13 and 15 show. `care.ts` has
 * the starting rows and the calculations, `actions.ts` the handlers, and
 * `styles.ts` the look.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  add,
  ask,
  finish,
  read,
  remove,
  select,
  setAt,
  setDay,
  setEvery,
  setMonths,
  show,
  type State,
  typeKm,
  undo,
} from "./actions.ts";
import {
  dateOf,
  dateShare,
  distance,
  dueDate,
  dueOf,
  dueText,
  explain,
  inWords,
  kmShare,
  numberText,
  odometerOf,
  readKm,
  urgency,
  type Vehicle,
} from "./care.ts";
import {
  dashboardStyle,
  digit,
  digitStyle,
  fieldsStyle,
  labelStyle,
  lanesStyle,
  laneStyle,
  mutedStyle,
  needle,
  rowStyle,
  serviceStyle,
  tabStyle,
  trackStyle,
  wrapStyle,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dateOf(utcDay);
  const vehicles: Vehicle[] = ["Car", "Bicycle"];
  const readings = s.readings.filter((row) => row.vehicle === s.vehicle);
  const odometer = odometerOf(readings);
  const services = s.services
    .filter((service) => service.vehicle === s.vehicle)
    .map((service) => {
      const due = dueOf(service, odometer, today);
      const date = dueDate(service);
      return {
        service,
        name: service.name,
        due: dueText(due),
        days: urgency(due),
        byDate: due.kind === "date",
        date: date === undefined ? "" : inWords(date),
        km: service.km === undefined ? "" : distance(service.at + service.km),
        time: dateShare(service, today),
        road: kmShare(service, odometer),
      };
    })
    .toSorted((a, b) => a.days - b.days);
  const next = services[0];
  const typed = readKm(s.typed);
  // What is typed cannot be right together with readings that are higher.
  const higher = typed.kind === "amount"
    ? readings.filter((row) => row.km > typed.km).length
    : 0;
  const correction = higher === 1
    ? "Remove that reading and save"
    : `Remove ${higher} readings and save`;
  return {
    services: services.map((row) => ({
      name: row.name,
      due: row.due,
      byDate: row.byDate,
      date: row.date,
      km: row.km,
    })),
    km: odometer.km,
    readings: s.readings,
    hint: explain(typed, odometer),
    stored: s.services,
    setDay: setDay(s),
    setMonths: setMonths(s),
    [TITLE]: "Car care",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#0b5c8a", dark: "#86c9ee" } }}>
        <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.5rem 2.5rem;box-sizing:border-box;width:100%;max-width:62rem;margin:0 auto;padding:1.5rem 1rem">
          <section
            aria-label="Dashboard"
            style="flex:1 1 18rem;min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem"
          >
            <div style={dashboardStyle}>
              <div
                role="group"
                aria-label="Vehicle"
                style="display:flex;gap:0.5rem"
              >
                {vehicles.map((vehicle) => (
                  <button
                    type="button"
                    aria-pressed={vehicle === s.vehicle}
                    style={tabStyle(vehicle === s.vehicle)}
                    onClick={() => show(s)({ vehicle })}
                  >
                    {vehicle}
                  </button>
                ))}
              </div>
              {next !== undefined && (
                <svg
                  viewBox="0 0 200 112"
                  width="200"
                  height="112"
                  aria-hidden="true"
                >
                  <path
                    d="M14 100 A86 86 0 0 1 169 48"
                    fill="none"
                    stroke="#5f7282"
                    stroke-width="8"
                  />
                  <path
                    d="M171 51 A86 86 0 0 1 186 100"
                    fill="none"
                    stroke="#f0533f"
                    stroke-width="8"
                  />
                  <g transform={needle(Math.max(next.time, next.road))}>
                    <path d="M26 100 L100 96 V104Z" fill="#f7b23b" />
                  </g>
                  <circle cx="100" cy="100" r="9" fill="#eef2f5" />
                </svg>
              )}
              <h1 style="margin:0;font-size:1.25rem;line-height:1.3">
                {next === undefined ? "Nothing to do" : next.name}
              </h1>
              <span role="status">{next === undefined ? "" : next.due}</span>
              <div
                role="img"
                aria-label={`Odometer: ${distance(odometer.km)}`}
                style="display:flex;align-items:center;gap:2px"
              >
                {[100000, 10000, 1000, 100, 10, 1].map((unit) => (
                  <span style={digitStyle}>{digit(odometer.km, unit)}</span>
                ))}
                <span style="padding-left:0.25rem">km</span>
              </div>
            </div>
            <form
              role="form"
              aria-label="New reading"
              onSubmit={() =>
                read(s)({ correct: false })}
              style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem"
            >
              <div style="display:flex;gap:0.5rem">
                <input
                  aria-label="Odometer today"
                  placeholder="Odometer today"
                  value={s.typed}
                  onInput={typeKm(s)}
                  style="flex:1;min-width:0"
                />
                <cf-button onClick={() => read(s)({ correct: false })}>
                  Save
                </cf-button>
              </div>
              <span role="status" style={mutedStyle}>
                {explain(typed, odometer)}
              </span>
              {higher > 0 && (
                <span>
                  <cf-button
                    variant="outline"
                    aria-label={correction}
                    onClick={() => read(s)({ correct: true })}
                  >
                    {correction}
                  </cf-button>
                </span>
              )}
            </form>
          </section>

          <section
            aria-label="Services"
            style="flex:2 1 22rem;min-width:0;display:grid;grid-template-columns:minmax(0, 1fr)"
          >
            <p style={`margin:0;${mutedStyle}`}>
              Where there are two limits, the gray one comes later.
            </p>
            {s.last !== undefined && (
              <div role="status" style={rowStyle}>
                <span style={wrapStyle}>Done: {s.last.service.name}</span>
                <cf-button variant="ghost" onClick={undo(s)}>Undo</cf-button>
              </div>
            )}
            {services.map((row) => (
              <div style={serviceStyle}>
                <div style={rowStyle}>
                  <div style={`flex:1 1 9rem;${wrapStyle}`}>
                    <strong>{row.name}</strong>
                    <div>{row.due}</div>
                  </div>
                  <div style="display:flex;gap:0.25rem">
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      aria-label={`Change ${row.name}`}
                      aria-pressed={row.service === s.selected}
                      onClick={() =>
                        select(s)({
                          service: row.service === s.selected
                            ? undefined
                            : row.service,
                        })}
                    >
                      Change
                    </cf-button>
                    <cf-button
                      variant={row.days <= 0 ? "solid" : "outline"}
                      aria-label={`Done: ${row.name}`}
                      onClick={() => finish(s)({ service: row.service })}
                    >
                      Done
                    </cf-button>
                  </div>
                </div>
                <div style={lanesStyle}>
                  {row.date !== "" && (
                    <div>
                      {row.date}
                      <div style={trackStyle}>
                        <div
                          style={laneStyle(row.time, row.byDate, row.days)}
                        />
                      </div>
                    </div>
                  )}
                  {row.km !== "" && (
                    <div>
                      {row.km}
                      <div style={trackStyle}>
                        <div
                          style={laneStyle(row.road, !row.byDate, row.days)}
                        />
                      </div>
                    </div>
                  )}
                </div>
                {row.service === s.selected && (
                  <div style={fieldsStyle}>
                    <label style={labelStyle}>
                      Last done on
                      <input
                        aria-label="Last done on"
                        type="date"
                        value={row.service.day}
                        onChange={(e) =>
                          setDay(s)({ service: row.service, value: e.value })}
                      />
                    </label>
                    <label style={labelStyle}>
                      The odometer then
                      <input
                        aria-label="The odometer then"
                        value={String(row.service.at)}
                        onChange={(e) =>
                          setAt(s)({ service: row.service, value: e.value })}
                      />
                    </label>
                    <label style={labelStyle}>
                      Due after months
                      <input
                        aria-label="Due after months"
                        value={numberText(row.service.months)}
                        onChange={(e) =>
                          setMonths(s)({
                            service: row.service,
                            value: e.value,
                          })}
                      />
                    </label>
                    <label style={labelStyle}>
                      Due after kilometers
                      <input
                        aria-label="Due after kilometers"
                        value={numberText(row.service.km)}
                        onChange={(e) =>
                          setEvery(s)({ service: row.service, value: e.value })}
                      />
                    </label>
                    {s.asking
                      ? (
                        <div style={rowStyle}>
                          Remove it for good?
                          <cf-button
                            onClick={() => remove(s)({ service: row.service })}
                          >
                            Yes, remove it
                          </cf-button>
                          <cf-button
                            variant="outline"
                            onClick={() => ask(s)({ asking: false })}
                          >
                            Keep it
                          </cf-button>
                        </div>
                      )
                      : (
                        <div style={rowStyle}>
                          <cf-button
                            variant="ghost"
                            color="neutral"
                            onClick={() => ask(s)({ asking: true })}
                          >
                            Remove
                          </cf-button>
                        </div>
                      )}
                  </div>
                )}
              </div>
            ))}
            <div style="padding-top:1rem">
              <cf-message-input
                aria-label="Something else that returns"
                placeholder="Something else that returns"
                buttonText="Add"
                oncf-send={(e) => add(s)({ name: e.message })}
              />
            </div>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
