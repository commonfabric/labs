import { button, test } from "@commonfabric/pattern-language/test";

import Machine from "./main.tsx";
import Salon from "./panels/salon.tsx";
import Untitled from "./panels/untitled.tsx";

export const hanging =
  test("panels hang in the order somebody gives them", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const m = Machine({});
    const salon = Salon({});
    const untitled = Untitled({});
    return [
      ada.sends(m.add, { panel: salon }),
      ben.sends(m.add, { panel: untitled }),
      ben.sends(m.add, { panel: salon }).refused("handler"),
      ada.sees(m.windows, [{ builder: "Consuelo" }, { builder: "Gethin" }]),
      ada.sees(m.slots, (slots) => slots[0].hung !== slots[1].hung),
      ben.sends(m.earlier, ({ read }) => ({ slot: read(m.slots)[1] })),
      ada.sees(m.windows, [{ builder: "Gethin" }, { builder: "Consuelo" }]),
      ben.sends(m.earlier, ({ read }) => ({ slot: read(m.slots)[0] })),
      ada.sees(m.windows, [{ builder: "Gethin" }, { builder: "Consuelo" }]),
      ben.sends(m.later, ({ read }) => ({ slot: read(m.slots)[0] })),
      ben.sends(m.later, ({ read }) => ({ slot: read(m.slots)[1] })),
      ada.sees(m.windows, [{ builder: "Consuelo" }, { builder: "Gethin" }]),
      ada.sends(m.takeOut, ({ read }) => ({ slot: read(m.slots)[0] })),
      ada.sees(m.windows, [{ builder: "Gethin" }]),
    ];
  });

export const covers =
  test("the crank does nothing while the covers are on", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const eve = t.sender("Eve");
    const m = Machine({});
    return [
      ada.lacks(button("Turn the crank", m)),
      ben.sends(m.crank, undefined).refused("handler"),
      eve.sends(m.uncover, undefined).refused("not-found"),
      ben.presses(button("Take the covers off", m)),
      ada.sees(m.open, true),
      eve.sends(m.crank, undefined).refused("handler"),
      ada.sends(m.cover, undefined),
      ada.sees(m.open, false),
    ];
  });

export const finding =
  test("the marble is wherever the latest one was handed", (t) => {
    const ada = t.owner("Ada");
    const m = Machine({});
    const salon = Salon({});
    const untitled = Untitled({});
    return [
      ada.sends(m.add, { panel: salon }),
      ada.sends(m.add, { panel: untitled }),
      ada.sees(m.window, 0),
      ada.sees(m.run, 0),
      ada.sends(salon.take, {
        marble: {
          run: 1,
          stop: 1,
          height: "middle",
          pace: "steady",
          coat: "orange",
          hair: "",
          pocket: "",
        },
      }),
      ada.sees(m.window, 1),
      ada.sees(m.run, 1),
      ada.sends(untitled.take, {
        marble: {
          run: 1,
          stop: 2,
          height: "low",
          pace: "slow",
          coat: "orange",
          hair: "quiff",
          pocket: "",
        },
      }),
      ada.sees(m.window, 2),
      ada.sends(m.later, ({ read }) => ({ slot: read(m.slots)[0] })),
      ada.sees(m.window, 1),
      ada.sees(m.windows, [{ builder: "Gethin", run: 1, done: false }, {
        builder: "Consuelo",
      }]),
    ];
  });

export const turning =
  test("the machine names whoever turned the crank", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const m = Machine({});
    const salon = Salon({});
    return [
      ada.sends(m.add, { panel: salon }),
      ben.sees(m.turner, ""),
      ada.sends(salon.take, {
        marble: {
          run: 1,
          stop: 1,
          height: "middle",
          pace: "steady",
          coat: "orange",
          hair: "",
          pocket: "",
        },
      }),
      ben.sees(m.turner, "somebody without a seat"),

      // Taking a seat also names a person on what they did before.
      ada.lacks(button("Leave my seat", m)),
      ada.sends(m.sit, { name: "" }).refused("handler"),
      ada.sends(m.sit, { name: "Ada" }),
      ben.sees(m.turner, "Ada"),
      ada.presses(button("Leave my seat", m)),
      ben.sees(m.people, [{ name: "Ada", seated: false }]),
      ben.sees(m.turner, "Ada"),
      ada.presses(button("Take my seat again", m)),
      ben.sees(m.people, [{ name: "Ada", seated: true }]),
      ada.sends(m.sit, { name: "Ada of the Workshop" }),
      ben.sees(m.people, [{ name: "Ada of the Workshop", seated: true }]),
      ben.sends(salon.turn, undefined),
      ada.sees(m.turner, "somebody without a seat"),
    ];
  });
