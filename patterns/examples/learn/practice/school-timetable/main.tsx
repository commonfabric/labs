/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The week of one child at school. A board says which lesson is on or comes
 * next. Below it are the timetable and a list of what goes into the bag for the
 * next school day. A press on a lesson changes it, for every week or for one
 * date, and a press on a day marks it as free. The bag follows such changes:
 * with swimming instead of music, it needs the swimsuit and not the recorder.
 *
 * Practice for level 4. Uses what 07, 08, 09, 13 and 20 show, and the time zone
 * of `medicines`. `clock.ts` has the days and times, `plan.ts` the starting rows
 * and the calculations, and `actions.ts` the handlers.
 *
 * A page cannot find out where it is, so somebody has to choose the time zone of
 * the school. The board says which town that is. It can be five minutes late. Weeks go from Monday to
 * Friday. The page cannot tell a parent from a child: everybody who may write
 * here can change the timetable. A second child needs a page of their own.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  addPeriod,
  addThing,
  askTime,
  askWhat,
  chooseDaily,
  chooseOnce,
  close,
  move,
  open,
  pack,
  removePeriod,
  removeThing,
  rename,
  setDaysOff,
  setLesson,
  setNote,
  setTime,
  show,
  startEmpty,
  type State,
  tidySubjects,
  turn,
} from "./actions.ts";
import { Bag } from "./bag.tsx";
import { Board } from "./board.tsx";
import {
  clockIn,
  clockText,
  dateName,
  dateNumber,
  dayName,
  schoolWeek,
  weekdayName,
  weekName,
} from "./clock.ts";
import { Coming } from "./coming.tsx";
import { Editor } from "./editor.tsx";
import {
  bagDay,
  changeLine,
  dayOff,
  hintFor,
  isChanged,
  isNeeded,
  isOn,
  lessonOn,
  lessonsOn,
  momentOf,
  reason,
  weekText,
} from "./plan.ts";
import { Settings } from "./settings.tsx";
import {
  boxStyle,
  cellStyle,
  choiceStyle,
  COLUMNS,
  dayStyle,
  HEADING,
  LINE,
  NOTICE,
  PAGE,
  PART,
  RIGHT,
  ROW,
  THING_LINE,
  thingStyle,
  TIME,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { time }) => {
  const role = myRole();
  const canChange = role === "owner" || role === "writer";
  const clock = clockIn(s.zone, time({ minutes: 5 }));
  const today = clock.day;
  const periods = s.periods.toSorted((a, b) =>
    a.from < b.from ? -1 : a.from > b.from ? 1 : 0
  );
  const packDay = bagDay(periods, s.changes, clock);
  const moment = momentOf(periods, s.changes, clock, packDay);

  const lessons = packDay === undefined
    ? []
    : lessonsOn(periods, s.changes, packDay);
  const needed = s.things.filter((t) => isNeeded(t, packDay, lessons));
  const packed = needed.filter((t) => t.packedFor === packDay).length;

  const monday = schoolWeek(today) + 7 * s.weeks;
  const dates = [monday, monday + 1, monday + 2, monday + 3, monday + 4];
  const week = s.changes.filter((c) => c.day >= monday && c.day < monday + 5);
  // One pass through the subjects, and not one for each lesson.
  const pictures = new Map<string, string>();
  const colors = new Map<string, number>();
  for (const subject of s.subjects) {
    pictures.set(subject.name, subject.picture);
    colors.set(subject.name, subject.color);
  }

  const dashed = week.some((c) =>
    c.period !== undefined && isChanged(c.period, c.day, week)
  );
  const hint = hintFor(s.example, periods, dashed);

  return {
    clock,
    board: `${moment.headline}. ${moment.detail}`,
    packFor: packDay === undefined ? "" : dayName(packDay, today),
    bag: needed.map((t) => ({ name: t.name, packed: t.packedFor === packDay })),
    packed,
    week: weekText(periods, week, monday),
    coming: s.changes.map(changeLine),
    periods: s.periods,
    subjects: s.subjects,
    things: s.things,
    changes: s.changes,
    setLesson: setLesson(s),
    setDaysOff: setDaysOff(s),
    setNote: setNote(s),
    setTime: setTime(s),
    addThing: addThing(s),
    pack: pack(s),
    move: move(s),
    rename: rename(s),
    addPeriod: addPeriod(s),
    removePeriod: removePeriod(s),
    tidySubjects: tidySubjects(s),
    [TITLE]: s.title,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1f5f8b", dark: "#8fd0f5" } }}>
        <div style={PAGE}>
          <Board
            title={s.title}
            headline={moment.headline}
            detail={moment.detail}
            now={clockText(s.zone, clock)}
            pictures={lessonsOn(periods, s.changes, moment.day)
              .map((name) =>
                pictures.get(name) ?? ""
              ).join(" ")}
          />

          <div style={COLUMNS}>
            <section aria-label="Timetable" style={`flex:3 1 21rem;${PART}`}>
              <div style="display:flex;align-items:center;gap:0.25rem">
                <h2 style={`flex:1;${HEADING}`}>
                  {weekName(monday)}
                </h2>
                {s.weeks > 0 && (
                  <cf-button
                    variant="ghost"
                    onClick={() => turn(s)({ weeks: 0 })}
                  >
                    This week
                  </cf-button>
                )}
                <cf-button
                  variant="outline"
                  size="icon"
                  aria-label="Week before"
                  disabled={s.weeks === 0}
                  onClick={() => turn(s)({ weeks: s.weeks - 1 })}
                >
                  ‹
                </cf-button>
                <cf-button
                  variant="outline"
                  size="icon"
                  aria-label="Week after"
                  disabled={s.weeks >= 52}
                  onClick={() => turn(s)({ weeks: s.weeks + 1 })}
                >
                  ›
                </cf-button>
              </div>

              <div style="display:grid;gap:0.25rem">
                <div style={LINE}>
                  <span />
                  {dates.map((date) => (
                    <button
                      type="button"
                      aria-label={`${weekdayName(date)}, ${dateName(date)}`}
                      disabled={!canChange}
                      style={dayStyle(
                        date === today,
                        s.openPeriod === undefined &&
                          date === s.openDay,
                      )}
                      onClick={() => open(s)({ day: date })}
                    >
                      <strong>{weekdayName(date).slice(0, 3)}</strong>
                      <span>
                        {dateNumber(date)}
                        {dayOff(week, date) !== undefined && " free"}
                      </span>
                    </button>
                  ))}
                </div>
                {periods.map((line) => (
                  <div style={LINE}>
                    <span style={TIME}>
                      <strong>{line.from}</strong>
                      <span>{line.to}</span>
                    </span>
                    {dates.map((date) => {
                      const name = lessonOn(line, date, week);
                      const isOpen = line === s.openPeriod &&
                        date === s.openDay;
                      const isNow = name !== "" && date === today &&
                        isOn(line, clock);
                      return (
                        <button
                          type="button"
                          aria-label={`${weekdayName(date)} ${line.from}, ${
                            name === "" ? "free" : name
                          }`}
                          disabled={!canChange}
                          style={cellStyle(
                            colors.get(name),
                            isChanged(line, date, week),
                            isOpen || isNow,
                          )}
                          onClick={() => open(s)({ day: date, period: line })}
                        >
                          <span aria-hidden="true" style="font-size:1.125rem">
                            {pictures.get(name) ?? ""}
                          </span>
                          {name}
                        </button>
                      );
                    })}
                  </div>
                ))}
              </div>
              {/* Below what can be pressed, so a second press hits the same. */}
              {canChange && s.openDay !== 0 && (
                <Editor
                  day={s.openDay}
                  period={s.openPeriod}
                  periods={s.periods}
                  once={s.once}
                  subjects={s.subjects}
                  changes={s.changes}
                  things={s.things}
                  removing={s.removing}
                  close={close(s)}
                  choose={chooseOnce(s)}
                  setLesson={setLesson(s)}
                  setDaysOff={setDaysOff(s)}
                  setNote={setNote(s)}
                  add={addThing(s)}
                  ask={askWhat(s)}
                  remove={removeThing(s)}
                />
              )}
              {canChange && hint !== "" && (
                <div style={NOTICE}>
                  <span style="flex:1 1 14rem">{hint}</span>
                  {s.example && (
                    <cf-button variant="outline" onClick={startEmpty(s)}>
                      Start with an empty week
                    </cf-button>
                  )}
                </div>
              )}
            </section>

            <section aria-label="Bag" style={`flex:2 1 17rem;${PART}`}>
              <Bag
                title={packDay === undefined
                  ? "The bag can rest"
                  : `Bag for ${dayName(packDay, today)}`}
                packed={packed}
                total={needed.length}
              />
              {/* "Remove" replaces a text, so a double click checks no other thing. */}
              {needed.map((thing) => (
                <div style={THING_LINE}>
                  <button
                    type="button"
                    role="checkbox"
                    aria-checked={thing.packedFor === packDay}
                    aria-label={thing.name}
                    disabled={!canChange}
                    style={thingStyle(thing.packedFor === packDay)}
                    onClick={() =>
                      pack(s)({
                        thing,
                        day: packDay ?? 0,
                        packed: thing.packedFor !== packDay,
                      })}
                  >
                    <span
                      aria-hidden="true"
                      style={boxStyle(thing.packedFor === packDay)}
                    >
                      {thing.packedFor === packDay && "✓"}
                    </span>
                    <span style="flex:1;min-width:0">{thing.name}</span>
                  </button>
                  <div style={RIGHT}>
                    {s.removing
                      ? (
                        <cf-button
                          variant="outline"
                          aria-label={`Remove ${thing.name}`}
                          onClick={() => removeThing(s)({ thing })}
                        >
                          Remove
                        </cf-button>
                      )
                      : reason(thing)}
                  </div>
                </div>
              ))}
              {canChange && packDay !== undefined && (
                <div style={PART}>
                  <cf-message-input
                    aria-label="One more thing"
                    placeholder="The signed letter"
                    buttonText="Add"
                    oncf-send={(e) =>
                      addThing(s)({
                        name: e.message,
                        day: s.daily ? undefined : packDay,
                      })}
                  />
                  <div style={ROW}>
                    {[false, true].map((daily) => (
                      <button
                        type="button"
                        aria-pressed={s.daily === daily}
                        style={choiceStyle(s.daily === daily)}
                        onClick={() => chooseDaily(s)({ daily })}
                      >
                        {daily ? "Every day" : "Only this day"}
                      </button>
                    ))}
                    {needed.length > 0 && (
                      <cf-button
                        variant="ghost"
                        color="neutral"
                        onClick={() => askWhat(s)({ removing: !s.removing })}
                      >
                        {s.removing ? "Keep them all" : "Remove a thing"}
                      </cf-button>
                    )}
                  </div>
                </div>
              )}
            </section>
          </div>

          <Coming
            changes={s.changes}
            today={today}
            canChange={canChange}
            show={show(s)}
          />

          {canChange && (
            <Settings
              title={s.title}
              zone={s.zone}
              now={clockText(s.zone, clock)}
              today={today}
              changes={s.changes}
              removing={s.removingTime}
              periods={s.periods}
              rename={rename(s)}
              move={move(s)}
              setTime={setTime(s)}
              addPeriod={addPeriod(s)}
              ask={askTime(s)}
              removePeriod={removePeriod(s)}
              tidySubjects={tidySubjects(s)}
            />
          )}
        </div>
      </cf-theme>
    ),
  };
});
