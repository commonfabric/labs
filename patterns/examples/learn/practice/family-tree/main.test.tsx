/** Walks through the invented family, adds to it and removes from it. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import FamilyTree from "./main.tsx";

export const walks = test("shows who belongs to the chosen person", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.sees(tree.middle, "Nell Adair"),
    ada.sees(tree.relatives, [
      "Tomas Adair, parent",
      "Ines Marrow, parent",
      "Jonas Adair, brother or sister through Tomas Adair",
      "Milo Adair, brother or sister",
    ]),

    // Tomas has been married twice.
    ada.presses(button("Tomas Adair")),
    ada.sees(tree.relatives, [
      "Bruno Adair, parent",
      "Odile Weiss, parent",
      "Rosalind Pike, partner",
      "Ines Marrow, partner",
      "Jonas Adair, child with Rosalind Pike",
      "Nell Adair, child with Ines Marrow",
      "Milo Adair, child with Ines Marrow",
    ]),
    ada.presses(button("Show Agnes Adair")),
    ada.sees(tree.relatives, ["Bruno Adair, child"]),
  ];
});

export const adds = test("adds people where they belong", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.presses(button("Add a second parent of Ines Marrow")),
    ada.fills(field("Name and year"), " Viktor Sand, 1950 "),
    ada.presses(field("Name and year")),
    ada.sees(
      tree.fan,
      (fan) => fan[5] === "Viktor Sand" && fan[4] === "Greta Marrow",
    ),
    ada.presses(button("Viktor Sand")),
    ada.sees(tree.relatives, ["Ines Marrow, child with Greta Marrow"]),

    // Greta becomes the partner of Viktor, and they have a child.
    ada.presses(button("Add a partner")),
    ada.presses(button("Choose Greta Marrow")),
    ada.presses(button("Add a child with Greta Marrow")),
    ada.sends(tree.add, { text: "   " }).refused("handler"),
    ada.sends(tree.add, { text: "Otto" }),
    ada.sees(tree.relatives, [
      "Greta Marrow, partner",
      "Otto, child with Greta Marrow",
      "Ines Marrow, child with Greta Marrow",
    ]),
    ada.presses(button("Show Otto")),
    ada.presses(button("Unlink Viktor Sand")),
    ada.presses(button("Yes, unlink Viktor Sand")),
    ada.sees(tree.relatives, [
      "Greta Marrow, parent",
      "Ines Marrow, brother or sister through Greta Marrow",
      "Sunniva Marrow, brother or sister through Greta Marrow",
    ]),
  ];
});

export const unlinks = test("takes a wrong link back", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.presses(button("Show Rosalind Pike")),
    ada.presses(button("Unlink Jonas Adair")),
    ada.presses(button("Keep Jonas Adair")),
    ada.presses(button("Unlink Jonas Adair")),
    ada.presses(button("Yes, unlink Jonas Adair")),
    ada.sees(tree.relatives, ["Tomas Adair, partner"]),
    ada.presses(button("Unlink Tomas Adair")),
    ada.presses(button("Yes, unlink Tomas Adair")),
    ada.sees(tree.relatives, []),
    ada.presses(button("Show Tomas Adair")),
    ada.sees(tree.relatives, [
      "Bruno Adair, parent",
      "Odile Weiss, parent",
      "Ines Marrow, partner",
      "Jonas Adair, child",
      "Nell Adair, child with Ines Marrow",
      "Milo Adair, child with Ines Marrow",
    ]),
  ];
});

export const noCircle = test("lets nobody be their own ancestor", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    // Bruno, Tomas, Nell, Milo and Jonas descend from Agnes.
    ada.presses(button("Agnes Adair")),
    ada.presses(button("Add a first parent of Agnes Adair")),
    ada.sees(tree.fitting, [
      "Emil Weiss",
      "Karl Lund",
      "Pauline Weiss",
      "Hanne Lund",
      "Odile Weiss",
      "Greta Marrow",
      "Rosalind Pike",
      "Ines Marrow",
      "Sunniva Marrow",
    ]),
    ada.sends(tree.add, { id: 1 }).refused("handler"),
    ada.sends(tree.add, { id: 8 }).refused("handler"),

    // A child of Tomas and Ines can be neither an ancestor of one of them nor
    // somebody whose parents are known.
    ada.presses(button("Show Tomas Adair")),
    ada.presses(button("Add a child with Ines Marrow")),
    ada.sees(tree.fitting, ["Rosalind Pike"]),

    // The same link from the other side: Agnes as a child of Nell.
    ada.presses(button("Show Nell Adair")),
    ada.presses(button("Add a child")),
    ada.lacks(button("Choose Agnes Adair")),
    ada.sends(tree.add, { id: 8 }).refused("handler"),
    ada.presses(button("Choose Rosalind Pike")),
    ada.sees(tree.fan, (fan) => fan[0] === "Tomas Adair"),
    // Two more quick presses do nothing.
    ada.sends(tree.add, { id: 13 }),
    ada.sends(tree.add, { id: 13 }),
    ada.presses(button("Show Rosalind Pike")),
    ada.sees(tree.relatives, [
      "Nell Adair, parent",
      "Tomas Adair, partner",
      "Jonas Adair, child with Tomas Adair",
    ]),
  ];
});

export const removes = test("removes somebody in the middle", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.presses(button("Tomas Adair")),
    ada.presses(button("Remove this person")),
    ada.presses(button("Show Nell Adair")),
    ada.sees(tree.relatives, [
      "Ines Marrow, parent",
      "Milo Adair, brother or sister through Ines Marrow",
    ]),
    ada.sees(tree.fan, (fan) => fan[0] === "?" && fan[2] === "?"),

    // Every link comes back with him.
    ada.presses(button("Undo")),
    ada.sees(tree.middle, "Tomas Adair"),
    ada.sees(tree.relatives, [
      "Bruno Adair, parent",
      "Odile Weiss, parent",
      "Rosalind Pike, partner",
      "Ines Marrow, partner",
      "Jonas Adair, child with Rosalind Pike",
      "Nell Adair, child with Ines Marrow",
      "Milo Adair, child with Ines Marrow",
    ]),
    ada.lacks(button("Undo")),
  ];
});

export const undoesWithout = test("leaves a circle out of an undo", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.presses(button("Tomas Adair")),
    ada.presses(button("Remove this person")),
    // Without Tomas, Nell does not descend from Agnes any more.
    ada.presses(button("Show Agnes Adair")),
    ada.presses(button("Add a first parent of Agnes Adair")),
    ada.presses(button("Choose Nell Adair")),
    ada.presses(button("Undo")),
    ada.sees(tree.relatives, [
      "Odile Weiss, parent",
      "Rosalind Pike, partner",
      "Ines Marrow, partner",
      "Jonas Adair, child with Rosalind Pike",
      "Nell Adair, child with Ines Marrow",
      "Milo Adair, child with Ines Marrow",
    ]),
  ];
});

export const numbers = test("gives no number twice", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({
    people: [{ id: 1, name: "Nell", born: 0, parentA: 0, parentB: 0 }],
    couples: [],
  });
  return [
    ada.presses(button("Add a partner")),
    ada.sends(tree.add, { text: "Paul, 2013" }),
    ada.presses(button("Paul 2013")),
    ada.presses(button("Remove this person")),
    ada.sees(tree.relatives, []),
    ada.presses(button("Remove this person")),
    // The page is empty and asks for a first person.
    ada.sees(tree.middle, undefined),
    ada.fills(field("Name and year"), "Quinn Vale 1990"),
    ada.presses(field("Name and year")),
    ada.sees(tree.middle, "Quinn Vale"),
    // Quinn has a new number, so Paul's links to Nell do not reach Quinn.
    ada.sees(tree.relatives, []),
    ada.presses(button("Undo")),
    ada.sees(tree.middle, "Nell"),
    ada.sees(tree.relatives, []),
  ];
});

export const together = test("keeps one of two answers", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.reader("Cleo");
  const tree = FamilyTree({});
  return [
    ada.presses(button("Add a second parent of Ines Marrow")),
    ben.presses(button("Add a second parent of Ines Marrow")),
    ben.sends(tree.add, { text: "Viktor Sand, 1950" }),
    ada.sends(tree.add, { text: "Anton Sand, 1951" }).refused("handler"),
    ada.sends(tree.add, { id: 11 }).refused("handler"),
    ada.sees(tree.fan, (fan) => fan[5] === "Viktor Sand"),
    ada.lacks(button("Show Anton Sand")),
    // Each tab has its own person in the middle.
    cleo.presses(button("Show Milo Adair")),
    cleo.sees(tree.middle, "Milo Adair"),
    ada.sees(tree.middle, "Nell Adair"),
    cleo.presses(button("Remove this person")).refused("role"),
  ];
});

export const corrects = test("corrects a name and a year", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.fills(field("Name"), " Nell Adair-Marrow "),
    ada.fills(field("Year of birth"), ""),
    ada.fills(field("Year of birth"), "2013"),
    ada.sees(tree.middle, "Nell Adair-Marrow"),
    ada.sees(tree.born, 2013),
    ada.fills(field("Year of birth"), ""),
    ada.sees(tree.born, 0),
  ];
});

export const strange = test("takes only numbers that somebody has", (t) => {
  const ada = t.owner("Ada");
  const tree = FamilyTree({});
  return [
    ada.presses(button("Add a partner")),
    // The next new person gets the number 16. `ask` also takes such a number,
    // and then `add` refuses it. A test cannot write a role.
    ada.sends(tree.add, { id: 16 }).refused("handler"),
    ada.sends(tree.add, { id: 0.5 }).refused("handler"),
    ada.presses(button("Cancel")),
    ada.sends(tree.add, { text: "Otto" }),
    ada.sees(tree.middle, "Otto"),
    ada.sees(tree.relatives, []),
  ];
});
