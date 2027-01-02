import { button, field, test } from "@commonfabric/pattern-language/test";
import { Shelf } from "./shelf.tsx";

export const pages = test("turns pages from the stored page", (t) => {
  const ada = t.owner("Ada");
  const shelf = Shelf({
    books: [{
      title: "Kindred",
      author: "Octavia E. Butler",
      pages: 25,
      page: 0,
    }],
  });
  return [
    ada.sees(shelf.progress, { owned: true, page: 0, pages: 25 }).given(
      "Kindred",
    ),
    ada.presses(button("Read ten pages of Kindred")),
    ada.presses(button("Read ten pages of Kindred")),
    ada.sees(shelf.progress, { owned: true, page: 20, pages: 25 }).given(
      "Kindred",
    ),
    ada.sees(shelf.reading, [
      { title: "Kindred", author: "Octavia E. Butler" },
    ]),
    // It stops at the last page, and a finished book is not being read.
    ada.presses(button("Read ten pages of Kindred")),
    ada.sees(shelf.progress, { owned: true, page: 25, pages: 25 }).given(
      "Kindred",
    ),
    ada.sees(shelf.reading, []),
    ada.presses(button("Back ten pages in Kindred")),
    ada.sees(shelf.progress, { owned: true, page: 15, pages: 25 }).given(
      "Kindred",
    ),
    ada.presses(button("Finish Kindred")),
    ada.sees(shelf.progress, { owned: true, page: 25, pages: 25 }).given(
      "Kindred",
    ),
  ];
});

export const add = test("adds a book that is typed in", (t) => {
  const ada = t.owner("Ada");
  const shelf = Shelf({});
  return [
    ada.sees(shelf.progress, { owned: false, page: 0, pages: 0 }).given(
      "Piranesi",
    ),
    ada.fills(
      field("Title, author and pages"),
      " Eats, Shoots & Leaves , Lynne Truss, 209 ",
    ),
    ada.presses(field("Title, author and pages")),
    ada.sees(shelf.progress, { owned: true, page: 0, pages: 209 }).given(
      "Eats, Shoots & Leaves",
    ),
    ada.sends(shelf.add, { line: "Piranesi" }).refused("handler"),
    ada.sends(shelf.add, { line: "Piranesi, Susanna Clarke, 0" })
      .refused("handler"),
    ada.sends(shelf.add, { line: "Piranesi, Susanna Clarke, 272" }),
    ada.sees(shelf.progress, { owned: true, page: 0, pages: 272 }).given(
      "Piranesi",
    ),
  ];
});

export const own = test("only its owner can change a shelf", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shelf = Shelf({
    owner: ben,
    books: [{
      title: "Kindred",
      author: "Octavia E. Butler",
      pages: 264,
      page: 0,
    }],
  });
  return [
    // Ada owns the space, but not this shelf.
    ada.lacks(button("Read ten pages of Kindred")),
    ada.lacks(field("Title, author and pages")),
    ada.sends(shelf.add, { line: "Piranesi, Susanna Clarke, 272" })
      .refused("handler"),
    ada.sees(shelf.reading, []),
    ben.presses(button("Read ten pages of Kindred")),
    ada.sees(shelf.reading, [{ title: "Kindred" }]),
  ];
});
