/** Exercises event edits through the public verbs and the form. */

import { field, test } from "@commonfabric/pattern-language/test";

import EventDetail from "./event-detail.tsx";

/** Each verb updates its own field and the event's description. */
export const edits =
  test("renames, reschedules and clears notes on an event", (t) => {
    const owner = t.owner("Ada");
    const item = EventDetail({
      title: "Team Meeting",
      date: "2025-03-15",
      time: "10:00",
      notes: "Weekly sync",
    });
    return [
      owner.sees(item.name, "Event: Team Meeting"),
      owner.sees(item.title, "Team Meeting"),
      owner.sees(item.date, "2025-03-15"),
      owner.sees(item.time, "10:00"),
      owner.sees(item.notes, "Weekly sync"),
      owner.sees(
        item.summary,
        "Team Meeting on 2025-03-15 at 10:00: Weekly sync",
      ),
      owner.sends(item.setTitle, { title: "Renamed Meeting" }),
      owner.sees(item.title, "Renamed Meeting"),
      owner.sees(item.name, "Event: Renamed Meeting"),
      owner.sends(item.setDate, { date: "2025-04-01" }),
      owner.sees(item.date, "2025-04-01"),
      owner.sends(item.setTime, { time: "14:30" }),
      owner.sees(item.time, "14:30"),
      owner.sends(item.setNotes, { notes: "Updated agenda items" }),
      owner.sees(item.notes, "Updated agenda items"),
      owner.sees(
        item.summary,
        "Renamed Meeting on 2025-04-01 at 14:30: Updated agenda items",
      ),
      owner.sends(item.setNotes, { notes: "" }),
      owner.sees(item.notes, ""),
      owner.sees(item.summary, "Renamed Meeting on 2025-04-01 at 14:30"),
    ];
  });

/** A writer can fill the form and readers see each committed update. */
export const form =
  test("shares form edits and refuses a reader change", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const item = EventDetail({});
    return [
      owner.sees(item.summary, ""),
      owner.sees(item.name, "Event: "),
      writer.fills(field("Title"), "Lunch"),
      reader.sees(item.name, "Event: Lunch"),
      writer.fills(field("Date"), "2025-04-02"),
      owner.sees(item.summary, "Lunch on 2025-04-02"),
      writer.fills(field("Time"), "12:00"),
      reader.sees(item.time, "12:00"),
      writer.fills(field("Notes"), "Garden"),
      reader.sees(item.summary, "Lunch on 2025-04-02 at 12:00: Garden"),
      reader.sends(item.setNotes, { notes: "" }).refused("policy"),
      owner.sees(item.notes, "Garden"),
      owner.fills(field("Notes"), ""),
      owner.fills(field("Time"), ""),
      owner.fills(field("Date"), ""),
      reader.sees(item.summary, "Lunch"),
    ];
  });

/** A time can stand alone and truncation applies only to the summary. */
export const excerpt =
  test("keeps the full notes when the summary is cut short", (t) => {
    const owner = t.owner("Ada");
    const item = EventDetail({
      title: "Call",
      time: "09:30",
      notes:
        "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789!",
    });
    return [
      owner.sees(
        item.summary,
        "Call at 09:30: 012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789",
      ),
      owner.sees(
        item.notes,
        "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789!",
      ),
      owner.sends(item.setTime, { time: "" }),
      owner.sees(
        item.summary,
        "Call: 012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789",
      ),
    ];
  });
