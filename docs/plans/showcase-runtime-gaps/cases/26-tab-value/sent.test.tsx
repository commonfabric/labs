import { test } from "@commonfabric/pattern-language/test";

import Board from "./board.tsx";
import View from "./view.tsx";

export const sends =
  test("a test sends the same event without a refusal", (t) => {
    const ada = t.owner("Ada");
    const board = Board({});
    const view = View({});
    return [
      ada.sends(view.connect, { board }),
      ada.sends(board.finish, { machine: 2 }),
      ada.sees(view.line, "free"),
    ];
  });
