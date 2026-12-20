/** Two voters share a display name and keep separate identities. */

import { button, test } from "@commonfabric/pattern-language/test";

import { RosterCheck } from "./lunch-poll.tsx";

export const roster = test("Lunch Poll distinguishes namesakes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const poll = RosterCheck({});
  return [
    ada.sends(poll.join, { name: "Alex" }),
    ben.sees(poll.firstIsMine, false),
    ben.presses(button("Join poll")),
    ada.sees(poll.names, ["Alex", "Alex"]),
    ada.sees(poll.firstIsMine, true),
    ada.sees(poll.lastIsMine, false),
    ben.sees(poll.lastIsMine, true),
  ];
});
