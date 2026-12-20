/** Reading progress, optional ratings, and edits through the form. */

import { control, field, test } from "@commonfabric/pattern-language/test";

import ReadingItemDetail from "./reading-item-detail.tsx";

/** The reader can revisit any status and clear both rating and notes. */
export const progress = test("edits a book through its public verbs", (t) => {
  const owner = t.owner("Ada");
  const item = ReadingItemDetail({
    title: "Test Book",
    author: "Test Author",
    type: "book",
  });
  return [
    owner.sees(item.title, "Test Book"),
    owner.sees(item.author, "Test Author"),
    owner.sees(item.type, "book"),
    owner.sees(item.status, "want"),
    owner.sees(item.rating, undefined),
    owner.sees(item.notes, ""),
    owner.sends(item.setStatus, { status: "reading" }),
    owner.sees(item.status, "reading"),
    owner.sends(item.setStatus, { status: "finished" }),
    owner.sees(item.status, "finished"),
    owner.sends(item.setRating, { rating: 5 }),
    owner.sees(item.rating, 5),
    owner.sends(item.setRating, { rating: 3 }),
    owner.sees(item.rating, 3),
    owner.sends(item.setRating, {}),
    owner.sees(item.rating, undefined),
    owner.sends(item.setNotes, { notes: "Great read, highly recommend!" }),
    owner.sees(item.notes, "Great read, highly recommend!"),
    owner.sends(item.setNotes, {
      notes: "Updated: Even better on second read.",
    }),
    owner.sees(item.notes, "Updated: Even better on second read."),
    owner.sends(item.setNotes, { notes: "" }),
    owner.sees(item.notes, ""),
    owner.sends(item.setStatus, { status: "want" }),
    owner.sees(item.status, "want"),
    owner.sends(item.setStatus, { status: "abandoned" }),
    owner.sees(item.status, "abandoned"),
  ];
});

/** Form edits are shared, with writes limited to contributors. */
export const form =
  test("shares form edits and refuses reader updates", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const item = ReadingItemDetail({});
    return [
      owner.sees(item.name, "Reading: New Item"),
      owner.sees(item.type, "article"),
      owner.sees(item.addedAt, 0),
      owner.sees(item.finishedAt, undefined),
      writer.fills(field("Title"), "Search"),
      reader.sees(item.name, "Reading: Search"),
      writer.fills(field("Author"), "Sam"),
      writer.fills(field("URL"), "https://example.org/"),
      reader.sees(item.url, "https://example.org/"),
      writer.fills(control("combobox", "Type"), "paper"),
      reader.sees(item.type, "paper"),
      writer.fills(control("combobox", "Status"), "reading"),
      reader.sees(item.status, "reading"),
      writer.fills(control("combobox", "Rating"), "4"),
      reader.sees(item.rating, 4),
      owner.fills(control("combobox", "Rating"), ""),
      reader.sees(item.rating, undefined),
      writer.fills(field("Notes"), "Worth revisiting"),
      reader.sees(item.summary, "Search by Sam (reading) Worth revisiting"),
      reader.sends(item.setNotes, { notes: "" }).refused("policy"),
      reader.sends(item.setStatus, { status: "finished" }).refused("policy"),
      reader.sends(item.setRating, { rating: 1 }).refused("policy"),
      owner.sees(item.summary, "Search by Sam (reading) Worth revisiting"),
      owner.sees(item.rating, undefined),
    ];
  });

/** A zero star count and the epoch are both distinct from absence. */
export const seeded =
  test("clears a seeded rating independently of the completion time", (t) => {
    const owner = t.owner("Ada");
    const item = ReadingItemDetail({
      title: "Talk",
      type: "video",
      status: "finished",
      addedAt: 123,
      ratings: [0],
      completions: [0],
    });
    return [
      owner.sees(item.type, "video"),
      owner.sees(item.status, "finished"),
      owner.sees(item.addedAt, 123),
      owner.sees(item.rating, 0),
      owner.sees(item.finishedAt, 0),
      owner.sends(item.setStatus, { status: "invalid" }),
      owner.sees(item.status, "finished"),
      owner.fills(control("combobox", "Type"), "invalid"),
      owner.sees(item.type, "video"),
      owner.fills(control("combobox", "Rating"), "invalid"),
      owner.sees(item.rating, 0),
      owner.sends(item.setRating, {}),
      owner.sees(item.rating, undefined),
      owner.sees(item.finishedAt, 0),
    ];
  });

/** The most recent completion and the full notes survive summary truncation. */
export const excerpt =
  test("keeps full notes and limits their excerpt to 150 characters", (t) => {
    const owner = t.owner("Ada");
    const item = ReadingItemDetail({
      title: "Demo",
      notes:
        "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789!",
      ratings: [3],
      completions: [123, 456],
    });
    return [
      owner.sees(item.finishedAt, 456),
      owner.sees(item.rating, 3),
      owner.sees(
        item.summary,
        "Demo (want) 012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789",
      ),
      owner.sees(
        item.notes,
        "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789!",
      ),
      owner.fills(field("Notes"), ""),
      owner.sees(item.summary, "Demo (want)"),
    ];
  });
