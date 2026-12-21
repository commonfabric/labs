/** Two voters share a display name and keep separate identities. */

import { button, test } from "@commonfabric/pattern-language/test";

import { LunchPoll } from "./main.tsx";
import { ProfileFixture } from "./profile.fixture.tsx";

export const roster = test("Lunch Poll distinguishes namesakes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = ProfileFixture({});
  const poll = LunchPoll({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Alex" }),
    ben.presses(button("Join poll", poll)).refused("handler"),
    ben.sees(poll.joined, false),
    ada.presses(button("Join poll", poll)),
    ada.sees(poll.joined, true),
    ben.sees(poll.joined, false),
    ben.sends(poll.join, { name: "Alex" }),
    ben.sees(poll.joined, true),
    ada.sees(
      poll.people,
      (people) =>
        people.length === 2 && people[0].joinedName === "Alex" &&
        people[1].joinedName === "Alex" &&
        people[0].principal !== people[1].principal,
    ),
  ];
});
