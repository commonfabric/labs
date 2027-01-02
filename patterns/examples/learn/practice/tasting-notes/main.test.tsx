/**
 * Tastes cheeses, looks for near ones, changes them and removes them.
 *
 * "Save" submits the form, so a test presses the form and not the button.
 */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";
import TastingNotes from "./main.tsx";

export const opens = test("opens with examples to compare", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.sees(page.title, "Comté"),
    ada.sees(page.near, [
      "Aged Gouda",
      "Manchego",
      "Brie",
      "Taleggio",
      "Mozzarella",
    ]),
    ada.sees(page.how, [
      "Very near",
      "Near",
      "Not so near",
      "Not so near",
      "Not so near",
    ]),
    ada.presses(button("Show Roquefort")),
    ada.sees(page.title, "Roquefort"),
    ada.sees(page.near, [
      "Taleggio",
      "Feta",
      "Brie",
      "Manchego",
      "Aged Gouda",
    ]),
    ada.sees(page.how, [
      "Not so near",
      "Not so near",
      "Not so near",
      "Far away",
      "Far away",
    ]),
  ];
});

export const draws = test("draws each taste in its own direction", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.presses(button("Taste a new one")),
    // From the top, clockwise: salty, creamy, sharp, nutty, funky.
    ada.sees(page.points, "130,74 183,113 163,175 97,175 77,113"),
    ada.fills(field("Salty"), "5"),
    ada.sees(page.points, "130,11 183,113 163,175 97,175 77,113"),
    ada.fills(field("Creamy"), "0"),
    ada.sees(page.points, "130,11 143,126 163,175 97,175 77,113"),
    ada.fills(field("Sharp"), "4"),
    ada.fills(field("Nutty"), "1"),
    ada.fills(field("Funky"), "3"),
    ada.sees(page.points, "130,11 143,126 188,209 109,158 57,106"),
  ];
});

export const tastes = test("finds near cheeses while the sliders move", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.presses(button("Taste a new one")),
    ada.sees(page.title, "A new cheese"),
    // The cheese that was on the slate can be near too.
    ada.sees(page.near, (names) => names.some((name) => name === "Comté")),
    ada.fills(field("Salty"), "5"),
    ada.fills(field("Creamy"), "2"),
    ada.fills(field("Sharp"), "3"),
    ada.fills(field("Nutty"), "0"),
    ada.fills(field("Funky"), "0"),
    ada.sees(page.shape, {
      salty: 5,
      creamy: 2,
      sharp: 3,
      nutty: 0,
      funky: 0,
    }),
    ada.sees(page.near, (names) => names[0] === "Feta"),
    ada.fills(field("Name"), " Halloumi "),
    ada.sees(page.title, "Halloumi"),
    ada.fills(field("A word or two"), "squeaks"),
    ada.fills(field("Where you bought it"), "Corner store"),
    ada.presses(button("No")),
    ada.presses(control("form", "Cheese")),
    ada.lacks(field("Name")),
    ada.sees(page.title, "Halloumi"),
    ada.sees(
      page.cheeses,
      (rows) =>
        rows.length === 9 && rows[8].name === "Halloumi" &&
        rows[8].salty === 5 && rows[8].funky === 0 &&
        rows[8].words === "squeaks" && rows[8].shop === "Corner store" &&
        !rows[8].again,
    ),
    // The second of two quick presses comes after the form is closed.
    ada.presses(button("Show Brie")),
    ada.sends(page.save, undefined),
    ada.sees(page.title, "Brie"),
    ada.sees(page.cheeses, (rows) => rows.length === 9),
    ada.presses(button("Show Halloumi")),
    // The next cheese starts with an empty form.
    ada.presses(button("Taste a new one")),
    ada.sees(page.title, "A new cheese"),
    ada.sees(page.shape, { salty: 2, creamy: 2, sharp: 2, nutty: 2, funky: 2 }),
    ada.presses(button("Cancel")),
    ada.sees(page.title, "Halloumi"),
  ];
});

export const lays = test("lays one shape over another", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.sees(page.over, undefined),
    ada.presses(button("Lay Manchego over it")),
    ada.sees(page.over, "Manchego"),
    ada.sees(page.difference, "more salty, less creamy"),
    ada.presses(button("Lay Taleggio over it")),
    ada.sees(page.difference, "much less nutty, much more funky"),
    ada.presses(button("Lay Mozzarella over it")),
    ada.sees(page.difference, "much less nutty, less sharp"),
    ada.presses(button("Take it off")),
    ada.sees(page.over, undefined),
    // Another cheese on the slate takes off what lies over the last one.
    ada.presses(button("Lay Manchego over it")),
    ada.presses(button("Show Brie")),
    ada.sees(page.over, undefined),
  ];
});

export const buysAgain = test("looks only among those to buy again", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.presses(button("Only those to buy again")),
    ada.sees(page.near, [
      "Aged Gouda",
      "Brie",
      "Taleggio",
      "Mozzarella",
      "Feta",
    ]),
    ada.presses(button("Only those to buy again")),
    ada.sees(page.near, (names) => names[1] === "Manchego"),
  ];
});

export const changes = test("changes a cheese, and then it is yours", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.presses(button("Show Manchego")),
    ada.presses(button("Change Manchego")),
    ada.sees(page.shape, { salty: 3, creamy: 2, sharp: 3, nutty: 4, funky: 1 }),
    // While it changes, it is not near itself.
    ada.sees(page.near, (names) => names.every((name) => name !== "Manchego")),
    ada.fills(field("Nutty"), "1"),
    ada.fills(field("Name"), "Young Manchego"),
    ada.presses(button("Yes")),
    ada.presses(control("form", "Cheese")),
    ada.sees(page.title, "Young Manchego"),
    ada.sees(
      page.cheeses,
      (rows) =>
        rows.length === 8 && rows[6].name === "Young Manchego" &&
        rows[6].nutty === 1 && rows[6].again,
    ),
    ada.presses(button("Remove the examples")),
    ada.sees(page.found, ["Young Manchego"]),
    ada.lacks(button("Remove the examples")),
  ];
});

export const removes = test("removes a cheese and takes it back", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.presses(button("Show Feta")),
    ada.presses(button("Change Feta")),
    ada.presses(button("Remove")),
    // The second of two quick presses takes nothing else.
    ada.sends(page.remove, undefined),
    ada.sees(
      page.cheeses,
      (rows) => rows.length === 7 && rows.every((row) => row.name !== "Feta"),
    ),
    ada.presses(button("Undo")),
    ada.lacks(button("Undo")),
    ada.sees(page.title, "Feta"),
    ada.sees(page.shape, { salty: 5, creamy: 2, sharp: 3, nutty: 0, funky: 1 }),
    // Nothing is removed while the form is closed.
    ada.sends(page.remove, undefined),
    ada.sees(
      page.cheeses,
      (rows) =>
        rows.length === 8 && rows[7].words === "lemon, good with melon" &&
        rows[7].shop === "Supermarket" && rows[7].again,
    ),
  ];
});

export const empty = test("works without any cheese", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({ cheeses: [] });
  return [
    ada.sees(page.title, "No cheese yet"),
    ada.sees(page.near, []),
    ada.presses(button("Taste a new one")),
    ada.fills(field("Name"), "Ricotta"),
    ada.presses(control("form", "Cheese")),
    ada.sees(page.title, "Ricotta"),
    ada.sees(page.near, []),
  ];
});

export const finds = test("finds by name, word and shop", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.fills(field("Find a cheese"), " BRIE"),
    ada.sees(page.found, ["Brie"]),
    ada.fills(field("Find a cheese"), "caramel"),
    ada.sees(page.found, ["Aged Gouda"]),
    ada.fills(field("Find a cheese"), "corner"),
    ada.sees(page.found, ["Brie"]),
    ada.fills(field("Find a cheese"), "chocolate"),
    ada.sees(page.found, []),
    ada.fills(field("Find a cheese"), ""),
    ada.sees(page.found, (names) => names.length === 8),
  ];
});

export const refuses = test("refuses what cannot be right", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({});
  return [
    ada.presses(button("Taste a new one")),
    ada.fills(field("Name"), "   "),
    ada.presses(control("form", "Cheese")).refused("handler"),
    ada.fills(
      field("Name"),
      "A cheese with a name that is so long that no list has enough room for it",
    ),
    ada.presses(control("form", "Cheese")).refused("handler"),
    ada.sends(page.setTaste, { taste: "Salty", value: "6" }).refused("handler"),
    ada.sends(page.setTaste, { taste: "Salty", value: "-1" })
      .refused("handler"),
    ada.sends(page.setTaste, { taste: "Salty", value: "2.5" })
      .refused("handler"),
    ada.sends(page.setTaste, { taste: "Salty", value: "very" })
      .refused("handler"),
    ada.sees(page.shape, { salty: 2, creamy: 2, sharp: 2, nutty: 2, funky: 2 }),
    ada.fills(field("Name"), "Edam"),
    ada.fills(
      field("A word or two"),
      "This is a whole story about a cheese, a market, a rainy morning and a dog, and it goes on for longer than a card in the list can show",
    ),
    ada.presses(control("form", "Cheese")).refused("handler"),
    ada.fills(field("A word or two"), "mild"),
    ada.presses(control("form", "Cheese")),
    ada.sees(page.cheeses, (rows) => rows.length === 9),
  ];
});

export const two =
  test("a second person writes in a form of their own", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const page = TastingNotes({});
    return [
      ada.presses(button("Taste a new one")),
      ada.fills(field("Name"), "Edam"),
      ben.sees(page.title, "Comté"),
      ben.presses(button("Taste a new one")),
      ben.fills(field("Name"), "Gruyère"),
      ben.presses(control("form", "Cheese")),
      ada.sees(page.title, "Edam"),
      ada.sees(page.found, (names) => names[0] === "Gruyère"),
      ada.presses(button("Cancel")),
      // Ben removes the cheese that Ada is changing.
      ada.presses(button("Show Feta")),
      ada.presses(button("Change Feta")),
      ben.presses(button("Show Feta")),
      ben.presses(button("Change Feta")),
      ben.presses(button("Remove")),
      ada.fills(field("A word or two"), "salty"),
      ada.presses(control("form", "Cheese")).refused("handler"),
      // What Ada typed is still there.
      ada.sees(field("A word or two").count, 1),
      ada.sees(page.cheeses, (rows) => rows.length === 8),
    ];
  });

export const reads = test("a reader compares, and changes nothing", (t) => {
  const ada = t.owner("Ada");
  const kim = t.reader("Kim");
  const page = TastingNotes({});
  return [
    kim.presses(button("Show Brie")),
    kim.presses(button("Lay Taleggio over it")),
    kim.sees(page.over, "Taleggio"),
    kim.presses(button("Remove the examples")).refused("role"),
    kim.presses(button("Taste a new one")),
    kim.fills(field("Name"), "Edam"),
    kim.presses(control("form", "Cheese")).refused("role"),
    kim.sees(field("Name").count, 1),
    ada.sees(page.cheeses, (rows) => rows.length === 8),
    ada.sees(page.title, "Comté"),
  ];
});

export const many = test("shows many cheeses in parts", (t) => {
  const ada = t.owner("Ada");
  const page = TastingNotes({
    cheeses: [
      {
        name: "No. 1",
        salty: 1,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 2",
        salty: 2,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 3",
        salty: 3,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 4",
        salty: 4,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 5",
        salty: 5,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 6",
        salty: 0,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 7",
        salty: 1,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 8",
        salty: 2,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 9",
        salty: 3,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 10",
        salty: 4,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 11",
        salty: 5,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 12",
        salty: 0,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 13",
        salty: 1,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
      {
        name: "No. 14",
        salty: 2,
        creamy: 2,
        sharp: 2,
        nutty: 2,
        funky: 2,
        words: "",
        shop: "",
        again: true,
      },
    ],
  });
  return [
    ada.sees(page.found, (names) => names.length === 14),
    ada.sees(button("Show No. 3").count, 1),
    ada.lacks(button("Show No. 2")),
    ada.presses(button("Show more")),
    ada.sees(button("Show No. 2").count, 1),
    ada.lacks(button("Show more")),
    // A new search starts with the first part again.
    ada.fills(field("Find a cheese"), "no."),
    ada.lacks(button("Show No. 2")),
  ];
});
