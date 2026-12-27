import { mockFile, test } from "@commonfabric/pattern-language/test";

import Given from "./given.fixture.tsx";
import Network from "./network.fixture.tsx";
import { ProfileFixture } from "./profile.fixture.tsx";

export const begins = test("begins from the text of a given line", (t) => {
  const bruno = t.owner("Bruno");
  const map = Network({
    start:
      "2 | Carmen | orange | 2026 | Bruno\n2026-02-02 | Lends me a drill | I only had one shelf.\nNo service | I called eleven times.\n2026-05-18 | I bring it back |",
  });
  return [
    bruno.sends(map.startFrom, undefined),
    bruno.sees(map.lines, [{ number: 2, name: "Carmen", color: "orange" }]),
    bruno.sees(map.stops, [
      { line: 2, date: "2026-02-02", name: "Lends me a drill" },
      {
        line: 2,
        date: "2026-05-18",
        name: "I bring it back",
        closed: "I called eleven times.",
      },
    ]),
    // Pressing again does not draw the line twice.
    bruno.sends(map.startFrom, undefined),
    bruno.sees(map.lines, (lines) => lines.length === 1),
  ];
});

export const draws = test("draws a line and its stops", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({});
  return [
    carmen.sends(map.setNewLine, { value: "Choir" }),
    carmen.sends(map.addLine, { number: 1 }),
    carmen.sends(map.recolor, { color: "teal" }),
    carmen.sends(map.renameLine, { value: "Loud choir" }),
    carmen.sees(map.lines, [{ number: 1, name: "Loud choir", color: "teal" }]),
    carmen.sends(map.setNewName, { value: "First night" }),
    carmen.sends(map.addStop, undefined).refused("handler"),
    carmen.sends(map.setNewDate, { value: "2026-03-04" }),
    carmen.sends(map.addStop, undefined),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[0],
      line: 1,
      spot: "2026-03-04 12 above",
      year: 2026,
    })),
    carmen.sends(map.renameStop, { value: "First rehearsal" }),
    carmen.sends(map.setNote, { value: "I sang the wrong part." }),
    carmen.sends(map.setDate, { value: "2026-03-05" }),
    carmen.sends(map.setDate, { value: "2026-02-30" }),
    carmen.sees(map.stops, [{
      line: 1,
      date: "2026-03-05",
      name: "First rehearsal",
      note: "I sang the wrong part.",
    }]),
    // A line with stops stays.
    carmen.sends(map.removeLine, undefined),
    carmen.sees(map.lines, (lines) => lines.length === 1),
    carmen.sends(map.removeStop, undefined),
    carmen.sees(map.stops, []),
    carmen.sends(map.restoreStop, undefined),
    carmen.sees(map.stops, [{ date: "2026-03-05", name: "First rehearsal" }]),
  ];
});

export const crosses = test("moves an interchange as one", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({
    start: "1 | Climbing | red | 2026 | Carmen\n2026-06-06 | Albarracín |",
  });
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.setNewLine, { value: "Bruno" }),
    carmen.sends(map.addLine, { number: 2 }),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[0],
      line: 1,
      spot: "2026-06-06 12 above",
      year: 2026,
    })),
    carmen.sends(map.share, { line: 2 }),
    carmen.sees(map.stops, [
      { line: 1, date: "2026-06-06", shared: 2 },
      { line: 2, date: "2026-06-06", name: "Albarracín" },
    ]),
    carmen.sends(map.setDate, { value: "2026-06-07" }),
    carmen.sees(
      map.stops,
      (stops) => stops.every((stop) => stop.date === "2026-06-07"),
    ),
    // Taking one stop away leaves an ordinary stop on the other line.
    carmen.sends(map.removeStop, undefined),
    carmen.sees(map.stops, [{ line: 2, date: "2026-06-07" }]),
  ];
});

export const rejoins =
  test("puts back the other side of an interchange", (t) => {
    const carmen = t.owner("Carmen");
    const map = Network({
      start: "1 | Climbing | red | 2026 | Carmen\n2026-06-06 | Albarracín |",
    });
    return [
      carmen.sends(map.startFrom, undefined),
      carmen.sends(map.setNewLine, { value: "Bruno" }),
      carmen.sends(map.addLine, { number: 2 }),
      carmen.sends(map.openStop, ({ read }) => ({
        stop: read(map.stops)[0],
        line: 1,
        spot: "2026-06-06 12 above",
        year: 2026,
      })),
      carmen.sends(map.share, { line: 2 }),
      carmen.sends(map.openStop, ({ read }) => ({
        stop: read(map.stops)[1],
        line: 2,
        spot: "2026-06-06 19 none",
        year: 2026,
      })),
      carmen.sends(map.removeStop, undefined),
      carmen.sees(
        map.stops,
        (stops) => stops.every((stop) => stop.shared === undefined),
      ),
      carmen.sends(map.restoreStop, undefined),
      carmen.sees(map.stops, [
        { line: 1, shared: 2, meets: "below" },
        { line: 2, date: "2026-06-06", name: "Albarracín" },
      ]),
    ];
  });

export const lacks = test("puts no stop on a line that is gone", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({
    start: "1 | Climbing | red | 2026 | Carmen\n2026-06-06 | Albarracín |",
  });
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.setNewLine, { value: "Bruno" }),
    carmen.sends(map.addLine, { number: 2 }),
    // The days found in a text go on the chosen line, which is line 2.
    carmen.sends(map.setPasted, { value: "2026-03-20 Concert" }),
    carmen.sends(map.readPasted, undefined),
    carmen.sends(map.setNewName, { value: "Paella" }),
    carmen.sends(map.setNewDate, { value: "2026-03-14" }),
    carmen.sends(map.addStop, undefined),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[1],
      line: 2,
      spot: "2026-03-14 19 above",
      year: 2026,
    })),
    carmen.sends(map.removeStop, undefined),
    carmen.sends(map.removeLine, undefined),
    carmen.sees(map.lines, (lines) => lines.length === 1),
    carmen.sends(map.restoreStop, undefined).refused("handler"),
    carmen.sends(map.takeFound, undefined).refused("handler"),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[0],
      line: 1,
      spot: "2026-06-06 12 above",
      year: 2026,
    })),
    carmen.sends(map.share, { line: 2 }),
    carmen.sees(map.stops, (stops) => stops.length === 1),
  ];
});

export const photographs = test("puts a stop back with its photo", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({
    start: "1 | Choir | teal | 2026 | Carmen\n2026-06-06 | Concert |",
  });
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[0],
      line: 1,
      spot: "2026-06-06 12 above",
      year: 2026,
    })),
    carmen.sends(map.addPhoto, {
      files: [{ name: "choir.jpg", file: mockFile("image/jpeg", "choir") }],
    }),
    carmen.sees(map.photos, 1),
    carmen.sends(map.removeStop, undefined),
    carmen.sees(map.photos, 0),
    carmen.sends(map.restoreStop, undefined),
    carmen.sees(map.photos, 1),
  ];
});

export const drops = test("drops a stop on a day of the month in view", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({
    start: "1 | Choir | teal | 2026 | Carmen\n2026-06-06 | Concert |",
  });
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.setZoom, { size: "month", month: 5, year: 2026 }),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[0],
      line: 1,
      spot: "2026-06-06 12 above",
      year: 2026,
    })),
    carmen.sends(map.dropOn, { column: 19 }),
    carmen.sees(map.stops, [{ date: "2026-06-20", name: "Concert" }]),
    // June has no column 31.
    carmen.sends(map.dropOn, { column: 30 }),
    carmen.sees(map.stops, [{ date: "2026-06-20", name: "Concert" }]),
  ];
});

export const pastes = test("finds the days in a pasted calendar", (t) => {
  const carmen = t.owner("Carmen");
  const ana = t.writer("Ana");
  const map = Network({
    start: "4 | Bruno | orange | 2026 | Carmen\n2026-01-03 | Ice rink |",
  });
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.setNewLine, { value: "Choir" }),
    carmen.sends(map.addLine, { number: 5 }),
    carmen.sends(map.setPasted, {
      value: "14 March: Paella with Bruno\nwater the plant\n2026-03-20 Concert",
    }),
    carmen.sends(map.readPasted, undefined),
    // A row that names a line goes there, and any other on the chosen line.
    carmen.sees(map.found, [
      { date: "2026-03-14", name: "Paella with Bruno", line: 4, taken: true },
      { date: "2026-03-20", name: "Concert", line: 5, taken: true },
    ]),
    carmen.sees(map.unread, "water the plant"),
    // Nobody else sees what was pasted.
    ana.sees(map.found, []),
    ana.sees(map.unread, ""),
    carmen.sends(map.toggleFound, ({ read }) => ({
      found: read(map.found)[1],
    })),
    carmen.sends(map.takeFound, undefined),
    carmen.sees(map.stops, [
      { line: 4, name: "Ice rink" },
      { line: 4, name: "Paella with Bruno", date: "2026-03-14" },
    ]),
    carmen.sees(map.found, []),
  ];
});

export const gives = test("writes only one line into a gift", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({
    start:
      "4 | Bruno | orange | 2026 | Carmen\n2026-09-21 | Drove me to the dentist | You waited.",
  });
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.setNewLine, { value: "Hospital" }),
    carmen.sends(map.addLine, { number: 5 }),
    carmen.sends(map.setNewName, { value: "First scan" }),
    carmen.sends(map.setNewDate, { value: "2026-09-21" }),
    carmen.sends(map.addStop, undefined),
    carmen.sends(map.openStop, ({ read }) => ({
      stop: read(map.stops)[1],
      line: 5,
      spot: "2026-09-21 12 above",
      year: 2026,
    })),
    carmen.sends(map.share, { line: 4 }),
    carmen.sees(map.stops, [{ line: 4 }, { line: 5, shared: 4 }]),
    carmen.sends(map.chooseLine, { line: 4 }),
    carmen.sends(map.offerLine, undefined),
    // The two lines meet on that day, and the gift does not say so.
    carmen.sees(
      map.letter,
      "4 | Bruno | orange | 2026 | Carmen\n2026-09-21 | Drove me to the dentist | You waited.",
    ),
  ];
});

export const refuses = test("keeps only a gift that was begun here", (t) => {
  const carmen = t.owner("Carmen");
  const map = Network({
    start: "4 | Bruno | orange | 2026 | Carmen\n2026-01-03 | Ice rink |",
  });
  const page = Given({});
  return [
    carmen.sends(map.startFrom, undefined),
    carmen.sends(map.chooseLine, { line: 4 }),
    carmen.sends(map.given, { root: "", subjects: [], target: page }),
    carmen.sees(map.gifts, 0),
  ];
});

export const matches = test("keeps each page with its own line", (t) => {
  const carmen = t.owner("Carmen");
  const bruno = t.writer("Bruno");
  const amparo = t.writer("Amparo");
  const map = Network({ people: [bruno, amparo] });
  const brunos = Given({});
  const amparos = Given({});
  return [
    carmen.sends(map.setNewLine, { value: "Bruno" }),
    carmen.sends(map.addLine, { number: 1 }),
    carmen.sends(map.setRecipient, ({ read }) => ({
      value: read(map.people)[0],
    })),
    // The second gift begins before the page of the first one is there.
    carmen.sends(map.setNewLine, { value: "Amparo" }),
    carmen.sends(map.addLine, { number: 2 }),
    carmen.sends(map.setRecipient, ({ read }) => ({
      value: read(map.people)[1],
    })),
    carmen.sends(map.given, ({ read }) => ({
      root: "",
      subjects: [{ role: "writer", subject: read(map.people)[0] }],
      target: brunos,
    })),
    carmen.sees(map.givenLines, [1]),
    carmen.sends(map.given, ({ read }) => ({
      root: "",
      subjects: [{ role: "writer", subject: read(map.people)[1] }],
      target: amparos,
    })),
    carmen.sees(map.givenLines, [1, 2]),
    // The next line asks again who gets it.
    carmen.sees(map.someoneGets, true),
    carmen.sends(map.offerLine, undefined),
    carmen.sees(map.someoneGets, false),
  ];
});

export const signs = test("signs a gift with the name in the profile", (t) => {
  const carmen = t.owner("Carmen");
  const card = ProfileFixture({});
  const map = Network({ profile: card });
  return [
    carmen.sends(map.setNewLine, { value: "Bruno" }),
    carmen.sends(map.addLine, { number: 1 }),
    carmen.sends(map.recolor, { color: "orange" }),
    carmen.sends(map.setNewDate, { value: "2026-01-03" }),
    carmen.sends(map.setNewName, { value: "Ice rink" }),
    carmen.sends(map.addStop, undefined),
    carmen.sends(map.offerLine, undefined),
    // Nobody gets a line that does not say who gives it.
    carmen.sees(map.letter, ""),
    carmen.sends(card.sign, { displayName: "Carmen Ruiz" }),
    carmen.sends(map.offerLine, undefined),
    carmen.sees(
      map.letter,
      "1 | Bruno | orange | 2026 | Carmen Ruiz\n2026-01-03 | Ice rink | ",
    ),
  ];
});
