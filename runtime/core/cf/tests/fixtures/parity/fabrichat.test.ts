/** The older-message control expands only the requesting session's window. */

import { button, test } from "@commonfabric/pattern-language/test";

import { Messages } from "./fabrichat.tsx";

export const windows = test("FabriChat windows expand independently", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const chat = Messages({});
  return [
    ada.sees(chat.visible, []),
    ada.lacks(button("Show earlier messages")),
    ada.sends(chat.post, {
      texts: [
        "0",
        "1",
        "2",
        "3",
        "4",
        "5",
        "6",
        "7",
        "8",
        "9",
        "10",
        "11",
        "12",
        "13",
        "14",
        "15",
        "16",
        "17",
        "18",
        "19",
        "20",
        "21",
        "22",
        "23",
        "24",
        "25",
        "26",
        "27",
        "28",
        "29",
        "30",
      ],
    }),
    ben.sees(
      chat.visible,
      (rows) => rows.length === 30 && rows[0] === "1" && rows[29] === "30",
    ),
    ada.presses(button("Show earlier messages")),
    ada.sees(chat.visible, (rows) => rows.length === 31 && rows[0] === "0"),
    ada.lacks(button("Show earlier messages")),
    ben.sees(chat.visible, (rows) => rows.length === 30),
    ben.sends(chat.more, { count: 30 }),
    ben.sees(chat.visible, (rows) => rows.length === 31 && rows[0] === "0"),
    ben.lacks(button("Show earlier messages")),
  ];
});
