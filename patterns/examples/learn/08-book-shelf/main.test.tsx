/** Uses the shelf as a reader does: show some books, sort, take one out. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import BookShelf from "./main.tsx";

export const filters = test("shows only the books of one kind", (t) => {
  const ada = t.owner("Ada");
  const shelf = BookShelf({});
  return [
    ada.presses(button("Reading")),
    ada.sees(shelf.shown, ["Braiding Sweetgrass", "The Left Hand of Darkness"]),
    ada.presses(button("All")),
    ada.sees(shelf.shown, (titles) => titles.length === 9),
  ];
});

export const sorts = test("sorts by length and by author", (t) => {
  const ada = t.owner("Ada");
  const shelf = BookShelf({});
  return [
    ada.presses(button("Finished")),
    ada.presses(button("Length")),
    ada.sees(shelf.shown, [
      "Invisible Cities",
      "The Remains of the Day",
      "Kindred",
      "Cosmos",
    ]),
    ada.presses(button("Author")),
    ada.sees(shelf.shown, [
      "Cosmos",
      "Invisible Cities",
      "The Remains of the Day",
      "Kindred",
    ]),
  ];
});

export const edits = test("keeps the chosen book while it changes", (t) => {
  const ada = t.owner("Ada");
  const shelf = BookShelf({});
  return [
    ada.presses(button("Reading")),
    ada.presses(button("The Left Hand of Darkness, Reading")),
    ada.presses(button("Status: Finished")),
    ada.sees(shelf.shown, ["Braiding Sweetgrass"]),
    ada.sees(shelf.selected, "The Left Hand of Darkness"),
    ada.fills(field("Title"), "the dispossessed"),
    ada.sees(shelf.selected, "the dispossessed"),
    ada.presses(button("Put it back")),
    ada.lacks(field("Title")),
  ];
});

export const movesEdited = test("an edit moves the book", (t) => {
  const ada = t.owner("Ada");
  const shelf = BookShelf({});
  return [
    ada.presses(button("To read")),
    ada.sees(shelf.shown, ["Middlemarch", "Pachinko", "Piranesi"]),
    ada.presses(button("Middlemarch, To read")),
    ada.fills(field("Title"), "my diary"),
    ada.sees(shelf.shown, ["my diary", "Pachinko", "Piranesi"]),
    ada.presses(button("Author")),
    ada.fills(field("Author"), "Zadie Smith"),
    ada.sees(shelf.shown, ["Pachinko", "Piranesi", "my diary"]),
    ada.presses(button("Length")),
    ada.fills(field("Pages"), "20"),
    ada.sees(shelf.shown, ["my diary", "Piranesi", "Pachinko"]),
    ada.presses(button("Remove this book")),
    ada.sees(shelf.shown, ["Piranesi", "Pachinko"]),
  ];
});

export const refusesBlankTitle = test("refuses a book without a title", (t) => {
  const ada = t.owner("Ada");
  const shelf = BookShelf({});
  return [
    ada.sends(shelf.add, { title: "  " }).refused("handler"),
    ada.sends(shelf.add, { title: " Solaris " }),
    ada.sees(shelf.selected, "Solaris"),
  ];
});
