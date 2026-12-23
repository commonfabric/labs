/** Exercises the roster with missing and explicitly supplied Home profiles. */

import { button, mockFile, test } from "@commonfabric/pattern-language/test";

import { ProfileFixture as Profile } from "./profile.fixture.tsx";
import { LunchPoll } from "./main.tsx";

/** A missing name leaves the poll open to a later join. */
export const missing = test("refuses a join without a display name", (t) => {
  const owner = t.owner("Owner");
  const poll = LunchPoll({});
  return [
    owner.sends(poll.join, { name: "    " }).refused("handler"),
    owner.sees(poll.people, []),
    owner.sees(poll.joined, false),
    owner.sees(poll.isHost, false),
  ];
});

/** The first principal joins only once and can manage the poll. */
export const join =
  test("uses the authenticated profile to join and host", (t) => {
    const owner = t.owner("Owner");
    const guest = t.writer("Guest");
    const card = Profile({});
    const poll = LunchPoll({ profile: card });
    const picture = [{ name: "a.png", file: mockFile("image/png", "png") }];
    const text = [{ name: "a.txt", file: mockFile("text/plain", "text") }];
    return [
      owner.sends(card.rename, { displayName: "  Ada  " }),
      owner.presses(button("Join poll", poll)),
      owner.sees(poll.joined, true),
      owner.sees(poll.isHost, true),
      owner.sends(poll.join, { name: "Ada" }),
      guest.sees(poll.isHost, false),
      guest.sends(poll.claimHost, undefined).refused("handler"),
      guest.sees(poll.joined, false),
      guest.sends(poll.join, { name: "Ada" }),
      guest.sees(poll.joined, true),
      guest.sees(poll.isHost, false),
      guest.presses(button("Claim host", poll)),
      owner.sees(poll.isHost, false),
      guest.sees(poll.isHost, true),
      guest.sends(poll.addOption, { detail: { value: "Ramen" } }),
      guest.sends(poll.addOption, { detail: { value: "Ramen" } }).refused(
        "handler",
      ),
      guest.sends(
        poll.storeImage,
        ({ read }) => ({ option: read(poll.options)[0], files: text }),
      ).refused("handler"),
      owner.sends(
        poll.storeImage,
        ({ read }) => ({ option: read(poll.options)[0], files: picture }),
      ).refused("handler"),
      // The host edits one option while the picture of another arrives.
      guest.sends(poll.addOption, { detail: { value: "Tacos" } }),
      guest.presses(button("Manage option", poll)),
      guest.sends(
        poll.storeImage,
        ({ read }) => ({ option: read(poll.options)[1], files: picture }),
      ),
      owner.sees(
        poll.options,
        (options) =>
          options[0].image === undefined && options[1].image !== undefined,
      ),
    ];
  });

/** Each vote button is named by the color it casts. */
export const vote = test("casts the color named on the button", (t) => {
  const owner = t.owner("Owner");
  const poll = LunchPoll({});
  return [
    owner.sends(poll.join, { name: "Ada" }),
    owner.sends(poll.addOption, { detail: { value: "Ramen" } }),
    owner.presses(button("yellow", poll)),
    owner.sees(poll.votes, [{ mark: { color: "yellow" } }]),
    owner.presses(button("green", poll)),
    owner.sees(poll.votes, [{ mark: { color: "green" } }]),
  ];
});
