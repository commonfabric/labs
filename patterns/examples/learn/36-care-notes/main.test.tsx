/**
 * Checks what each person receives. `sees` reads as that person does, with the
 * same checks that apply to a browser and to the command line.
 */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import CareNotes from "./main.tsx";

export const readers = test("a private note has few readers", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.writer("Cleo");
  const rosa = t.writer("Rosa");
  const page = CareNotes({ children: [ada] });
  return [
    ada.fills(field("Your name"), "Ada"),
    ada.presses(field("Your name")),
    cleo.sends(page.join, { name: "Cleo" }),
    rosa.sends(page.join, { name: "Rosa" }),
    cleo.fills(field("Note for everybody"), "Soup for lunch, all of it."),
    cleo.presses(field("Note for everybody")),
    cleo.fills(field("Note for the children"), "She slipped on the steps."),
    cleo.presses(field("Note for the children")),
    rosa.fills(field("Note for the children"), "I do not want a walker."),
    rosa.presses(field("Note for the children")),
    ada.sees(control("note", "Private note").all.textContent, [
      "I do not want a walker.Rosa, today",
      "She slipped on the steps.Cleo, today",
    ]),
    // The writers read their own. Neither learns that there is another one.
    cleo.sees(control("note", "Private note").all.textContent, [
      "She slipped on the steps.Cleo, todayRemove",
    ]),
    rosa.sees(control("note", "Private note").all.textContent, [
      "I do not want a walker.Rosa, todayRemove",
    ]),
    rosa.sees(page.notes, [{ text: "Soup for lunch, all of it." }]),
  ];
});

export const missing =
  test("a reader is not told that a note is missing", (t) => {
    const ada = t.owner("Ada");
    const rosa = t.writer("Rosa");
    const page = CareNotes({ children: [ada] });
    return [
      ada.sends(page.join, { name: "Ada" }),
      ada.sends(page.tellChildren, { message: "Shall we ask about a home?" }),
      ada.sees(page.privateNotes, [{ text: "Shall we ask about a home?" }]),
      // Only a list on a page can leave out rows. The export would be the whole
      // list, so a program that reads it for Rosa is refused. Rosa's page works,
      // and does not say that a note is missing.
      rosa.sees(page.group, "Ada"),
      rosa.sees(control("note", "Private note").count, 0),
    ];
  });

export const group = test("the group counts when a note is written", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = CareNotes({ children: [ada] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    cleo.sends(page.join, { name: "Cleo" }),
    cleo.sends(page.tellChildren, { message: "First" }),
    ben.lacks(button("Let Ben read private notes")),
    ada.presses(button("Let Ben read private notes")),
    ben.sees(page.group, "Ada and Ben"),
    cleo.sends(page.tellChildren, { message: "Second" }),
    ben.sees(control("note", "Private note").all.textContent, [
      "SecondCleo, today",
    ]),
    ada.presses(button("Send Ben no new ones")),
    cleo.sends(page.tellChildren, { message: "Third" }),
    ben.sees(control("note", "Private note").all.textContent, [
      "SecondCleo, today",
    ]),
    ada.sees(control("note", "Private note").count, 3),
  ];
});

export const limits = test("only an owner changes the group", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = CareNotes({ children: [ada] });
  return [
    ben.sends(page.tellChildren, { message: "Hello" }).refused("handler"),
    ben.sends(page.join, { name: "Ben" }),
    ben.sends(page.addChild, ({ read }) => ({ person: read(page.people)[0] }))
      .refused("role"),
    ben.sees(page.group, ""),
    ben.sends(page.tellChildren, { message: "  " }).refused("handler"),
  ];
});

export const removes = test("its writer or an owner removes a note", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = CareNotes({ children: [ada] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ben.sends(page.tellChildren, { message: "Private" }),
    ada.sees(control("note", "Private note").count, 1),
    ada.lacks(button("Remove")),
    ben.presses(button("Remove")),
    ada.sees(control("note", "Private note").count, 0),
    ben.sends(page.tellEverybody, { message: "First" }),
    cleo.lacks(button("Remove")),
    ben.presses(button("Remove")),
    ada.sees(page.notes, []),
    ben.sends(page.tellEverybody, { message: "Second" }),
    ada.presses(button("Remove")),
    ada.sees(page.notes, []),
  ];
});

export const visitor = test("a reader is not asked to join", (t) => {
  const ada = t.owner("Ada");
  const kim = t.reader("Kim");
  const page = CareNotes({ children: [ada] });
  return [
    ada.sees(field("Your name").count, 1),
    kim.sees(field("Your name").count, 0),
    kim.sends(page.join, { name: "Kim" }).refused("role"),
  ];
});

export const top = test("a note can move to the top", (t) => {
  const ada = t.owner("Ada");
  const page = CareNotes({ children: [], facts: [] });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.tellEverybody, { message: "New glasses on Friday." }),
    ada.presses(button("Keep at the top")),
    ada.sees(page.facts, [{ text: "New glasses on Friday.", source: "Ada" }]),
    ada.sees(page.notes, []),
  ];
});

export const facts = test("an outdated fact can come back", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = CareNotes({
    children: [],
    facts: [{ text: "Allergic to penicillin.", source: "Hospital letter" }],
  });
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.lacks(button("Use again: Allergic to penicillin.")),
    ada.presses(button("Out of date: Allergic to penicillin.")),
    ben.lacks(button("Out of date: Allergic to penicillin.")),
    ben.presses(button("Use again: Allergic to penicillin.")),
    ada.lacks(button("Use again: Allergic to penicillin.")),
    ada.sees(page.facts, [{
      text: "Allergic to penicillin.",
      source: "Hospital letter",
    }]),
    ada.sees(button("Out of date: Allergic to penicillin.").count, 1),
  ];
});
