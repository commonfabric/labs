/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A search for a job. The list begins with what to do next: an interview
 * tomorrow, an advertisement that closes on Friday, a company that has not
 * answered for two weeks. The picture shows each application as a path through
 * the steps.
 *
 * Practice for level 4. Uses what 08, 11, 12, 13 and 20 show, and the day where
 * the person lives from `medicines`. `hunt.ts` has the examples and says what
 * comes next, `picture.ts` draws the paths, `actions.ts` has the handlers, and
 * `styles.ts` the look.
 *
 * A new page shows examples, which go away with the first real entry. The page
 * sends no reminders, so it helps only if somebody looks at it. Everybody who has
 * access to the space of this page can read all of it, also the notes about
 * people. So give it a space of its own. It opened with 1,000 applications.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  act,
  add,
  ask,
  change,
  hide,
  move,
  remove,
  select,
  setDay,
  setLink,
  show,
  showMore,
  type State,
  undo,
} from "./actions.ts";
import {
  type Action,
  actionText,
  advice,
  canDo,
  dayIn,
  dayText,
  doneText,
  dueLabel,
  type Field,
  headline,
  hostOf,
  inWords,
  isNews,
  isSoon,
  leaf,
  orderOf,
  stepsOf,
  summary,
} from "./hunt.ts";
import { pictureOf, pictureText } from "./picture.ts";
import {
  adviceStyle,
  BODY,
  BUTTONS,
  COLUMN,
  FIELD,
  FIELDS,
  HEAD,
  LABEL,
  leafStyle,
  MAP,
  NOTICE,
  PAGE,
  rowStyle,
  SMALL,
  tabStyle,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { time }) => {
  // The page is computed again every quarter of an hour, and so it changes to
  // the new day while it is open.
  const now = time({ minutes: 15 });
  const today = dayIn(s.zone, now);
  // Of two that are equally urgent, the one that was added last comes first.
  const open = s.applications
    .filter((one) => one.closed === undefined)
    .toReversed()
    .map((one) => ({ one, order: orderOf(one, today) }))
    .toSorted((a, b) => a.order - b.order);
  const closed = s.applications
    .filter((one) => one.closed !== undefined)
    .map((one) => ({ one, order: orderOf(one, today) }))
    .toSorted((a, b) => a.order - b.order);
  const tasks = open.filter((row) => isSoon(row.order)).length;
  const later = open[tasks];
  const rows = s.closed ? closed.slice(0, s.most) : open.slice(0, s.most);
  const all = s.closed ? closed.length : open.length;
  const title = headline(
    tasks,
    open.length,
    closed.find((row) => isNews(row.one, today))?.one.company,
  );
  const picture = pictureOf(s.applications, s.selected);
  const names = ["found", "applied", "talked", "offer"];
  const actions: Action[] = [
    "applied",
    "talked",
    "offer",
    "yes",
    "asked",
    "undated",
    "closed",
    "open",
  ];
  const steps: { field: Field; label: string }[] = [
    { field: "found", label: "Found on" },
    { field: "applied", label: "Applied on" },
    { field: "talked", label: "Talked on" },
    { field: "offer", label: "Offer on" },
  ];
  return {
    title,
    open: open.map((row) => summary(row.one, today)),
    closed: closed.map((row) => summary(row.one, today)),
    picture,
    applications: s.applications,
    act: act(s),
    add: add(s),
    change: change(s),
    move: move(s),
    setDay: setDay(s),
    setLink: setLink(s),
    [TITLE]: "Job hunt",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#9a4312", dark: "#f3ad83" } }}>
        <div style={PAGE}>
          <section aria-label="What to do" style={`flex:3 1 21rem;${COLUMN}`}>
            <header style="display:grid;gap:0.25rem">
              <h1 style="margin:0;font-size:1.75rem;line-height:1.2;overflow-wrap:anywhere">
                {title}
              </h1>
              <label style={SMALL}>
                {inWords(today)} in{" "}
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
                  <option value="Asia/Singapore">Singapore</option>
                  <option value="Asia/Tokyo">Tokyo</option>
                  <option value="Australia/Sydney">Sydney</option>
                  <option value="Pacific/Auckland">Auckland</option>
                </select>
              </label>
            </header>
            <cf-message-input
              aria-label="Name of a company"
              placeholder="Add a company"
              buttonText="Add"
              oncf-send={(e) => add(s)({ company: e.message })}
            />
            {s.applications.some((one) => one.example === true) && (
              <p style={SMALL}>
                These are examples. They go away when you add a company.
              </p>
            )}
            <div role="group" aria-label="Show" style="display:flex;gap:1rem">
              {[false, true].map((closed) => (
                <button
                  type="button"
                  aria-pressed={closed === s.closed}
                  style={tabStyle(closed === s.closed)}
                  onClick={() => show(s)({ closed })}
                >
                  {closed ? "Closed" : "Open"}
                </button>
              ))}
            </div>
            <div>
              {rows.map(({ one, order }) => (
                <div>
                  {one === later?.one && (
                    <h2 style="margin:1.25rem 0 0.25rem;font-size:1rem">
                      Later
                    </h2>
                  )}
                  <div style={rowStyle(one === s.selected)}>
                    <button
                      type="button"
                      aria-label={`${one.company}: ${advice(one, today)}`}
                      aria-expanded={one === s.selected}
                      style={HEAD}
                      onClick={() =>
                        select(s)({
                          application: one === s.selected ? undefined : one,
                        })}
                    >
                      <span style={leafStyle(isSoon(order))}>
                        <span>{leaf(one, today).top}</span>
                        <strong style="font-size:1.375rem">
                          {leaf(one, today).big}
                        </strong>
                      </span>
                      <span style="flex:1;min-width:0;display:grid;overflow-wrap:anywhere">
                        <strong>{one.company}</strong>
                        <span>{one.position}</span>
                        <span style={adviceStyle(isSoon(order))}>
                          {advice(one, today)}
                        </span>
                      </span>
                      <svg
                        viewBox="0 0 52 12"
                        width="52"
                        height="12"
                        aria-hidden="true"
                      >
                        {[1, 2, 3, 4].map((step) => (
                          <circle
                            cx={step * 13 - 6}
                            cy="6"
                            r={step === stepsOf(one) ? 4.5 : 2.5}
                            fill="currentColor"
                            fill-opacity={step <= stepsOf(one) ? 1 : 0.3}
                          />
                        ))}
                      </svg>
                    </button>
                    {one === s.selected && (
                      <div style={BODY}>
                        {one.link !== "" && (
                          <a
                            href={one.link}
                            style="color:var(--cf-theme-color-primary);overflow-wrap:anywhere"
                          >
                            Advertisement at {hostOf(one.link)}
                          </a>
                        )}
                        <div style={BUTTONS}>
                          {actions.map((action) =>
                            canDo(one, action) && (
                              <cf-button
                                variant="outline"
                                aria-label={actionText(action)}
                                onClick={() =>
                                  act(s)({ application: one, action })}
                              >
                                {actionText(action)}
                              </cf-button>
                            )
                          )}
                        </div>
                        <div style={FIELDS}>
                          {one.closed === undefined && (
                            <label style={LABEL}>
                              {dueLabel(one)}
                              <input
                                aria-label={dueLabel(one)}
                                type="date"
                                style={FIELD}
                                value={dayText(one, "due", today)}
                                onChange={(e) =>
                                  setDay(s)({
                                    application: one,
                                    field: "due",
                                    value: e.value,
                                  })}
                              />
                            </label>
                          )}
                          {dueLabel(one) === "Next interview on" && (
                            <label style={LABEL}>
                              At
                              <input
                                aria-label="Time of the interview"
                                type="time"
                                style={FIELD}
                                value={one.time ?? ""}
                                onChange={(e) =>
                                  change(s)({
                                    application: one,
                                    time: e.value,
                                  })}
                              />
                            </label>
                          )}
                          <label style={LABEL}>
                            Position
                            <input
                              aria-label="Position"
                              style={FIELD}
                              value={one.position}
                              onChange={(e) =>
                                change(s)({
                                  application: one,
                                  position: e.value,
                                })}
                            />
                          </label>
                          <label style={LABEL}>
                            Link
                            <input
                              aria-label="Link"
                              placeholder="https://…"
                              style={FIELD}
                              value={one.link}
                              onChange={(e) =>
                                setLink(s)({
                                  application: one,
                                  link: e.value,
                                })}
                            />
                          </label>
                        </div>
                        <label style={LABEL}>
                          Notes
                          <textarea
                            aria-label="Notes"
                            placeholder="Whom did you talk with?"
                            rows={4}
                            style={FIELD}
                            value={one.notes}
                            onChange={(e) =>
                              change(s)({ application: one, notes: e.value })}
                          />
                        </label>
                        <details>
                          <summary style="cursor:pointer">
                            Name and dates
                          </summary>
                          <div style={`padding:0.75rem 0;${FIELDS}`}>
                            <label style={LABEL}>
                              Company
                              <input
                                aria-label="Company"
                                style={FIELD}
                                value={one.company}
                                onChange={(e) =>
                                  change(s)({
                                    application: one,
                                    company: e.value,
                                  })}
                              />
                            </label>
                            {steps.map((step) => (
                              <label style={LABEL}>
                                {step.label}
                                <input
                                  aria-label={step.label}
                                  type="date"
                                  style={FIELD}
                                  value={dayText(one, step.field, today)}
                                  onChange={(e) =>
                                    setDay(s)({
                                      application: one,
                                      field: step.field,
                                      value: e.value,
                                    })}
                                />
                              </label>
                            ))}
                          </div>
                          {canDo(one, "back") && (
                            <cf-button
                              variant="ghost"
                              onClick={() =>
                                act(s)({ application: one, action: "back" })}
                            >
                              Take back the last step
                            </cf-button>
                          )}
                          {s.asking
                            ? (
                              <div style={BUTTONS}>
                                Remove it, also from the picture?
                                <cf-button
                                  variant="outline"
                                  onClick={() => ask(s)({ asking: false })}
                                >
                                  Keep it
                                </cf-button>
                                <cf-button
                                  onClick={() =>
                                    remove(s)({ application: one })}
                                >
                                  Yes, remove it
                                </cf-button>
                              </div>
                            )
                            : (
                              <cf-button
                                variant="ghost"
                                color="neutral"
                                onClick={() => ask(s)({ asking: true })}
                              >
                                Remove
                              </cf-button>
                            )}
                        </details>
                      </div>
                    )}
                  </div>
                </div>
              ))}
            </div>
            {all === 0 && (
              <p style={SMALL}>
                {s.closed ? "Nothing is closed." : "No application is open."}
              </p>
            )}
            {all > s.most && (
              <cf-button variant="outline" onClick={showMore(s)}>
                Show more
              </cf-button>
            )}
            {
              /* It stays in sight, and it would cover the fields of an open
                row. */
            }
            {s.last !== undefined && s.selected === undefined && (
              <div role="status" style={NOTICE}>
                <span style="flex:1;min-width:0;overflow-wrap:anywhere">
                  {s.last.application.company}: {doneText(s.last.action)}
                </span>
                <cf-button variant="outline" onClick={undo(s)}>Undo</cf-button>
                <cf-button variant="ghost" onClick={hide(s)}>OK</cf-button>
              </div>
            )}
          </section>

          <section
            aria-label="The whole search"
            style={`flex:2 1 18rem;${COLUMN}`}
          >
            <h2 style="margin:0;font-size:1.25rem">The whole search</h2>
            <div style={MAP}>
              <div style="display:grid;grid-template-columns:repeat(4, minmax(0, 1fr));text-align:center">
                {names.map((name) => (
                  <div style="display:grid;font-size:0.875rem">
                    <strong style="font-size:1.5rem;line-height:1.2">
                      {picture.counts[names.indexOf(name)] ?? 0}
                    </strong>
                    {name}
                  </div>
                ))}
              </div>
              <svg
                viewBox="0 0 400 150"
                width="100%"
                role="img"
                aria-label={pictureText(picture.counts)}
              >
                <path
                  d="M50 0V150M150 0V150M250 0V150M350 0V150"
                  stroke="currentColor"
                  stroke-opacity="0.25"
                />
                <g fill="none" stroke="currentColor" stroke-linecap="round">
                  <path
                    d={picture.ended}
                    stroke-opacity="0.3"
                    stroke-width={picture.stroke}
                  />
                  <path d={picture.open} stroke-width={picture.stroke} />
                  <path d={picture.dots} stroke-width={picture.stroke * 2} />
                  <path
                    d={picture.chosen}
                    stroke-width={picture.stroke + 3}
                  />
                </g>
              </svg>
            </div>
            <p style={SMALL}>
              Each line is an application, and a dot shows where it is now. A
              pale line has ended, and it still counts for each step that it
              made.
            </p>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
