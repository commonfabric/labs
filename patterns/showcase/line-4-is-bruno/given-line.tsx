/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One line in a space of its own, for the two people who keep it.
 *
 * The network that gives a line binds `timetable` to the text of that line, and
 * nothing else of the network reaches this space. The page shows who gave which
 * line until the other person presses "Open the line", which makes a row for
 * each stop. The network reads `laterStops` and `laterWords` to draw what was
 * added since.
 *
 * The runtime says who the two people are. The one who gave the line made this
 * space and owns it. The other one signs `keepers` by opening the line, and
 * from then on the name of the line belongs to a person with a profile.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { long, short, yearOf } from "./calendar.ts";
import { strong } from "./colors.ts";
import { leaderBox, markBox } from "./geometry.ts";
import {
  addGivenStop,
  explainClosure,
  keepNetwork,
  moveGivenStop,
  noteGivenStop,
  openGivenStop,
  openLine,
  photographGivenStop,
  removeGivenStop,
  renameGivenStop,
  restoreGivenStop,
  setGivenDate,
  setGivenName,
  setMapName,
  signLine,
  writeAbout,
} from "./given-handlers.ts";
import type { GivenState } from "./given-state.ts";
import {
  explainedLater,
  GIVEN_HEIGHT,
  GIVEN_TRACK,
  givenClosedFor,
  givenPlateStyle,
  givenSide,
  givenStationStyle,
  givenText,
  givenTrackStyle,
  LATER_STOPS,
  LATER_WORDS,
  laterStops,
  laterWords,
} from "./given-words.ts";
import { monthName, MONTHS_STYLE, monthStyle } from "./layout.ts";
import { shownName } from "./people.ts";
import { Pair } from "./person.tsx";
import {
  BUTTON,
  FIELD,
  FONT,
  HEADING,
  LABEL,
  PLATE,
  PRIMARY,
  QUIET,
  WAITING,
} from "./styles.ts";
import { count } from "./words.ts";

/** The input id of `start` in `blank-network.tsx`, from its lock. */
const START_INPUT = 1772117192;

const STATION =
  "background-color:transparent;border:0;margin:0;min-height:0;color:#14213d;font-family:inherit;font-size:inherit;line-height:inherit;font-weight:600;cursor:pointer";

export default pattern((s: PatternState<GivenState>, { viewer }) => {
  const { open, year, removed } = s;
  // Before the line is open, its number and names are only in the text.
  const gift = (s.timetable.split("\n").at(0) ?? "").split("|");
  const closed = !s.opened && s.timetable !== "";
  const number = closed ? (gift.at(0) ?? "").trim() : `${s.number}`;
  const name = closed ? (gift.at(1) ?? "").trim() : s.name;
  const giver = closed ? (gift.at(4) ?? "").trim() : s.giver;
  const mine = myRole() === "owner";
  const theirs = mine ? "your" : `${giver}'s`;
  const own = shownName(s.profile, viewer);
  const signed = s.keepers.find((keeper) => keeper.principal === viewer);
  const keeper = s.keepers.at(0);
  // The line's name stands for a person who has no profile.
  const kept = (keeper?.name ?? "") === "" ? name : keeper?.name ?? "";
  const mapName = own !== "" ? own : s.mapName === "" ? name : s.mapName;
  const explained = explainedLater(s.stops, s.timetable).length;
  const color = strong(closed ? (gift.at(2) ?? "").trim() : s.color);

  return {
    laterStops: laterStops(s.stops, year),
    laterWords: laterWords(s.stops, s.timetable, year),
    added: s.stops.filter((stop) => stop.origin === "").length,
    explained,
    keeper: keeper?.principal,
    keeperName: kept,
    [TITLE]: number === "0" ? "An empty line" : `Line ${number}, ${name}`,
    [UI]: (
      <div
        style={`${FONT};margin:-24px calc(50% - 50vw) -48px;padding:26px 32px 64px;background-color:#fbfcfd;color:#14213d;font-size:17px;line-height:24px`}
      >
        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:14px 20px">
          <div
            style={`width:76px;height:76px;border-radius:12px;text-align:center;font-size:52px;line-height:76px;font-weight:700;color:#ffffff;background-color:${color}`}
          >
            {number}
          </div>
          <div>
            <h1 style="margin:0;font-size:52px;line-height:52px;font-weight:700;letter-spacing:-0.01em">
              {closed ? `Line ${number} is ${name}` : `${name} ${year}`}
            </h1>
            <p style="margin:4px 0 0;color:#55637a">
              {closed ? `A tram line from ${giver}` : `${
                count(
                  s.stops.filter((stop) => yearOf(stop.date) === year).length,
                  "stop",
                  "stops",
                )
              } on line ${number} of ${theirs} map`}
            </p>
          </div>
        </div>
        <Pair
          giver={giver}
          aboutGiver={mine ? "drew it: you" : "drew it"}
          keeper={!mine && own !== "" ? own : kept}
          aboutKeeper={keeper === undefined
            ? mine ? "has not opened it yet" : "gets it: you"
            : signed !== undefined
            ? "keeps it too: you"
            : "keeps it too"}
        />
        {mine
          ? (
            <p style="margin:14px 0 0;max-width:680px;font-size:18px;line-height:26px">
              You gave away this line and none of the others. Both of you can
              change this page. Stops added here, and what is written under “No
              service”, show on your map.
            </p>
          )
          : (
            <p style="margin:14px 0 0;max-width:680px;font-size:18px;line-height:26px">
              {giver}{" "}
              drew this line and gave it to you. The other lines of that map are
              not on this page. If one of these days is also on another line,
              this page does not know it.
            </p>
          )}
        {!mine && (signed === undefined || own !== "" && signed.name !== own) &&
          (
            <div style="margin:18px 0 0">
              {closed
                ? (
                  <button
                    type="button"
                    data-pending-group="open"
                    data-pending-text="Opening the line…"
                    onClick={openLine(s)}
                    style={PRIMARY}
                  >
                    Open the line
                  </button>
                )
                : (
                  <button
                    type="button"
                    data-pending-group="open"
                    data-pending-text="Signing…"
                    onClick={signLine(s)}
                    style={PRIMARY}
                  >
                    Sign as {mapName}
                  </button>
                )}
              <span data-pending-output="open" style={WAITING} />
              <p style="margin:8px 0 0;max-width:680px;color:#55637a">
                {own === ""
                  ? `You have no profile yet, so ${giver} will see you as ${name}, like the line. You can make a profile in Home and sign with it later.`
                  : `${giver} will see you as ${own}, the name in your profile.`}
              </p>
            </div>
          )}

        <div style="margin:22px -32px 0;border-top:3px solid #14213d;border-bottom:3px solid #14213d;background-color:#ffffff;overflow-x:auto">
          <div
            role="group"
            aria-label={`Map of line ${number}`}
            style={`position:relative;overflow:clip;min-width:1300px;height:${GIVEN_HEIGHT}px;--wide:84px;--half:42px;--dates:none;font-size:11px;line-height:12px;color:${color}`}
          >
            <div style={MONTHS_STYLE}>
              {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((month) => (
                <div style={monthStyle(month)}>
                  <div style="font-size:13px;line-height:26px;font-weight:700;letter-spacing:0.12em;text-align:center;color:#55637a">
                    {monthName(month)}
                  </div>
                </div>
              ))}
            </div>
            {closed && <div style={GIVEN_TRACK} />}
            {s.stops.map((stop) => (
              <div
                style={`${givenTrackStyle(stop, s.stops, year)};${
                  stop.closed === undefined
                    ? "background-color:currentColor"
                    : "background-color:#ffffff;border:2px solid currentColor;box-sizing:border-box"
                }`}
              />
            ))}
            {s.stops.map((stop) => {
              const side = givenSide(stop, s.stops);
              return (
                <div>
                  <button
                    type="button"
                    aria-label={`${stop.name}, ${short(stop.date)}`}
                    aria-pressed={open === stop}
                    onClick={() => openGivenStop(s)({ stop })}
                    style={`${givenStationStyle(stop, side, year)};${STATION}`}
                  >
                    <span style={leaderBox(side)} />
                    <span style={markBox(side, "none")} />
                    {stop.name}
                  </button>
                  {stop.closed !== undefined && (
                    <div
                      style={`${
                        givenPlateStyle(stop, s.stops, year)
                      };z-index:4;box-sizing:border-box;border:2px solid currentColor;border-radius:4px;background-color:#ffffff;font-size:12px;line-height:13px;font-weight:600;text-align:center`}
                    >
                      <span style="color:#14213d">
                        No service<br />
                        {givenClosedFor(stop, s.stops)}
                      </span>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>

        {/* The list below opens the same stop, perhaps out of sight. */}
        {s.stops.filter((stop) => open === stop).map((stop) => (
          <div
            role="status"
            style={`max-width:640px;margin:20px 0 0;padding:2px 0 2px 14px;border-left:8px solid ${color}`}
          >
            <strong style="display:block;font-size:24px;line-height:28px">
              {stop.name}
            </strong>
            <span style="display:block;color:#55637a">{long(stop.date)}</span>
            {stop.note !== "" && (
              <span style="display:block;margin:4px 0 0;font-size:18px;line-height:24px">
                {stop.note}
              </span>
            )}
            <span style="display:block;margin:4px 0 0;color:#55637a">
              Change it in the list below.
            </span>
          </div>
        ))}
        {removed !== undefined && (
          <p
            role="status"
            style="display:flex;align-items:center;gap:10px;margin:16px 0 0"
          >
            “{removed.name}” is off the line.
            <button type="button" onClick={restoreGivenStop(s)} style={BUTTON}>
              Put it back
            </button>
          </p>
        )}
        <div
          style={`display:${
            closed ? "none" : "grid"
          };grid-template-columns:repeat(auto-fit, minmax(300px, 1fr));gap:48px 56px;align-items:start;margin:40px auto 0;max-width:1376px`}
        >
          <section>
            <h2 style={HEADING}>
              <span
                style={`${PLATE};color:#ffffff;background-color:${color}`}
              >
                {number}
              </span>
              Every stop
            </h2>
            <p style="margin:0 0 12px;color:#55637a">
              Both of you can change it. {mine ? "Your" : theirs}{" "}
              own map shows the stops added here and what is written under “No
              service”. Other changes stay on this page.
              {explained < LATER_WORDS
                ? ""
                : ` There is room for ${LATER_WORDS} of these texts on ${theirs} map, and it shows the earliest ones.`}
            </p>
            <ol style="margin:0;padding:0">
              {s.stops.toSorted((a, b) => a.date < b.date ? -1 : 1).map((
                stop,
              ) => (
                <li style="display:block;margin:0;padding:0">
                  {stop.closed !== undefined && (
                    <div
                      style={`margin:0 0 0 72px;padding:10px 0 14px 22px;border-left:2px dashed ${color}`}
                    >
                      <p style="margin:0 0 6px;color:#55637a">
                        No service, {givenClosedFor(stop, s.stops)}
                      </p>
                      {s.closing === stop
                        ? (
                          <label style={LABEL}>
                            What happened?
                            <textarea
                              aria-label="What happened?"
                              rows={4}
                              value={stop.closed}
                              onChange={explainClosure(s)}
                              style={FIELD}
                            />
                          </label>
                        )
                        : (
                          <div>
                            {stop.closed !== "" && (
                              <p style="margin:0 0 6px;font-size:18px;line-height:25px">
                                {stop.closed}
                              </p>
                            )}
                            <button
                              type="button"
                              onClick={() => writeAbout(s)({ stop })}
                              style={BUTTON}
                            >
                              {stop.closed === ""
                                ? "Write what happened"
                                : "Change this"}
                            </button>
                          </div>
                        )}
                    </div>
                  )}
                  <button
                    type="button"
                    aria-pressed={open === stop}
                    onClick={() => openGivenStop(s)({ stop })}
                    style="display:flex;width:100%;margin:0;padding:0;min-height:32px;border:0;background-color:transparent;color:inherit;font-family:inherit;font-size:17px;line-height:22px;text-align:left;cursor:pointer"
                  >
                    <span style="display:block;flex-shrink:0;width:58px;padding:5px 0;color:#55637a;font-variant-numeric:tabular-nums">
                      {short(stop.date)}
                    </span>
                    <span
                      style={`display:block;flex-shrink:0;width:10px;margin:0 16px 0 10px;background-color:${color}`}
                    >
                      <span style="display:block;width:8px;height:8px;margin:12px 1px 0;border-radius:4px;background-color:#ffffff" />
                    </span>
                    <span style="display:block;flex:1;padding:5px 0">
                      <strong>{stop.name}</strong>
                      {stop.note !== "" && (
                        <span style="display:block;color:#33475f">
                          {stop.note}
                        </span>
                      )}
                      {stop.by !== undefined && (
                        <span style="display:block;color:#55637a">
                          Added by{" "}
                          {stop.by === keeper?.principal ? kept : giver}
                        </span>
                      )}
                    </span>
                  </button>
                  {open === stop && (
                    <div style="display:flex;flex-direction:column;gap:9px;margin:4px 0 16px;padding:14px;border:3px solid #14213d;border-radius:8px;background-color:#ffffff">
                      {stop.photo !== undefined && (
                        <img
                          src={stop.photo}
                          alt={`Photo of ${stop.name}`}
                          style="display:block;width:100%;max-height:260px;object-fit:cover"
                        />
                      )}
                      <label style={LABEL}>
                        Name
                        <input
                          aria-label="Name"
                          type="text"
                          value={stop.name}
                          onChange={renameGivenStop(s)}
                          style={FIELD}
                        />
                      </label>
                      <label style={LABEL}>
                        What happened
                        <textarea
                          aria-label="What happened"
                          rows={2}
                          value={stop.note}
                          onChange={noteGivenStop(s)}
                          style={FIELD}
                        />
                      </label>
                      <label style={LABEL}>
                        Day
                        <input
                          aria-label="Day"
                          type="date"
                          value={stop.date}
                          onChange={moveGivenStop(s)}
                          style={FIELD}
                        />
                      </label>
                      <div style="display:flex;flex-wrap:wrap;gap:0 14px">
                        <span style="flex-basis:100%">A photo of this day</span>
                        <cf-file
                          role="group"
                          aria-label="A photo of this day"
                          oncf-files={photographGivenStop(s)}
                        />
                        <button
                          type="button"
                          onClick={removeGivenStop(s)}
                          style={QUIET}
                        >
                          Remove this stop
                        </button>
                      </div>
                    </div>
                  )}
                </li>
              ))}
            </ol>
          </section>

          <section>
            <h2 style={HEADING}>
              {mine ? "A stop you forgot" : `A stop ${giver} forgot`}
            </h2>
            <div style="display:grid;grid-template-columns:150px 1fr;gap:8px">
              <label style={LABEL}>
                The day
                <input
                  aria-label="The day"
                  type="date"
                  value={s.newDate}
                  onChange={setGivenDate(s)}
                  style={FIELD}
                />
              </label>
              <label style={LABEL}>
                What to call it
                <input
                  aria-label="What to call it"
                  type="text"
                  value={s.newName}
                  onChange={setGivenName(s)}
                  style={FIELD}
                />
              </label>
            </div>
            <div style="margin:10px 0 0">
              <button
                type="button"
                data-pending-group="add"
                data-pending-text="Adding the stop…"
                onClick={addGivenStop(s)}
                style={PRIMARY}
              >
                Add the stop
              </button>
              <span data-pending-output="add" style={WAITING} />
            </div>
            <p style="margin:10px 0 0;color:#55637a">
              {s.stops.filter((stop) => stop.origin === "").length <
                  LATER_STOPS
                ? `It appears on this line and on ${theirs} map.`
                : `It appears on this line. There is no room for more new stops on ${theirs} map.`}
            </p>
          </section>

          {!mine && (
            <section>
              <h2 style={HEADING}>A map of your own</h2>
              {s.own !== undefined
                ? (
                  <p style="margin:0">
                    <a href={s.own} style="color:#14213d;font-weight:700">
                      Open your own map
                    </a>
                  </p>
                )
                : (
                  <div>
                    <p style="margin:0 0 12px">
                      Start a map that only you can read. It has one line so
                      far: line 2,{" "}
                      {giver}, with these stops. The rest of your year is yours
                      to draw. A window asks you to confirm it, and then it
                      takes a moment.
                    </p>
                    {own === "" && (
                      <label style={LABEL}>
                        The name over your map
                        <input
                          aria-label="The name over your map"
                          type="text"
                          value={mapName}
                          onChange={setMapName(s)}
                          style={FIELD}
                        />
                      </label>
                    )}
                    {s.networkRoot === ""
                      ? (
                        <p style="margin:0">
                          Maps cannot be started here yet. Whoever installed
                          this page has to add the address of an empty map to
                          it.
                        </p>
                      )
                      : (
                        <cf-space-act
                          act="create"
                          root={s.networkRoot}
                          verb="keepNetwork"
                          bindings={[{
                            id: START_INPUT,
                            value: givenText(s.stops, giver, year, mapName),
                          }]}
                          subjects={[]}
                        />
                      )}
                  </div>
                )}
            </section>
          )}
        </div>
      </div>
    ),
    keepNetwork: keepNetwork(s),
    addStop: addGivenStop(s),
    openLine: openLine(s),
    signLine: signLine(s),
  };
});
