/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A dated event with independently editable fields and a short summary. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

/** Fields of one event, all optional at creation. */
type EventInput = {
  /** Heading shown in the calendar. */
  title: Default<string, "">;

  /** Calendar day in YYYY-MM-DD format. */
  date: Default<string, "">;

  /** Local time, empty for an untimed event. */
  time: Default<string, "">;

  /** Full text, including content beyond the summary. */
  notes: Default<string, "">;
};

/** A calendar member that can be rescheduled and edited in place. */
export interface EventDetailOutput {
  /** Display name derived from the title. */
  name: string;

  /** Heading entered by the author. */
  title: string;

  /** Scheduled calendar day. */
  date: string;

  /** Start time, empty for an untimed event. */
  time: string;

  /** Unabridged event details. */
  notes: string;

  /** Heading with schedule and up to 150 characters of notes. */
  summary: string;

  /** Renames the event. */
  setTitle: Verb<{ title: string }>;

  /** Moves the event to another day. */
  setDate: Verb<{ date: string }>;

  /** Sets or clears the start time. */
  setTime: Verb<{ time: string }>;

  /** Replaces the full notes. */
  setNotes: Verb<{ notes: string }>;
}

/** Interface shared by events in a calendar collection. */
export type EventPiece = EventDetailOutput;

const setTitle = handler<{ title: string }, EventInput>((e, s) => {
  s.title = e.title;
});
const setDate = handler<{ date: string }, EventInput>((e, s) => {
  s.date = e.date;
});
const setTime = handler<{ time: string }, EventInput>((e, s) => {
  s.time = e.time;
});
const setNotes = handler<{ notes: string }, EventInput>((e, s) => {
  s.notes = e.notes;
});

const editTitle = handler<{ value: string }, EventInput>((e, s) => {
  s.title = e.value;
});
const editDate = handler<{ value: string }, EventInput>((e, s) => {
  s.date = e.value;
});
const editTime = handler<{ value: string }, EventInput>((e, s) => {
  s.time = e.value;
});
const editNotes = handler<{ value: string }, EventInput>((e, s) => {
  s.notes = e.value;
});

/** Edits one event and summarizes the supplied fields in calendar order. */
export const EventDetail = pattern<EventInput, EventDetailOutput>(
  (s: PatternState<EventInput>) => {
    const day = s.date === "" ? "" : ` on ${s.date}`;
    const hour = s.time === "" ? "" : ` at ${s.time}`;
    const excerpt = s.notes === "" ? "" : `: ${s.notes.slice(0, 150)}`;
    return {
      name: `Event: ${s.title}`,
      title: s.title,
      date: s.date,
      time: s.time,
      notes: s.notes,
      summary: `${s.title}${day}${hour}${excerpt}`,
      setTitle: setTitle(s),
      setDate: setDate(s),
      setTime: setTime(s),
      setNotes: setNotes(s),
      [UI]: (
        <section style="display:grid;gap:1rem;padding:1rem">
          <h2>{s.title === "" ? "New Event" : s.title}</h2>
          <label>
            Title<input
              aria-label="Title"
              placeholder="Event title"
              value={s.title}
              onChange={editTitle(s)}
            />
          </label>
          <div style="display:flex;gap:1rem;flex-wrap:wrap">
            <label>
              Date<input
                type="date"
                aria-label="Date"
                value={s.date}
                onChange={editDate(s)}
              />
            </label>
            <label>
              Time<input
                type="time"
                aria-label="Time"
                value={s.time}
                onChange={editTime(s)}
              />
            </label>
          </div>
          <label style="display:grid;gap:0.5rem">
            Notes<textarea
              aria-label="Notes"
              placeholder="Add details about this event..."
              rows={6}
              value={s.notes}
              onChange={editNotes(s)}
            />
          </label>
        </section>
      ),
    };
  },
);

export default EventDetail;
