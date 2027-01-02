/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The fields below the timetable, for one lesson or for one whole day. The page
 * owns what they show, and gives each handler to this part.
 */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { dateName, schoolWeek, weekdayName } from "./clock.ts";
import {
  type Change,
  dayOff,
  lessonOn,
  type Period,
  type Subject,
  type Thing,
  usual,
} from "./plan.ts";
import {
  CARD,
  chipStyle,
  choiceStyle,
  FIELD,
  freeChipStyle,
  HEADING,
  LABEL,
  ROW,
  THING_LINE,
} from "./styles.ts";

interface EditorInput {
  day: number;

  /** The lesson of that day. Without it, the fields are for the whole day. */
  period?: Period;
  once: boolean;
  subjects: Subject[];
  changes: Change[];
  things: Thing[];
  removing: boolean;
  close: Verb<void>;
  choose: Verb<{ once: boolean }>;
  setLesson: Verb<
    { period: Period; day: number; subject: string; once: boolean }
  >;
  setDaysOff: Verb<{ days: number[]; off: boolean }>;
  setNote: Verb<{ change: Change; note: string }>;
  add: Verb<{ name: string; subject?: string; day?: number }>;
  ask: Verb<{ removing: boolean }>;
  remove: Verb<{ thing: Thing }>;
}

export const Editor = pattern((p: PatternState<EditorInput>) => {
  const day = p.day;
  const period = p.period;
  const monday = schoolWeek(day);
  const off = dayOff(p.changes, day);
  const subject = period === undefined
    ? ""
    : p.once
    ? lessonOn(period, day, p.changes)
    : usual(period, day);
  const extras = p.things.filter((thing) =>
    period === undefined
      ? thing.day === day
      : subject !== "" && thing.subject === subject
  );
  return {
    [UI]: (
      <section aria-label="Change" style={CARD}>
        <div style="display:flex;align-items:center;gap:0.5rem">
          <h3 style={`flex:1;${HEADING}`}>
            {weekdayName(day)}, {dateName(day)}
            {period !== undefined && ` at ${period.from}`}
          </h3>
          <cf-button onClick={p.close}>Done</cf-button>
        </div>

        {/* Two buttons, and not one that changes, so a double click is safe. */}
        {period === undefined && (
          <div style={ROW}>
            <cf-button
              variant="outline"
              disabled={off !== undefined}
              onClick={() => p.setDaysOff({ days: [day], off: true })}
            >
              No school on this day
            </cf-button>
            <cf-button
              variant="outline"
              onClick={() =>
                p.setDaysOff({
                  days: [
                    monday,
                    monday + 1,
                    monday + 2,
                    monday + 3,
                    monday + 4,
                  ],
                  off: true,
                })}
            >
              No school all week
            </cf-button>
            <cf-button
              variant="ghost"
              disabled={off === undefined}
              onClick={() => p.setDaysOff({ days: [day], off: false })}
            >
              School after all
            </cf-button>
          </div>
        )}
        {period === undefined && off !== undefined && (
          <label style={LABEL}>
            Why there is no school
            <input
              aria-label="Why there is no school"
              placeholder="Training day"
              style={FIELD}
              value={off.note}
              onChange={(e) => p.setNote({ change: off, note: e.value })}
            />
          </label>
        )}

        {period !== undefined && (
          <div role="group" aria-label="When" style={ROW}>
            <button
              type="button"
              aria-pressed={!p.once}
              style={choiceStyle(!p.once)}
              onClick={() =>
                p.choose({ once: false })}
            >
              Every {weekdayName(day)}
            </button>
            <button
              type="button"
              aria-pressed={p.once}
              style={choiceStyle(p.once)}
              onClick={() =>
                p.choose({ once: true })}
            >
              Only on {dateName(day)}
            </button>
          </div>
        )}
        {period !== undefined && (
          <div role="group" aria-label="Lesson" style={ROW}>
            {p.subjects.map((one) => (
              <button
                type="button"
                aria-pressed={subject === one.name}
                style={chipStyle(one.color, subject === one.name)}
                onClick={() =>
                  p.setLesson({
                    period,
                    day,
                    subject: one.name,
                    once: p.once,
                  })}
              >
                {one.picture} {one.name}
              </button>
            ))}
            <button
              type="button"
              aria-pressed={subject === ""}
              style={freeChipStyle(subject === "")}
              onClick={() =>
                p.setLesson({ period, day, subject: "", once: p.once })}
            >
              No lesson
            </button>
          </div>
        )}
        {period !== undefined && (
          <cf-message-input
            aria-label="Another subject"
            placeholder="Another subject"
            buttonText="Use it"
            oncf-send={(e) =>
              p.setLesson({ period, day, subject: e.message, once: p.once })}
          />
        )}

        {(period === undefined || subject !== "") && (
          <strong>
            {period === undefined
              ? "In the bag on this day only"
              : `In the bag for ${subject}`}
          </strong>
        )}
        {extras.map((thing) => (
          <div style={THING_LINE}>
            <span style="flex:1;min-width:0">{thing.name}</span>
            {p.removing && (
              <cf-button
                variant="outline"
                aria-label={`Remove ${thing.name}`}
                onClick={() => p.remove({ thing })}
              >
                Remove
              </cf-button>
            )}
          </div>
        ))}
        {(period === undefined || subject !== "") && (
          <cf-message-input
            aria-label="Thing for the bag"
            placeholder={period === undefined
              ? "The signed letter"
              : "What does it need?"}
            buttonText="Add"
            oncf-send={(e) =>
              p.add({
                name: e.message,
                subject,
                day: period === undefined ? day : undefined,
              })}
          />
        )}
        {extras.length > 0 && (
          <div>
            <cf-button
              variant="ghost"
              color="neutral"
              onClick={() => p.ask({ removing: !p.removing })}
            >
              {p.removing ? "Keep them all" : "Remove a thing"}
            </cf-button>
          </div>
        )}
      </section>
    ),
  };
});
