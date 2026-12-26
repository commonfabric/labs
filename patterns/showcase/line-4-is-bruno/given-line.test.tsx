import { button, field, test } from "@commonfabric/pattern-language/test";

import GivenLine from "./given-line.tsx";
import { ProfileFixture } from "./profile.fixture.tsx";

export const opens = test("opens as the line it was given", (t) => {
  const carmen = t.owner("Carmen");
  const bruno = t.writer("Bruno");
  const card = ProfileFixture({});
  const line = GivenLine({
    timetable:
      "4 | Bruno | orange | 2026 | Carmen\n2026-02-02 | Borrows my drill | For one shelf.\nNo service |\n2026-05-18 | The drill comes home |",
    profile: card,
  });
  return [
    carmen.lacks(button("Open the line", line)),
    bruno.lacks(button("Borrows my drill, Feb 2", line)),
    bruno.sends(card.sign, { displayName: "Bruno Ferrer" }),
    bruno.presses(button("Open the line", line)),
    bruno.lacks(button("Open the line", line)),
    carmen.sees(line.keeperName, "Bruno Ferrer"),
    bruno.presses(button("The drill comes home, May 18", line)),
    bruno.fills(field("Name", line), "The drill comes back"),
    bruno.sees(line.added, 0),
    bruno.sees(line.explained, 0),
  ];
});

export const adds = test("sends what is new to the giver's map", (t) => {
  const carmen = t.owner("Carmen");
  const bruno = t.writer("Bruno");
  const line = GivenLine({
    timetable:
      "4 | Bruno | orange | 2026 | Carmen\n2026-02-02 | Borrows my drill | For one shelf.\nNo service |\n2026-05-18 | The drill comes home |",
  });
  return [
    bruno.presses(button("Open the line")),
    carmen.sees(line.keeperName, "Bruno"),
    bruno.fills(field("The day"), "2026-01-10"),
    bruno.fills(field("What to call it"), "You fixed my bike lamp"),
    bruno.presses(button("Add the stop")),
    bruno.sees(line.added, 1),
    bruno.presses(button("Write what happened")),
    bruno.fills(field("What happened?"), "I called eleven times."),
    bruno.sees(line.explained, 1),
  ];
});

export const knows =
  test("does not count words that came with the line", (t) => {
    const carmen = t.owner("Carmen");
    const bruno = t.writer("Bruno");
    const line = GivenLine({
      timetable:
        "4 | Bruno | orange | 2026 | Carmen\n2026-02-02 | Borrows my drill |\nNo service | I called eleven times.\n2026-05-18 | The drill comes home |",
    });
    return [
      bruno.presses(button("Open the line")),
      carmen.sees(line.explained, 0),
      bruno.presses(button("Change this")),
      bruno.fills(field("What happened?"), "My phone was in the river."),
      carmen.sees(line.explained, 1),
    ];
  });

export const signs = test("signs again once there is a profile", (t) => {
  const carmen = t.owner("Carmen");
  const bruno = t.writer("Bruno");
  const card = ProfileFixture({});
  const line = GivenLine({
    timetable: "4 | Bruno | orange | 2026 | Carmen\n2026-01-03 | Ice rink |",
    profile: card,
  });
  return [
    bruno.presses(button("Open the line", line)),
    carmen.sees(line.keeperName, "Bruno"),
    bruno.sends(card.sign, { displayName: "Bruno Ferrer" }),
    bruno.presses(button("Sign as Bruno Ferrer", line)),
    carmen.sees(line.keeperName, "Bruno Ferrer"),
    bruno.lacks(button("Sign as Bruno Ferrer", line)),
  ];
});
