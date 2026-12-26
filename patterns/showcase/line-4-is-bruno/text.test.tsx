import { test } from "@commonfabric/pattern-language/test";

import Text from "./text.fixture.tsx";

export const rows = test("reads the usual ways to write a date", (t) => {
  const carmen = t.owner("Carmen");
  const pasted = Text({
    text:
      "2026-01-03 Ice rink\n14/03/2026 19:30 Fallas with Amparo\nSaturday, March 21, 2026, 10:00 - 11:30 Choir\n24 de junio de 2026: Hogueras\nsáb 8 ago Eclipse picnic\nDec 24 Dinner",
  });
  return [
    carmen.sees(pasted.events, [
      { date: "2026-01-03", name: "Ice rink" },
      { date: "2026-03-14", name: "Fallas with Amparo" },
      { date: "2026-03-21", name: "Choir" },
      { date: "2026-06-24", name: "Hogueras" },
      { date: "2026-08-08", name: "Eclipse picnic" },
      { date: "2026-12-24", name: "Dinner" },
    ]),
    carmen.sees(pasted.unread, ""),
  ];
});

export const agenda = test("gives a row the date that stands above it", (t) => {
  const carmen = t.owner("Carmen");
  const pasted = Text({
    text: "Friday 13 February\n09:00 Dentist\n18:15 - 20:00 Climbing",
  });
  return [
    carmen.sees(pasted.events, [
      { date: "2026-02-13", name: "Dentist" },
      { date: "2026-02-13", name: "Climbing" },
    ]),
  ];
});

export const unread = test("returns the rows it cannot read", (t) => {
  const carmen = t.owner("Carmen");
  const pasted = Text({
    text: "call the plumber\n31/02/2026 Never\n2026-05-01 Beach",
  });
  return [
    carmen.sees(pasted.events, [{ date: "2026-05-01", name: "Beach" }]),
    carmen.sees(pasted.unread, "call the plumber\n31/02/2026 Never"),
  ];
});

export const file = test("reads an iCalendar file", (t) => {
  const carmen = t.owner("Carmen");
  const pasted = Text({
    text:
      "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;TZID=Europe/Madrid:20260418T190000\r\nSUMMARY:Roller disco\\, again\r\nDESCRIPTION:Bring the\r\n  knee pads\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20260419\r\nEND:VEVENT\r\nEND:VCALENDAR",
  });
  return [
    carmen.sees(pasted.events, [
      {
        date: "2026-04-18",
        name: "Roller disco, again",
        note: "Bring the knee pads",
      },
    ]),
    carmen.sees(pasted.unread, "An event without a name"),
  ];
});

export const small = test("reads a calendar file in lower case", (t) => {
  const carmen = t.owner("Carmen");
  const pasted = Text({
    text:
      "begin:vcalendar\nbegin:vevent\ndtstart;value=date:20260418\nsummary:Roller disco\nend:vevent\nend:vcalendar",
  });
  return [
    carmen.sees(pasted.events, [{ date: "2026-04-18", name: "Roller disco" }]),
    carmen.sees(pasted.unread, ""),
  ];
});

export const mixed = test("reads the rows around a calendar file", (t) => {
  const carmen = t.owner("Carmen");
  const pasted = Text({
    text:
      "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20260830\nSUMMARY:Lisbon\nEND:VEVENT\nEND:VCALENDAR\n14 March: Paella\nwater the plant",
  });
  return [
    carmen.sees(pasted.events, [
      { date: "2026-08-30", name: "Lisbon" },
      { date: "2026-03-14", name: "Paella" },
    ]),
    carmen.sees(pasted.unread, "water the plant"),
  ];
});

export const line =
  test("reads the text of a line and writes the same", (t) => {
    const carmen = t.owner("Carmen");
    const given = Text({
      text:
        "4 | Bruno | orange | 2026 | Carmen\n2026-02-02 | Borrows my drill | For one shelf.\nNo service | \n2026-05-18 | The drill comes home | Clean. ¶ Suspicious.",
    });
    return [
      carmen.sees(given.stops, 2),
      carmen.sees(
        given.line,
        "4 | Bruno | orange | 2026 | Carmen\n2026-02-02 | Borrows my drill | For one shelf.\nNo service | \n2026-05-18 | The drill comes home | Clean. ¶ Suspicious.",
      ),
    ];
  });

export const impossible = test("leaves out a day that does not exist", (t) => {
  const carmen = t.owner("Carmen");
  const given = Text({
    text:
      "4 | Bruno | orange | 2026 | Carmen\n2026-02-31 | Never | \n2026-05-18 | The drill comes home | ",
  });
  return [
    carmen.sees(
      given.line,
      "4 | Bruno | orange | 2026 | Carmen\n2026-05-18 | The drill comes home | ",
    ),
  ];
});

export const days = test("counts days over a leap year", (t) => {
  const carmen = t.owner("Carmen");
  const leap = Text({ text: "2028-02-28" });
  const last = Text({ text: "2026-12-31" });
  return [
    carmen.sees(leap.next, "2028-02-29"),
    carmen.sees(last.next, "2027-01-01"),
    carmen.sees(last.day, "Thursday, December 31, 2026"),
  ];
});

export const places = test("places a day across the map", (t) => {
  const carmen = t.owner("Carmen");
  const first = Text({ text: "2026-01-01" });
  const before = Text({ text: "2025-12-31" });
  return [
    carmen.sees(first.place, "004.600%"),
    // The map begins with its year, so an earlier day is nowhere on it.
    carmen.sees(before.place, "-50.000%"),
  ];
});
