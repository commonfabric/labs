import { button, field, test } from "@commonfabric/pattern-language/test";
import ReadingClub from "./main.tsx";
import { Shelf } from "./shelf.tsx";

export const start = test("starts shelves with the book of the month", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const club = ReadingClub({});
  return [
    ada.sees(club.title, "The Summer Book"),
    ada.presses(button("Start a shelf with this book")),
    ada.sees(club.places, ["Not begun"]),
    ben.presses(button("Read Kindred next")),
    ada.sees(club.title, "Kindred"),
    ada.sees(club.places, ["Does not have it yet"]),
    ben.presses(button("Start a shelf with this book")),
    ada.sees(club.places, ["Does not have it yet", "Not begun"]),
    ben.sends(club.startShelf, undefined).refused("handler"),
    ada.sees(club.names, ["Someone", "Someone"]),
    ben.fills(field("Your name in the club"), "Benny"),
    ben.presses(field("Your name in the club")),
    ada.sees(club.names, ["Someone", "Benny"]),
  ];
});

export const bring = test("asks a shelf that somebody brings", (t) => {
  const ada = t.owner("Ada");
  const shelf = Shelf({
    books: [
      { title: "Kindred", author: "Octavia E. Butler", pages: 264, page: 30 },
      {
        title: "The Summer Book",
        author: "Tove Jansson",
        pages: 176,
        page: 176,
      },
    ],
  });
  const club = ReadingClub({});
  return [
    ada.sends(club.bringShelf, { shelf }),
    ada.sees(club.places, ["Finished"]),
    ada.presses(button("Read Kindred next", club)),
    ada.sees(club.places, ["Page 30 of 264"]),
    // The club stores nothing of the shelf, so it follows at once.
    ada.presses(button("Finish Kindred", shelf)),
    ada.sees(club.places, ["Finished"]),
    ada.presses(button("Leave the club", club)),
    ada.sees(club.places, []),
    // The shelf was not lost, so the page is still on it.
    ada.presses(button("Come back with your shelf", club)),
    ada.sees(club.places, ["Finished"]),
    ada.lacks(button("Come back with your shelf", club)),
  ];
});
