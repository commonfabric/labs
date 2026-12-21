/** Topic bylines carry a trimmed name, issuer and posting time. */

import { button, test, wait } from "@commonfabric/pattern-language/test";

import { References } from "./references.tsx";
import { Authors } from "./topics.tsx";
import { Topics } from "./ui.tsx";

export const validation =
  test("Topics rejects a filing from a stranger", (t) => {
    const _ada = t.owner("Ada");
    const eve = t.stranger("Eve");
    const board = Topics({});
    return [
      eve.sends(board.file, {
        rows: [{
          author: "Eve",
          title: "Lunch",
          body: "Where?",
          continuation: [],
        }],
      }).refused("not-found"),
    ];
  });

export const authors =
  test("Topics attributes each filing to its author", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const board = Authors({});
    return [
      ada.sends(board.file, { author: " " }).refused("handler"),
      ada.sends(board.file, { author: " Ada " }),
      wait({ seconds: 2 }),
      bea.presses(button("File topic")),
      ada.sees(board.authors, [{ name: "Ada" }, { name: "Bea" }]),
      bea.sees(
        board.authors,
        (rows) => rows[0].by !== rows[1].by && rows[0].at < rows[1].at,
      ),
    ];
  });

/** Direct sends must enforce the same target restriction as the picker. */
export const selfMention =
  test("Topics rejects a self-mention without adding an edge", (t) => {
    const ada = t.owner("Ada");
    const board = References({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Lunch", body: "Where?", continuation: [] },
          { author: "Ada", title: "Dinner", body: "When?", continuation: [] },
        ],
      }),
      ada.sees(board.revision, 1),
      ada.sends(board.mention, ({ read }) => ({
        rows: [{
          source: read(board.topics)[0],
          target: read(board.topics)[0],
        }],
      })).refused("handler"),
      ada.sends(
        board.cite,
        ({ read }) => ({ number: 1, target: read(board.topics)[0] }),
      ).refused("handler"),
      ada.sees(board.revision, 1),
      ada.sees(board.mentions, []),
      ada.sends(board.mention, ({ read }) => ({
        rows: [{
          source: read(board.topics)[0],
          target: read(board.topics)[1],
        }],
      })),
      ada.sees(board.revision, 2),
      ada.sees(board.mentions, (rows) => rows.length === 1),
    ];
  });
