/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The map of a network, and the tools that change it. */

import {
  myRole,
  type PatternState,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { short } from "./calendar.ts";
import { leaderBox, markBox } from "./geometry.ts";
import {
  addLine,
  addPhoto,
  addStop,
  allOn,
  chooseLine,
  closeStop,
  dropOn,
  forgetFound,
  given,
  letGo,
  lift,
  nextLine,
  offerLine,
  openStop,
  pan,
  readPasted,
  recolor,
  removeLine,
  removePhoto,
  removeStop,
  renameLine,
  renameStop,
  restoreStop,
  setClosed,
  setDate,
  setNewDate,
  setNewLine,
  setNewName,
  setNote,
  setPasted,
  setRecipient,
  setTool,
  setZoom,
  share,
  startFrom,
  takeFound,
  toggleClosed,
  toggleEnd,
  toggleFound,
  turnName,
} from "./handlers.ts";
import { LaterStops } from "./later.tsx";
import {
  along,
  cardRow,
  cardSpace,
  cardStyle,
  leadStyle,
  mapHeight,
  monthOn,
  numberStyle,
  placeBefore,
  plateStyle,
  ringStyle,
  spotOf,
  stationStyle,
  stopBefore,
  tailStyle,
} from "./layout.ts";
import {
  DiagramGap,
  DiagramStop,
  FoundDay,
  InView,
  Letter,
  Plate,
  ServiceReport,
  StopStory,
  Unread,
} from "./parts.tsx";
import { shownName } from "./people.ts";
import { Heading, Rider } from "./person.tsx";
import { DropDays, MapKey, Months, Sea } from "./scenery.tsx";
import type { State } from "./state.ts";
import {
  BUTTON,
  CHANGE,
  CHOICE,
  FIELD,
  FIRST_LOOK,
  FIRST_VIEW,
  FONT,
  HEADING,
  LABEL,
  NO_LINES,
  PLATE,
  PRIMARY,
  QUIET,
  STEP,
  STRIP,
  SWATCHES,
  WAITING,
} from "./styles.ts";
import { LineEnds, TrackPiece } from "./track.tsx";
import {
  between,
  busiest,
  closedDays,
  closedFor,
  count,
  meet,
  meetingsIn,
  meetingsOf,
  plates,
  stopsIn,
  whyClosed,
} from "./words.ts";

/** The input ids of `given-line.tsx`, from its lock. */
const TIMETABLE_INPUT = 40792201;
const NETWORK_INPUT = 304048154;

/** The page of a network. */
export function networkView(
  s: PatternState<State>,
  { viewer }: { viewer: Principal },
) {
  const { chosen, zoom, month, year, open, lifted, tool, removed } = s;
  // Another tab can remove the stop that is open here, so it is looked up.
  const opened = s.stops.find((stop) => stop === open);
  // Where to come closer: at the open stop, or where the view already is.
  const near = opened === undefined ? month : monthOn(opened.date, year);
  const line = s.lines.find((row) => row.number === chosen);
  const dyed = `${line?.color ?? ""}`;
  // The page looks the profile up, because it cannot give one to a part of it.
  // Each use of the name repeats the lookup, so `offerLine` has its own.
  const own = myRole() === "owner" ? shownName(s.profile, viewer) : "";
  const running = stopsIn(s.stops, year);
  const gift = s.gifts.find((row) => row.line === chosen);

  return {
    owner: s.owner,
    letter: s.letter,
    unread: s.unread,
    chooseLine: chooseLine(s),
    openStop: openStop(s),
    setZoom: setZoom(s),
    pan: pan(s),
    lift: lift(s),
    dropOn: dropOn(s),
    given: given(s),
    [TITLE]: `The lines of ${year}`,
    [UI]: (
      <div
        style={`${FONT};${NO_LINES};${
          plates(s.lines)
        };${FIRST_LOOK};${FIRST_VIEW};margin:-24px calc(50% - 50vw) -48px;padding:26px 32px 64px;background-color:#fbfcfd;color:#14213d;font-size:17px;line-height:24px`}
      >
        <div style={s.look}>
          <div style={s.view}>
            <div style="display:flex;flex-wrap:wrap;align-items:flex-end;justify-content:space-between;gap:14px 40px">
              <Heading
                owner={own === "" ? s.owner : own}
                year={year}
                stops={running}
                lines={s.lines.length}
              />
              <div
                role="group"
                aria-label="Lines"
                style="display:flex;flex-wrap:wrap;gap:4px;margin:0 -6px"
              >
                {s.lines.map((row) => (
                  <button
                    type="button"
                    aria-label={`${row.number} ${row.name}`}
                    aria-pressed={chosen === row.number}
                    onClick={() => chooseLine(s)({ line: row.number })}
                    style={`--k${row.number}:inherit;--j${row.number}:inherit;margin:0;border:0;min-height:40px;font-family:inherit;font-size:17px;font-weight:600;line-height:20px;cursor:pointer;border-radius:5px;display:flex;align-items:center;gap:8px;padding:6px 12px 6px 6px;background-color:var(--k${row.number});color:var(--j${row.number})`}
                  >
                    <Plate number={row.number} />
                    {row.name}
                  </button>
                ))}
              </div>
            </div>

            {s.gifts.map((row) => (
              <Rider
                line={row.line}
                opened={row.page.keeper === row.person}
                keeper={row.page.keeperName}
              />
            ))}

            <div style="display:flex;flex-wrap:wrap;align-items:center;gap:10px 22px;margin:18px 0 0">
              <div
                role="group"
                aria-label="How much to show"
                style="display:flex;gap:2px;padding:2px;border-radius:6px;background-color:#e6ebf2"
              >
                {["year", "season", "month"].map((size) => (
                  <button
                    type="button"
                    aria-pressed={zoom === size}
                    onClick={() => setZoom(s)({ size, month: near, year })}
                    style={`${CHOICE};--${size}:inherit;--${size}-ink:inherit;background-color:var(--${size});color:var(--${size}-ink)`}
                  >
                    {size}
                  </button>
                ))}
              </div>
              <div style="display:flex;align-items:center;gap:8px">
                <button
                  type="button"
                  aria-label={`Earlier ${zoom}`}
                  onClick={() => pan(s)({ steps: -1, year })}
                  style={STEP}
                >
                  ‹
                </button>
                <button
                  type="button"
                  aria-label={`Later ${zoom}`}
                  onClick={() => pan(s)({ steps: 1, year })}
                  style={STEP}
                >
                  ›
                </button>
                <InView zoom={zoom} month={month} year={year} />
              </div>
            </div>

            {s.lines.length === 0 && (
              <div style="margin:18px 0 22px">
                <p style="margin:0 0 10px;font-size:20px;line-height:26px">
                  This map has no lines yet.
                </p>
                {s.start !== "" && (
                  <button
                    type="button"
                    data-pending-group="begin"
                    data-pending-text="Drawing the line…"
                    onClick={startFrom(s)}
                    style={PRIMARY}
                  >
                    Begin with the line you were given
                  </button>
                )}
                <span data-pending-output="begin" style={WAITING} />
              </div>
            )}
            <div style="margin:14px -32px 0;border-top:3px solid #14213d;border-bottom:3px solid #14213d;background-color:#ffffff;overflow-x:auto">
              <div
                role="group"
                aria-label="Map"
                style={`position:relative;overflow:clip;min-width:1300px;height:${
                  mapHeight(s.lines)
                }px`}
              >
                <div
                  style={STRIP}
                >
                  <Months />

                  <Sea />

                  {s.stops.map((stop) => {
                    const from = placeBefore(stop, s.stops);
                    return from !== "" && (
                      <TrackPiece
                        from={from}
                        to={`${stop.date} ${stop.level}`}
                        year={year}
                        early={stop.shared === undefined}
                        line={stop.line}
                        closed={stop.closed !== undefined}
                      />
                    );
                  })}

                  {s.lines.map((row) => {
                    const own = along(s.stops, row.number);
                    const first = own.at(0);
                    const last = own.at(-1);
                    return first !== undefined && last !== undefined && (
                      <div>
                        <LineEnds
                          line={row.number}
                          ended={row.ended}
                          lead={leadStyle(first, row.earlier, year)}
                          tail={tailStyle(last, row.ended, year)}
                        />
                        <button
                          type="button"
                          aria-label={`Line ${row.number}, ${row.name}`}
                          onClick={() => chooseLine(s)({ line: row.number })}
                          style={`--l${row.number}:inherit;--o${row.number}:inherit;${
                            numberStyle(first, row.earlier, row.level, year)
                          };z-index:4;margin:0;padding:0;min-height:0;min-width:0;border:0;border-radius:5px;background-color:var(--l${row.number});color:var(--o${row.number});box-shadow:0 0 0 2px #ffffff;font-family:inherit;font-size:16px;line-height:24px;font-weight:700;text-align:center;cursor:pointer`}
                        >
                          {row.number}
                        </button>
                      </div>
                    );
                  })}

                  {s.gifts.map((row) => (
                    <LaterStops
                      stops={row.page.laterStops}
                      words={row.page.laterWords}
                      line={row.line}
                      level={s.lines.find((other) => other.number === row.line)
                        ?.level ?? 0}
                    />
                  ))}

                  <div style={s.ring}>
                    <div style="width:100%;height:100%;box-sizing:border-box;border:4px solid #14213d;border-radius:15px" />
                  </div>

                  {s.stops.map((stop) => {
                    const before = stop.closed === undefined
                      ? undefined
                      : stopBefore(stop, s.stops);
                    const photo = s.photos.find((entry) => entry.stop === stop);
                    return (
                      <div>
                        <button
                          type="button"
                          aria-label={`${stop.name}, line ${stop.line}, ${
                            short(stop.date)
                          }`}
                          aria-pressed={open === stop}
                          onClick={() =>
                            openStop(s)({
                              stop,
                              line: stop.line,
                              spot: spotOf(stop),
                              year,
                            })}
                          style={`${
                            stationStyle(stop, year, chosen === stop.line)
                          };--t${stop.line}:inherit;color:var(--t${stop.line});background-color:transparent;border:0;margin:0;min-height:0;font-family:inherit;font-size:inherit;line-height:inherit;font-weight:inherit;cursor:pointer`}
                        >
                          <span style={leaderBox(stop.side)} />
                          <span style={markBox(stop.side, stop.meets)} />
                          <span style="--dates:inherit;display:var(--dates);font-weight:500">
                            {stop.side === "none" ? "" : short(stop.date)}
                          </span>
                          {stop.side === "none" ? "" : stop.name}
                        </button>
                        {before !== undefined && (
                          <button
                            type="button"
                            onClick={() =>
                              openStop(s)({
                                stop,
                                line: stop.line,
                                spot: spotOf(stop),
                                year,
                              })}
                            style={`--l${stop.line}:inherit;${
                              plateStyle(before, stop, year)
                            };z-index:4;margin:0;padding:0;min-height:0;border:2px solid var(--l${stop.line});border-radius:4px;background-color:#ffffff;color:inherit;font-family:inherit;font-size:12px;line-height:13px;font-weight:600;text-align:center;cursor:pointer`}
                          >
                            No service<br />
                            {between(before.date, stop.date)}
                          </button>
                        )}
                        {open === stop && (
                          <div>
                            <cf-drag-source
                              $cell={stop}
                              type="move here"
                              oncf-drag-start={() => lift(s)({ year })}
                              oncf-drag-end={letGo(s)}
                              style={`${
                                ringStyle(spotOf(stop), year)
                              };z-index:5`}
                            >
                              <div
                                title="Drag to another day"
                                style="width:30px;height:30px;box-sizing:border-box;border:4px solid #14213d;border-radius:15px;cursor:grab"
                              />
                            </cf-drag-source>
                            <div
                              style={cardRow(stop, year, tool === "edit")}
                            >
                              <div style={cardSpace(stop, zoom, month, year)} />
                              <div
                                role="group"
                                aria-label={stop.name}
                                style={`${
                                  cardStyle(stop, year, tool === "edit")
                                };background-color:#ffffff;border:3px solid #14213d;border-radius:8px;overflow-y:auto;box-shadow:0 10px 30px rgba(20,33,61,0.22);font-size:16px;line-height:22px;font-weight:500;color:#14213d`}
                              >
                                <div
                                  style={`--b${stop.line}:inherit;--o${stop.line}:inherit;position:sticky;top:0;z-index:1;display:flex;align-items:center;gap:10px;padding:6px 6px 6px 14px;background-color:var(--b${stop.line});color:var(--o${stop.line});font-weight:700;font-size:18px`}
                                >
                                  <span>{stop.line}</span>
                                  <span style="flex:1">
                                    {s.lines.find((row) =>
                                      row.number === stop.line
                                    )
                                      ?.name}
                                  </span>
                                  <button
                                    type="button"
                                    aria-pressed={tool === "edit"}
                                    onClick={() => setTool(s)({ tool: "edit" })}
                                    style={CHANGE}
                                  >
                                    {tool === "edit" ? "Done" : "Change"}
                                  </button>
                                  <button
                                    type="button"
                                    aria-label="Close"
                                    onClick={closeStop(s)}
                                    style="margin:0;padding:0;width:36px;height:36px;min-height:0;border:0;background-color:transparent;color:inherit;font-family:inherit;font-size:24px;line-height:32px;cursor:pointer"
                                  >
                                    ×
                                  </button>
                                </div>
                                {photo !== undefined && (
                                  <img
                                    src={photo.file}
                                    alt={`Photo of ${stop.name}`}
                                    style="display:block;width:100%;height:190px;object-fit:cover"
                                  />
                                )}
                                <StopStory
                                  name={stop.name}
                                  date={stop.date}
                                  note={stop.note}
                                  drawing={stop.picture === "clio"}
                                  closed={whyClosed(stop, before)}
                                />
                                <div style="padding:0 14px 14px">
                                  {s.stops.filter((other) =>
                                    meet(other, opened)
                                  ).map((other) => (
                                    <p style="margin:9px 0 0">
                                      Change here for line {other.line}:{" "}
                                      <button
                                        type="button"
                                        onClick={() =>
                                          openStop(s)({
                                            stop: other,
                                            line: other.line,
                                            spot: spotOf(other),
                                            year,
                                          })}
                                        style="margin:0;padding:0;min-height:0;border:0;background-color:transparent;color:inherit;font-family:inherit;font-size:inherit;line-height:inherit;font-weight:700;text-decoration:underline;cursor:pointer"
                                      >
                                        {other.name}
                                      </button>
                                    </p>
                                  ))}
                                  {tool === "edit" && (
                                    <div style="display:flex;flex-direction:column;gap:9px;margin:12px 0 0">
                                      <label style={LABEL}>
                                        Name
                                        <input
                                          aria-label="Name"
                                          type="text"
                                          value={stop.name}
                                          onChange={renameStop(s)}
                                          style={FIELD}
                                        />
                                      </label>
                                      <label style={LABEL}>
                                        What happened
                                        <textarea
                                          aria-label="What happened"
                                          rows={2}
                                          value={stop.note}
                                          onChange={setNote(s)}
                                          style={FIELD}
                                        />
                                      </label>
                                      <label style={LABEL}>
                                        Day
                                        <input
                                          aria-label="Day"
                                          type="date"
                                          value={stop.date}
                                          onChange={setDate(s)}
                                          style={FIELD}
                                        />
                                      </label>
                                      {stop.closed !== undefined && (
                                        <label style={LABEL}>
                                          Why there was no service
                                          <input
                                            aria-label="Why there was no service"
                                            type="text"
                                            value={stop.closed}
                                            onChange={setClosed(s)}
                                            style={FIELD}
                                          />
                                        </label>
                                      )}
                                      <div style="display:flex;flex-wrap:wrap;gap:0 14px">
                                        <button
                                          type="button"
                                          onClick={toggleClosed(s)}
                                          style={QUIET}
                                        >
                                          {stop.closed === undefined
                                            ? "No service before this stop"
                                            : "Service ran before this stop"}
                                        </button>
                                        <button
                                          type="button"
                                          onClick={turnName(s)}
                                          style={QUIET}
                                        >
                                          Move the name
                                        </button>
                                        <span style="flex-basis:100%">
                                          A photo of this day
                                        </span>
                                        <cf-file
                                          role="group"
                                          aria-label="A photo of this day"
                                          oncf-files={addPhoto(s)}
                                        />
                                        {photo !== undefined && (
                                          <button
                                            type="button"
                                            onClick={removePhoto(s)}
                                            style={QUIET}
                                          >
                                            Remove the photo
                                          </button>
                                        )}
                                        <button
                                          type="button"
                                          onClick={removeStop(s)}
                                          style={QUIET}
                                        >
                                          Remove this stop
                                        </button>
                                      </div>
                                      <div
                                        role="group"
                                        aria-label="The line it meets here"
                                        style="display:flex;flex-wrap:wrap;align-items:center;gap:6px"
                                      >
                                        <span style={LABEL}>Meets line</span>
                                        {s.lines.filter((row) =>
                                          row.number !== opened?.line
                                        ).map((row) => (
                                          <button
                                            type="button"
                                            aria-label={`Meets line ${row.number}, ${row.name}`}
                                            aria-pressed={opened?.shared ===
                                              row.number}
                                            onClick={() =>
                                              share(s)({ line: row.number })}
                                            style={`--b${row.number}:inherit;--o${row.number}:inherit;${PLATE};margin:0;padding:0;min-height:0;box-sizing:border-box;font-family:inherit;cursor:pointer;line-height:22px;border:3px solid var(--b${row.number});${
                                              opened?.shared === row.number
                                                ? `background-color:var(--b${row.number});color:var(--o${row.number})`
                                                : "background-color:#ffffff;color:#14213d"
                                            }`}
                                          >
                                            {row.number}
                                          </button>
                                        ))}
                                      </div>
                                    </div>
                                  )}
                                </div>
                              </div>
                            </div>
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
                <div
                  style={s.columns}
                >
                  {[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    13,
                    14,
                    15,
                    16,
                    17,
                    18,
                    19,
                    20,
                    21,
                    22,
                    23,
                    24,
                    25,
                    26,
                    27,
                    28,
                    29,
                    30,
                  ].map((column) => (
                    <cf-drop-zone
                      accept="move here"
                      oncf-drop={() => dropOn(s)({ column })}
                      style="display:block;min-width:0;height:100%;overflow:hidden"
                    >
                    </cf-drop-zone>
                  ))}
                </div>
                {lifted && opened !== undefined && (
                  <DropDays
                    date={opened.date}
                    zoom={zoom}
                    month={month}
                    year={year}
                  />
                )}
                <MapKey />
              </div>
            </div>
            {removed !== undefined && (
              <p
                role="status"
                style="display:flex;align-items:center;gap:10px;margin:16px 0 0"
              >
                “{removed.name}” is off the map.
                <button type="button" onClick={restoreStop(s)} style={BUTTON}>
                  Put it back
                </button>
              </p>
            )}
            <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(300px, 1fr));gap:48px 56px;align-items:start;margin:40px auto 0;max-width:1376px">
              <section>
                {line === undefined
                  ? (
                    <ServiceReport
                      year={year}
                      stops={running}
                      busiest={busiest(s.stops, s.lines, year)}
                      meetings={meetingsIn(s.stops, year)}
                      closed={closedDays(s.stops, year)}
                    />
                  )
                  : (
                    <div>
                      <h2 style={HEADING}>
                        <Plate number={line.number} />
                        {line.name}
                      </h2>
                      {gift !== undefined && (
                        <p style="margin:0 0 14px">
                          This line has a page of its own now, which you both
                          can change. This list is the line as you drew it.
                          <a
                            href={gift.page}
                            style="display:flex;margin:6px 0 0;color:#14213d;font-weight:700"
                          >
                            Open the page of line {line.number}
                          </a>
                        </p>
                      )}
                      <ol style="margin:0;padding:0;border-top:0">
                        {s.stops.filter((stop) => stop.line === chosen)
                          .toSorted((
                            a,
                            b,
                          ) => a.date < b.date ? -1 : 1).map((stop) => (
                            <li style="display:block;margin:0;padding:0">
                              {stop.closed !== undefined && (
                                <DiagramGap
                                  line={stop.line}
                                  days={closedFor(stop, s.stops)}
                                  why={stop.closed}
                                />
                              )}
                              <button
                                type="button"
                                onClick={() =>
                                  openStop(s)({
                                    stop,
                                    line: stop.line,
                                    spot: spotOf(stop),
                                    year,
                                  })}
                                style="display:flex;width:100%;margin:0;padding:0;min-height:32px;border:0;background-color:transparent;color:inherit;font-family:inherit;font-size:17px;line-height:22px;text-align:left;cursor:pointer"
                              >
                                <DiagramStop
                                  date={stop.date}
                                  name={stop.name}
                                  line={stop.line}
                                />
                              </button>
                            </li>
                          ))}
                      </ol>
                    </div>
                  )}
              </section>

              {chosen !== 0 && gift === undefined && (
                <section>
                  <h2 style={HEADING}>Change line {chosen}</h2>
                  <div style="display:flex;flex-direction:column;gap:14px">
                    <label style={LABEL}>
                      Name of the line
                      <input
                        aria-label="Name of the line"
                        type="text"
                        value={line?.name ?? ""}
                        onChange={renameLine(s)}
                        style={FIELD}
                      />
                    </label>
                    <div
                      role="group"
                      aria-label="Color of the line"
                      style={`${SWATCHES};--${dyed}-ring:#14213d;display:flex;flex-wrap:wrap;gap:6px`}
                    >
                      {[
                        "red",
                        "orange",
                        "yellow",
                        "green",
                        "teal",
                        "blue",
                        "purple",
                        "pink",
                        "brown",
                        "slate",
                      ].map((color) => (
                        <button
                          type="button"
                          aria-label={`Make the line ${color}`}
                          aria-pressed={dyed === color}
                          onClick={() => recolor(s)({ color })}
                          style={`width:32px;height:32px;min-height:0;margin:0;padding:0;border-radius:16px;cursor:pointer;--${color}-ring:inherit;border:4px solid var(--${color}-ring);--${color}:inherit;background-color:var(--${color})`}
                        />
                      ))}
                    </div>
                    <div style="display:grid;grid-template-columns:150px 1fr;gap:8px">
                      <label style={LABEL}>
                        A day that is missing
                        <input
                          aria-label="A day that is missing"
                          type="date"
                          value={s.newDate}
                          onChange={setNewDate(s)}
                          style={FIELD}
                        />
                      </label>
                      <label style={LABEL}>
                        What to call it
                        <input
                          aria-label="What to call it"
                          type="text"
                          value={s.newName}
                          onChange={setNewName(s)}
                          style={FIELD}
                        />
                      </label>
                    </div>
                    <div style="display:flex;flex-wrap:wrap;gap:6px 14px">
                      <button
                        type="button"
                        data-pending-group="add"
                        data-pending-text="Adding…"
                        onClick={addStop(s)}
                        style={PRIMARY}
                      >
                        Add the stop
                      </button>
                      <button
                        type="button"
                        onClick={toggleEnd(s)}
                        style={QUIET}
                      >
                        {line?.ended === true
                          ? "Let the line run on"
                          : "End the line at its last stop"}
                      </button>
                      <span data-pending-output="add" style={WAITING} />
                      {s.stops.every((stop) => stop.line !== chosen) && (
                        <button
                          type="button"
                          onClick={removeLine(s)}
                          style={QUIET}
                        >
                          Remove this line
                        </button>
                      )}
                    </div>
                    {tool !== "give" && s.stops.some((stop) =>
                      stop.line === chosen
                    ) && (
                      <div>
                        <button
                          type="button"
                          onClick={offerLine(s)}
                          style={PRIMARY}
                        >
                          Give this line to someone
                        </button>
                      </div>
                    )}
                    {tool === "give" && (
                      <div style="padding:16px;border:3px solid #14213d;border-radius:8px;background-color:#ffffff">
                        <Letter
                          line={chosen}
                          possible={s.lineRoot !== ""}
                          text={s.letter}
                          meetings={meetingsOf(s.stops, chosen)}
                        />
                        {s.lineRoot !== "" && s.letter !== "" && (
                          <div style="margin:12px 0 0">
                            <label style={LABEL}>
                              Who gets it
                              <cf-principal-input
                                oncf-change={setRecipient(s)}
                              />
                            </label>
                            {s.recipient !== undefined && (
                              <cf-space-act
                                act="create"
                                root={s.lineRoot}
                                verb="given"
                                bindings={[
                                  {
                                    id: TIMETABLE_INPUT,
                                    value: s.letter,
                                  },
                                  { id: NETWORK_INPUT, value: s.networkRoot },
                                ]}
                                subjects={[{
                                  role: "writer",
                                  subject: s.recipient,
                                }]}
                              />
                            )}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                </section>
              )}

              <section>
                <h2 style={HEADING}>From your calendar</h2>
                <label style={LABEL}>
                  Paste a calendar file or a list of dates
                  <textarea
                    aria-label="Paste a calendar file or a list of dates"
                    rows={5}
                    value={s.pasted}
                    placeholder={`14 March: Paella at his mother's\nSat 6 June, Albarracín`}
                    onChange={setPasted(s)}
                    style={FIELD}
                  />
                </label>
                <div style="margin:8px 0 0">
                  <button
                    type="button"
                    data-pending-group="read"
                    data-pending-text="Reading…"
                    onClick={readPasted(s)}
                    style={PRIMARY}
                  >
                    Find the days in it
                  </button>
                  <span data-pending-output="read" style={WAITING} />
                </div>
                {s.unread !== "" && (
                  <Unread rows={s.unread.split("\n").length} />
                )}
                {s.found.length > 0 && (
                  <div style="margin:16px 0 0">
                    <ul style="margin:0;padding:0">
                      {s.found.map((entry) => (
                        <li style="display:flex;align-items:center;gap:8px;margin:0;padding:4px 0;border-bottom:1px solid #d5dbe4">
                          <button
                            type="button"
                            aria-label={entry.line === 0
                              ? `${entry.name}: goes on a new line. Choose another`
                              : `${entry.name}: goes on line ${entry.line}. Choose another`}
                            onClick={() => nextLine(s)({ found: entry })}
                            style={entry.line === 0
                              ? `${PLATE};margin:0;padding:0;min-height:0;border:2px dashed #55637a;background-color:#ffffff;color:#55637a;font-family:inherit;line-height:22px;cursor:pointer`
                              : `--b${entry.line}:inherit;--o${entry.line}:inherit;${PLATE};margin:0;padding:0;min-height:0;border:0;background-color:var(--b${entry.line});color:var(--o${entry.line});font-family:inherit;cursor:pointer`}
                          >
                            {entry.line === 0 ? "+" : String(entry.line)}
                          </button>
                          <FoundDay
                            date={entry.date}
                            name={entry.name}
                            taken={entry.taken}
                          />
                          <button
                            type="button"
                            aria-label={entry.taken
                              ? `Leave out ${entry.name}`
                              : `Take ${entry.name}`}
                            onClick={() => toggleFound(s)({ found: entry })}
                            style={QUIET}
                          >
                            {entry.taken ? "Leave out" : "Take"}
                          </button>
                        </li>
                      ))}
                    </ul>
                    {s.found.some((entry) => entry.line === 0) && (
                      <label style={`${LABEL};margin:12px 0 0`}>
                        Name of the new line
                        <input
                          aria-label="Name of the new line"
                          type="text"
                          value={s.newLine}
                          onChange={setNewLine(s)}
                          style={FIELD}
                        />
                      </label>
                    )}
                    <div style="display:flex;flex-wrap:wrap;gap:6px 14px;margin:12px 0 0">
                      <button
                        type="button"
                        onClick={takeFound(s)}
                        style={PRIMARY}
                      >
                        Put {count(
                          s.found.filter((entry) => entry.taken).length,
                          "stop",
                          "stops",
                        )} on the map
                      </button>
                      {chosen !== 0 && (
                        <button
                          type="button"
                          onClick={() => allOn(s)({ line: chosen })}
                          style={QUIET}
                        >
                          All on line {chosen}
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={forgetFound(s)}
                        style={QUIET}
                      >
                        Forget them
                      </button>
                    </div>
                  </div>
                )}
                {s.found.length === 0 && (
                  <div style="margin:26px 0 0">
                    <label style={LABEL}>
                      Or start a line with a name
                      <input
                        aria-label="Or start a line with a name"
                        type="text"
                        value={s.newLine}
                        onChange={setNewLine(s)}
                        style={FIELD}
                      />
                    </label>
                    <div style="margin:8px 0 0">
                      <button
                        type="button"
                        onClick={() => addLine(s)({ number: s.free })}
                        style={BUTTON}
                      >
                        Start the line
                      </button>
                    </div>
                  </div>
                )}
              </section>
            </div>
          </div>
        </div>
      </div>
    ),
  };
}
