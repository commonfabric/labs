import { button, field, test } from "@commonfabric/pattern-language/test";

import Bench from "./bench.tsx";
import Machine from "./main.tsx";
import Profile from "./profile.fixture.tsx";

export const bench =
  test("each person builds their own panels at the bench", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const b = Bench({});
    return [
      ada.fills(field("Your name", b), "Priya"),
      ada.presses(button("Start a pegboard", b)),
      ben.sends(b.street, { builder: "Juno" }),
      ada.sees(b.works, (works) => works.length === 2),
      ben.sends(b.clear, ({ read }) => ({ work: read(b.works)[0] })).refused(
        "handler",
      ),
      ada.sends(b.hang, ({ read }) => ({ work: read(b.works)[0] })).refused(
        "handler",
      ),
      ben.sends(b.clear, ({ read }) => ({ work: read(b.works)[1] })),
      ada.sees(b.works, (works) => works.length === 1),
    ];
  });

export const connecting =
  test("only the owner connects the bench to a machine", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const machine = Machine({});
    const b = Bench({});
    return [
      ben.sends(b.connect, { machine }).refused("role"),
      ada.sends(b.connect, { machine }),
    ];
  });

export const signing =
  test("a cover carries the name in the builder's profile", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const card = Profile({});
    const b = Bench({ profile: card });
    return [
      ada.sends(card.rename, { displayName: "Ada of the Workshop" }),
      ada.lacks(field("Your name", b)),
      ada.presses(button("Start a pegboard", b)),
      ben.fills(field("Your name", b), "Ben"),
      ben.presses(button("Start a street", b)),
      ada.sees(
        b.works,
        (works) =>
          works.length === 2 && works[0].profile !== undefined &&
          works[1].profile === undefined,
      ),
    ];
  });
