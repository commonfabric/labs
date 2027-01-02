/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows the friends who live far away as dots around you. A dot drifts outward
 * from day to day. When it reaches the ring, it is time to call. A press on "We
 * talked" brings it back to the middle, and the line that you write then is there
 * before the next call.
 *
 * Practice for level 3. Uses what 09, 11, 12 and 13 show. `friends.ts` has the
 * examples and the calculations, `actions.ts` the handlers, `styles.ts` the look,
 * and `dates.ts` the dates.
 *
 * It has limits. The page does not remind you, you have to open it. A day begins
 * at midnight in UTC, which is the evening before in America. And everybody who
 * has access to the space of this page can read what you write about your
 * friends, and whoever may write there can change it.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  add,
  addLine,
  beginNote,
  open,
  putOff,
  remove,
  rename,
  select,
  setDay,
  setEvery,
  setNote,
  type State,
  stopWaiting,
  takeBack,
  talked,
} from "./actions.ts";
import { dateOf, dayNumber, inWords } from "./dates.ts";
import {
  daysSince,
  headline,
  lastDay,
  lastText,
  nextText,
  rhythmText,
  standingOf,
  standingText,
} from "./friends.ts";
import {
  cardStyle,
  circleStyle,
  columnStyle,
  dotStyle,
  fieldStyle,
  friendStyle,
  initials,
  labelStyle,
  mutedStyle,
  nameStyle,
  pageStyle,
  quoteStyle,
  ringTextStyle,
  rowStyle,
  shortName,
  showsName,
  sidesStyle,
  spokeStyle,
  youStyle,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dayNumber(utcDay);
  // Who is farthest out comes first, also for a screen reader.
  const board = s.friends
    .map((friend) => ({ friend, standing: standingOf(friend, today) }))
    .toSorted((a, b) => b.standing.share - a.standing.share);
  const due = board.filter((row) => row.standing.kind === "due");
  const next = board
    .filter((row) => row.standing.kind !== "due")
    .toSorted((a, b) => a.standing.left - b.standing.left)[0];
  const title = headline(due.map((row) => row.friend.name));
  const count = s.friends.length;
  const examples = s.friends.some((friend) => friend.example === true);

  // After a removal there is no card until the next press on a friend. Otherwise
  // the second press of a double click could meet "We talked" of somebody else.
  const first = s.panel === "removed"
    ? undefined
    : due[0]?.friend ?? next?.friend;
  const friend = s.selected ?? first;
  // Somebody else can remove the friend whose fields are open here.
  const panel = s.selected === undefined ? "closed" : s.panel;
  const day = friend === undefined ? undefined : lastDay(friend, today);
  const days = day === undefined ? undefined : daysSince(day, today);
  // Until the end of the next day, the card asks for a line about the call.
  const fresh = days !== undefined && days <= 1;
  const earlier = s.talks.filter((talk) =>
    talk.friend === friend && talk.note !== ""
  );
  return {
    headline: title,
    circle: board.map((row) => ({
      name: row.friend.name,
      when: standingText(row.friend, row.standing, today),
    })),
    card: friend?.name,
    note: friend?.note,
    earlier: earlier.map((talk) => talk.note),
    friends: s.friends,
    talks: s.talks,
    add: add(s),
    talked: talked(s),
    takeBack: takeBack(s),
    putOff: putOff(s),
    setEvery: setEvery(s),
    setDay: setDay(s),
    beginNote: beginNote(s),
    setNote: setNote(s),
    [TITLE]: "Keep in touch",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b3452c", dark: "#f5a58c" } }}>
        <div style={pageStyle}>
          <section aria-label="Friends" style={`flex:3 1 18rem;${columnStyle}`}>
            <header style={`${columnStyle};gap:0.25rem`}>
              <h1 style="margin:0;font-size:1.75rem;line-height:1.2">
                {title}
              </h1>
              <p role="status" style={mutedStyle}>
                {next === undefined
                  ? ""
                  : nextText(next.friend, next.standing, today)}
              </p>
              {examples && (
                <p style={mutedStyle}>
                  You see examples here until you add somebody.
                </p>
              )}
            </header>
            <div style={circleStyle}>
              <div style="line-height:0;color:var(--cf-theme-color-primary)">
                <svg viewBox="0 0 200 200" width="100%" aria-hidden="true">
                  {[99, 70, 40].map((r) => (
                    <circle
                      cx="100"
                      cy="100"
                      r={r}
                      fill="currentColor"
                      fill-opacity="0.08"
                    />
                  ))}
                  <circle
                    cx="100"
                    cy="100"
                    r="70"
                    fill="none"
                    stroke="currentColor"
                  />
                </svg>
              </div>
              <span style={ringTextStyle}>time to call</span>
              <span style={youStyle}>You</span>
              {board.map((row) => (
                <div
                  style={spokeStyle(
                    s.friends.indexOf(row.friend),
                    count,
                    row.standing.kind,
                    row.friend === friend,
                  )}
                >
                  <button
                    type="button"
                    aria-label={`${row.friend.name}, ${
                      standingText(row.friend, row.standing, today)
                    }`}
                    aria-pressed={row.friend === friend}
                    style={friendStyle(
                      s.friends.indexOf(row.friend),
                      count,
                      row.standing.share,
                    )}
                    onClick={() => select(s)({ friend: row.friend })}
                  >
                    <span
                      style={dotStyle(
                        row.standing.kind,
                        row.friend === friend,
                        count,
                      )}
                    >
                      {initials(row.friend.name)}
                    </span>
                    {showsName(
                      count,
                      row.standing.kind,
                      row.friend === friend,
                    ) && (
                      <span style={nameStyle}>
                        {shortName(row.friend.name, count)}
                      </span>
                    )}
                  </button>
                </div>
              ))}
            </div>
          </section>

          <div style={`flex:2 1 18rem;${columnStyle}`}>
            {
              /* One element for each row, so that a line which is not saved yet
              does not move to the card of the next friend. */
            }
            {board.filter((row) =>
              row.friend === friend
            ).map((
              { friend, standing },
            ) => (
              <section aria-label="Card" style={cardStyle}>
                <div style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:0.5rem">
                  <div style="flex:1 1 8rem;min-width:0">
                    <h2 style="margin:0;font-size:1.5rem">{friend.name}</h2>
                    <p style={mutedStyle}>
                      {rhythmText(friend.every)},{" "}
                      {standingText(friend, standing, today)}
                    </p>
                  </div>
                  <div style="display:flex;gap:0.25rem">
                    {
                      /* Below the fields, a double click would close them and
                      then meet "We talked", which moves there. */
                    }
                    {panel !== "closed" && (
                      <cf-button
                        onClick={() => open(s)({ friend, panel: "closed" })}
                      >
                        Done
                      </cf-button>
                    )}
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      aria-label={`Change ${friend.name}`}
                      onClick={() => open(s)({ friend, panel: "change" })}
                    >
                      Change
                    </cf-button>
                  </div>
                </div>
                <div>
                  <p style={mutedStyle}>{lastText(day, today)}</p>
                  {friend.note !== "" && (
                    <p style={quoteStyle}>{friend.note}</p>
                  )}
                </div>
                {fresh && (
                  <cf-message-input
                    aria-label="A line about this call"
                    placeholder="What did you talk about?"
                    buttonText="Save"
                    oncf-send={(e) => addLine(s)({ friend, line: e.message })}
                  />
                )}
                <div style={sidesStyle}>
                  <cf-button
                    size="lg"
                    variant={standing.kind === "due" ? "solid" : "outline"}
                    disabled={days === 0}
                    onClick={() => talked(s)({ friend })}
                  >
                    We talked
                  </cf-button>
                  {fresh && day !== undefined && (
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      onClick={() => takeBack(s)({ friend, day })}
                    >
                      Take this call back
                    </cf-button>
                  )}
                </div>
                {standing.kind !== "fine" && (
                  <div role="group" aria-label="Put off" style={rowStyle}>
                    <span style={mutedStyle}>Later:</span>
                    <cf-button
                      variant="outline"
                      color="neutral"
                      onClick={() => putOff(s)({ friend, days: 7 })}
                    >
                      In a week
                    </cf-button>
                    <cf-button
                      variant="outline"
                      color="neutral"
                      onClick={() =>
                        putOff(s)({ friend, days: 30 })}
                    >
                      In a month
                    </cf-button>
                    {standing.kind === "put off" && (
                      <cf-button
                        variant="ghost"
                        onClick={() => stopWaiting(s)({ friend })}
                      >
                        Do not wait
                      </cf-button>
                    )}
                  </div>
                )}
                {earlier.length > 0 && (
                  <section aria-label="Earlier calls" style={columnStyle}>
                    {earlier.toReversed().slice(0, 3).map((talk) => (
                      <p style={`${mutedStyle};white-space:pre-line`}>
                        {talk.day === undefined
                          ? ""
                          : inWords(dateOf(talk.day), today)}: {talk.note}
                      </p>
                    ))}
                  </section>
                )}
                {panel !== "closed" && (
                  <div style={columnStyle}>
                    <label style={labelStyle}>
                      Name
                      <input
                        aria-label="Name"
                        style={fieldStyle}
                        value={friend.name}
                        onChange={(e) => rename(s)({ friend, name: e.value })}
                      />
                    </label>
                    <label style={labelStyle}>
                      How often
                      <select
                        aria-label="How often"
                        style={fieldStyle}
                        value={String(friend.every)}
                        onChange={(e) =>
                          setEvery(s)({ friend, value: e.value })}
                      >
                        <option value="7">every week</option>
                        <option value="14">every two weeks</option>
                        <option value="30">every month</option>
                        <option value="61">every two months</option>
                        <option value="91">every three months</option>
                        <option value="182">twice a year</option>
                      </select>
                    </label>
                    <label style={labelStyle}>
                      Day of the last call
                      <input
                        aria-label="Day of the last call"
                        type="date"
                        style={fieldStyle}
                        value={s.shownDay}
                        onChange={(e) => setDay(s)({ friend, value: e.value })}
                      />
                    </label>
                    <label style={labelStyle}>
                      What you talked about
                      <cf-textarea
                        aria-label="What you talked about"
                        size="lg"
                        rows={3}
                        value={friend.note}
                        oncf-focus={() => beginNote(s)({ friend })}
                        oncf-change={(e) =>
                          setNote(s)({ friend, value: e.value })}
                      />
                    </label>
                    <div style={sidesStyle}>
                      {panel === "change" && !fresh && day !== undefined && (
                        <cf-button
                          variant="ghost"
                          color="neutral"
                          onClick={() => takeBack(s)({ friend, day })}
                        >
                          The last call did not happen
                        </cf-button>
                      )}
                      <cf-button
                        variant="ghost"
                        color="neutral"
                        onClick={() => open(s)({ friend, panel: "remove" })}
                      >
                        Remove
                      </cf-button>
                    </div>
                    {panel === "remove" && (
                      <div style={columnStyle}>
                        <p style="margin:0">
                          Remove {friend.name} and all lines about your calls?
                        </p>
                        <div style={sidesStyle}>
                          <cf-button onClick={() => remove(s)({ friend })}>
                            Yes, remove
                          </cf-button>
                          <cf-button
                            variant="outline"
                            onClick={() => open(s)({ friend, panel: "change" })}
                          >
                            Keep
                          </cf-button>
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </section>
            ))}
            {friend === undefined && count > 0 && (
              <p style={mutedStyle}>Press a friend to see the last call.</p>
            )}
            <cf-message-input
              aria-label="Name of a friend"
              placeholder="Add somebody by name"
              buttonText="Add"
              oncf-send={(e) => add(s)({ name: e.message })}
            />
          </div>
        </div>
      </cf-theme>
    ),
  };
});
