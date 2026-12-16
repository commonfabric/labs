import { test } from "@commonfabric/pattern-language/test";

import { Topics } from "./ui.tsx";

export const discussion =
  test("Readers observe a committed filing and its revision together", (t) => {
    const ada = t.owner("Ada");
    const ben = t.reader("Ben");
    const board = Topics({});
    return [
      ben.sees(board.revision, 0),
      ada.sends(board.file, {
        rows: [{
          author: "Ada",
          title: "Lunch",
          body: "Where",
          continuation: ["?"],
        }],
      }),
      ben.sees(board.revision, 1),
      ben.sees(board.threads, [{
        author: "Ada",
        title: "Lunch",
        number: 1,
        body: "Where",
        continuation: ["?"],
      }]),
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: " ", body: "", continuation: [] }],
      }).refused("handler"),
      ben.sees(board.revision, 1),
    ];
  });
