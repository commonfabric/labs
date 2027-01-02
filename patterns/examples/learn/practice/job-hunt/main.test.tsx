/**
 * Follows applications through the steps, lets days pass, and checks what the
 * page says to do next.
 *
 * The clock of a test starts on November 14, 2023, a Tuesday. That is day 19675.
 * In New York it is a quarter past five in the afternoon.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import JobHunt from "./main.tsx";

export const first = test("shows at once what it is for", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({});
  return [
    ada.sees(page.title, "4 things to do"),
    ada.sees(page.open, [
      {
        company: "Harbor Maps",
        advice: "Interview tomorrow at 10:30",
        soon: true,
      },
      {
        company: "Blue Kettle",
        advice: "You have an offer. Answer by Monday",
        soon: true,
      },
      {
        company: "Lumen Library",
        advice: "Apply. Closes on Saturday",
        soon: true,
      },
      {
        company: "Fern & Field",
        advice: "No answer for 16 days. Ask again?",
        soon: true,
      },
      { company: "City Transit", advice: "Waiting for an answer", soon: false },
      {
        company: "Oak Street Press",
        advice: "Waiting for news after the talk",
      },
    ]),
    // The examples are as new after a year.
    wait({ days: 364 }),
    ada.sees(page.open, [
      { advice: "Interview tomorrow at 10:30" },
      {},
      { advice: "Apply. Closes on Saturday" },
      {},
      {},
      {},
    ]),
  ];
});

export const path = test("follows an application to a yes", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({});
  return [
    ada.fills(field("Name of a company"), " Tide Tables "),
    ada.presses(field("Name of a company")),
    // The examples are gone, and the fields of the new one are open.
    ada.sees(page.open, [{ company: "Tide Tables", advice: "Ready to apply" }]),
    ada.fills(field("Position"), "Editor"),
    ada.fills(field("Link"), "https://tides.example/jobs/7"),
    ada.fills(field("Closes on"), "2023-11-17"),
    ada.sees(page.open, [{ advice: "Apply. Closes on Friday" }]),
    ada.presses(button("I applied")),
    ada.sees(page.open, [{ advice: "Waiting for an answer", soon: false }]),
    ada.sees(page.title, "Nothing to do right now"),
    wait({ days: 5 }),
    ada.presses(button("Tide Tables: Waiting for an answer")),
    ada.fills(field("Next interview on"), "2023-11-20"),
    ada.fills(field("Time of the interview"), "09:15"),
    ada.sees(page.open, [{ advice: "Interview tomorrow at 09:15" }]),
    wait({ days: 2 }),
    ada.sees(page.open, [{ advice: "How was the interview?", soon: true }]),
    ada.presses(button("We talked")),
    ada.sees(page.open, [{ advice: "Waiting for news after the talk" }]),
    ada.presses(button("Tide Tables: Waiting for news after the talk")),
    ada.presses(button("They made an offer")),
    ada.sees(page.open, [{ advice: "You have an offer", soon: true }]),
    ada.presses(button("Tide Tables: You have an offer")),
    ada.presses(button("I said yes")),
    ada.sees(page.title, "You said yes to Tide Tables"),
    ada.sees(page.applications, [{
      company: "Tide Tables",
      position: "Editor",
      link: "https://tides.example/jobs/7",
      found: 19675,
      applied: 19675,
      talked: 19682,
      offer: 19682,
      closed: 19682,
      yes: true,
    }]),
    wait({ days: 31 }),
    ada.sees(page.title, "What would you like to do?"),
  ];
});

export const silence = test("says when it is time to ask again", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [{
      company: "Tide Tables",
      position: "Editor",
      link: "",
      notes: "",
      found: 19660,
      applied: 19662,
    }],
  });
  return [
    ada.sees(page.open, [{ advice: "Waiting for an answer", soon: false }]),
    wait({ days: 1 }),
    ada.sees(page.open, [
      { advice: "No answer for 14 days. Ask again?", soon: true },
    ]),
    ada.presses(button("Tide Tables: No answer for 14 days. Ask again?")),
    ada.presses(button("I asked again")),
    ada.sees(page.open, [{ advice: "Waiting for an answer" }]),
    wait({ days: 14 }),
    ada.sees(page.open, [{ advice: "No answer for 14 days. Ask again?" }]),
    wait({ days: 46 }),
    ada.sees(page.open, [
      { advice: "No answer for 60 days. Close it?", soon: false },
    ]),
  ];
});

export const no = test("a no is one press and takes nothing away", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [
      {
        company: "Tide Tables",
        position: "Editor",
        link: "",
        notes: "Dana was kind.",
        found: 19660,
        applied: 19662,
        talked: 19670,
        due: 19676,
        time: "10:00",
      },
      {
        company: "Oak Street Press",
        position: "",
        link: "",
        notes: "",
        found: 19670,
      },
    ],
  });
  return [
    ada.sees(page.picture, { counts: [2, 1, 1, 0] }),
    ada.presses(button("Tide Tables: Interview tomorrow at 10:00")),
    ada.presses(button("Mark as closed")),
    ada.sees(page.open, [{ company: "Oak Street Press" }]),
    ada.sees(page.closed, [{ company: "Tide Tables", advice: "Closed today" }]),
    ada.sees(page.picture, { counts: [2, 1, 1, 0] }),
    // The second of two quick presses finds no button.
    ada.lacks(button("Mark as closed")),
    ada.presses(button("Undo")),
    ada.sees(page.open, [
      { company: "Tide Tables", advice: "Interview tomorrow at 10:00" },
      { company: "Oak Street Press" },
    ]),
    ada.lacks(button("Undo")),
    ada.presses(button("Tide Tables: Interview tomorrow at 10:00")),
    ada.presses(button("Mark as closed")),
    wait({ days: 1 }),
    ada.presses(button("Closed")),
    ada.sees(page.closed, [{ advice: "Closed yesterday" }]),
    ada.presses(button("Tide Tables: Closed yesterday")),
    ada.presses(button("Open it again")),
    ada.sees(page.closed, []),
    ada.sees(page.open, [
      { company: "Oak Street Press" },
      { company: "Tide Tables", advice: "Waiting for news after the talk" },
    ]),
  ];
});

export const order = test("puts the latest first where no day decides", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [
      { company: "New", position: "", link: "", notes: "", found: 19670 },
      { company: "Old", position: "", link: "", notes: "", found: 19600 },
      {
        company: "Friday",
        position: "",
        link: "",
        notes: "",
        found: 19600,
        due: 19678,
      },
      {
        company: "First no",
        position: "",
        link: "",
        notes: "",
        found: 1,
        closed: 19660,
      },
      {
        company: "Last no",
        position: "",
        link: "",
        notes: "",
        found: 1,
        closed: 19670,
      },
    ],
  });
  return [
    ada.sees(page.closed, [{ company: "Last no" }, { company: "First no" }]),
    ada.sees(page.open, [
      { company: "Friday" },
      { company: "New" },
      { company: "Old" },
    ]),
    ada.fills(field("Name of a company"), "A"),
    ada.presses(field("Name of a company")),
    ada.fills(field("Name of a company"), "B"),
    ada.presses(field("Name of a company")),
    ada.sees(page.open, [
      { company: "B" },
      { company: "A" },
      { company: "Friday" },
      { company: "New" },
      { company: "Old" },
    ]),
    // The line with "Undo" would cover the fields of an open row.
    ada.presses(button("I applied")),
    ada.presses(button("A: Ready to apply")),
    ada.lacks(button("Undo")),
    ada.presses(button("A: Ready to apply")),
    ada.presses(button("Undo")),
    ada.sees(page.open, [{ company: "B" }, { company: "A" }, {}, {}, {}]),
  ];
});

export const typing = test("moves a row only after it is closed", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [
      { company: "A", position: "", link: "", notes: "", found: 1, due: 19676 },
      { company: "B", position: "", link: "", notes: "", found: 1, due: 19682 },
    ],
  });
  return [
    ada.presses(button("A: Apply. Closes tomorrow")),
    // While somebody types November 29, the field sends November 22 first, which
    // is one day too far away for the things to do.
    ada.fills(field("Closes on"), "2023-11-22"),
    ada.sees(page.open, [
      { company: "A", advice: "Apply. Closes on November 22", soon: false },
      { company: "B", soon: true },
    ]),
    // The page writes no day back into the field, so the next digits are safe.
    ada.sees(field("Closes on").value, "2023-11-15"),
    ada.sees(page.title, "One thing to do"),
    ada.fills(field("Closes on"), "2023-11-29"),
    ada.sees(page.open, [{ company: "A" }, { company: "B" }]),
    ada.presses(button("A: Apply. Closes on November 29")),
    ada.sees(page.open, [{ company: "B" }, { company: "A" }]),
  ];
});

export const undoes = test("takes back each step with Undo", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [{
      company: "A",
      position: "",
      link: "",
      notes: "",
      found: 19650,
      applied: 19651,
      talked: 19652,
    }],
  });
  return [
    ada.presses(button("A: No answer for 23 days. Ask again?")),
    ada.presses(button("I asked again")),
    ada.presses(button("Undo")),
    ada.presses(button("A: No answer for 23 days. Ask again?")),
    ada.presses(button("We talked")),
    ada.presses(button("Undo")),
    ada.presses(button("A: No answer for 23 days. Ask again?")),
    ada.presses(button("They made an offer")),
    ada.presses(button("Undo")),
    ada.presses(button("A: No answer for 23 days. Ask again?")),
    ada.presses(button("They made an offer")),
    ada.presses(button("A: You have an offer")),
    ada.presses(button("I said yes")),
    ada.presses(button("Undo")),
    ada.sees(page.applications, (all) => all[0].yes === undefined),
    ada.sees(page.open, [{ advice: "You have an offer" }]),
  ];
});

export const zone = test("knows the day where the person lives", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [{
      company: "Tide Tables",
      position: "",
      link: "",
      notes: "",
      found: 19660,
      applied: 19670,
      due: 19676,
    }],
  });
  return [
    ada.sees(page.open, [{ advice: "Interview tomorrow" }]),
    ada.fills(control("combobox", "Where you are"), "Asia/Tokyo"),
    ada.sees(page.open, [{ advice: "Interview today" }]),
    ada.sends(page.move, { zone: "Mars/Olympus" }).refused("handler"),
    ada.sees(page.open, [{ advice: "Interview today" }]),
  ];
});

export const lines = test("draws a line for each application", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [
      { company: "A", position: "", link: "", notes: "", found: 1, closed: 2 },
      {
        company: "B",
        position: "",
        link: "",
        notes: "",
        found: 1,
        applied: 2,
      },
    ],
  });
  return [
    ada.sees(page.picture, {
      counts: [2, 1, 0, 0],
      open: "M0 0M0 69.5H50C100 69.5 100 75 150 75",
      ended: "M0 0M0 80.5H50C75 80.5 80 135 82 150",
      dots: "M0 0M150 75h0",
      chosen: "M0 0",
    }),
    ada.presses(button("B: No answer for 19673 days. Close it?")),
    ada.sees(page.picture, { chosen: "M0 69.5H50C100 69.5 100 75 150 75" }),
  ];
});

export const corrects = test("corrects the days of an example too", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({});
  return [
    ada.presses(button("City Transit: Waiting for an answer")),
    ada.fills(field("Applied on"), "2023-10-31"),
    ada.sees(page.applications, (all) => all[4].applied === 86),
    ada.fills(field("Next interview on"), "2023-11-16"),
    ada.sees(
      page.open,
      (rows) => rows.some((row) => row.advice === "Interview on Thursday"),
    ),
    ada.presses(button("The date is off")),
    ada.sees(
      page.open,
      (rows) =>
        rows.some((row) => row.advice === "No answer for 14 days. Ask again?"),
    ),
    ada.fills(field("Name of a company"), "Tide Tables"),
    ada.presses(field("Name of a company")),
    // The undone step of an example is gone together with the example.
    ada.presses(button("Tide Tables: Ready to apply")),
    ada.lacks(button("Undo")),
    ada.sees(page.applications, [{ company: "Tide Tables" }]),
  ];
});

export const earlier = test("writes down a step that is over already", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [{
      company: "Tide Tables",
      position: "",
      link: "",
      notes: "",
      found: 19670,
      due: 19677,
    }],
  });
  return [
    ada.presses(button("Tide Tables: Apply. Closes on Thursday")),
    ada.fills(field("Applied on"), "2023-11-12"),
    // Thursday was the last day to apply, and is no interview.
    ada.sees(page.open, [{ advice: "Waiting for an answer" }]),
    ada.sees(field("Next interview on").value, ""),
    ada.fills(field("Next interview on"), "2024-02-29"),
    ada.sees(page.open, [
      { advice: "Interview on February 29, 2024", soon: false },
    ]),
    ada.fills(field("Offer on"), "2023-11-14"),
    ada.sees(page.open, [{ advice: "You have an offer" }]),
    ada.presses(button("Take back the last step")),
    ada.sees(page.open, [{ advice: "Waiting for an answer" }]),
    ada.presses(button("OK")),
    ada.lacks(button("Undo")),
  ];
});

export const odd = test("refuses what it cannot use", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [{
      company: "Tide Tables",
      position: "",
      link: "",
      notes: "",
      found: 19670,
    }],
  });
  return [
    ada.sends(page.add, { company: "  " }).refused("handler"),
    ada.sends(page.change, ({ read }) => ({
      application: read(page.applications)[0],
      company: " ",
    })).refused("handler"),
    ada.sends(page.change, ({ read }) => ({
      application: read(page.applications)[0],
      time: "soon",
    })).refused("handler"),
    ada.sends(page.setLink, ({ read }) => ({
      application: read(page.applications)[0],
      link: "javascript://example.org/%0aalert(1)",
    })).refused("handler"),
    ada.sends(page.setDay, ({ read }) => ({
      application: read(page.applications)[0],
      field: "applied" as const,
      value: "2023-11-15",
    })).refused("handler"),
    ada.sends(page.setDay, ({ read }) => ({
      application: read(page.applications)[0],
      field: "due" as const,
      value: "Friday",
    })).refused("handler"),
    // What a date field sends while somebody types a year.
    ada.sends(page.setDay, ({ read }) => ({
      application: read(page.applications)[0],
      field: "due" as const,
      value: "0202-11-15",
    })),
    ada.sees(page.open, [{ advice: "Ready to apply" }]),
    ada.sees(page.applications, [{
      company: "Tide Tables",
      position: "",
      link: "",
      notes: "",
      found: 19670,
    }]),
  ];
});

export const crafted = test("takes only the steps that come next", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [{
      company: "Tide Tables",
      position: "",
      link: "",
      notes: "",
      found: 19660,
      applied: 19662,
      closed: 19670,
    }],
  });
  return [
    ada.sends(page.act, ({ read }) => ({
      application: read(page.applications)[0],
      action: "talked" as const,
    })).refused("handler"),
    ada.sends(page.act, ({ read }) => ({
      application: read(page.applications)[0],
      action: "yes" as const,
    })).refused("handler"),
    ada.sends(page.act, ({ read }) => ({
      application: read(page.applications)[0],
      action: "closed" as const,
    })).refused("handler"),
    ada.sees(page.closed, [{ advice: "Closed 5 days ago" }]),
  ];
});

export const others = test("a helper can write, and a reader cannot", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.reader("Cleo");
  const page = JobHunt({
    applications: [{
      company: "Tide Tables",
      position: "",
      link: "",
      notes: "",
      found: 19670,
    }],
  });
  return [
    ben.presses(button("Tide Tables: Ready to apply")),
    // What is open belongs to the tab of Ben.
    ada.lacks(field("Notes")),
    ben.fills(field("Notes"), "Ask Dana."),
    ada.sees(page.applications, [{ notes: "Ask Dana." }]),
    cleo.sees(page.open, [{ company: "Tide Tables" }]),
    cleo.sends(page.add, { company: "Mine" }).refused("role"),
    cleo.sends(page.act, ({ read }) => ({
      application: read(page.applications)[0],
      action: "closed" as const,
    })).refused("role"),
  ];
});

export const removes = test("removes one for good", (t) => {
  const ada = t.owner("Ada");
  const page = JobHunt({
    applications: [
      { company: "A", position: "", link: "", notes: "", found: 19670 },
      { company: "B", position: "", link: "", notes: "", found: 19671 },
    ],
  });
  return [
    ada.presses(button("A: Ready to apply")),
    ada.presses(button("I applied")),
    ada.presses(button("A: Waiting for an answer")),
    ada.presses(button("Remove it, also from the picture")),
    ada.sees(page.open, [{ company: "B" }]),
    ada.lacks(button("Undo")),
  ];
});
