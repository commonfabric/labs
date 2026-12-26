import { button, test } from "@commonfabric/pattern-language/test";

import BoxOffice from "./box-office.tsx";
import Machine from "./main.tsx";
import Profile from "./profile.fixture.tsx";

// `cf test` cannot run a handler that sends to another instance, so this stops
// where the box office passes the name on.
export const seats = test("a seat is offered under one's own name", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const card = Profile({});
  const machine = Machine({});
  const office = BoxOffice({ profile: card });
  return [
    ada.sends(card.rename, { displayName: "Ada of the Workshop" }),
    ben.sends(office.connect, { machine }).refused("policy"),
    ada.sends(office.connect, { machine }),
    ada.sees(office.name, "Ada of the Workshop"),

    // Here the box office gives Ben the profile of somebody else.
    ben.sees(office.name, ""),
    ben.sends(office.sit, undefined).refused("handler"),

    // Under the name from the profile, there is nothing left to press.
    ada.sends(machine.sit, { name: "Ada of the Workshop" }),
    ada.lacks(button("Take a seat as Ada of the Workshop", office)),
    ben.sees(machine.people, [{ name: "Ada of the Workshop", seated: true }]),
  ];
});

export const nameless = test("nobody sits without a profile", (t) => {
  const ada = t.owner("Ada");
  const office = BoxOffice({});
  return [ada.sends(office.sit, undefined).refused("handler")];
});
