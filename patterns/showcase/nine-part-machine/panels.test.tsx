import { button, test } from "@commonfabric/pattern-language/test";

import Crossing from "./panels/crossing.tsx";
import Lanes from "./panels/lanes.tsx";
import Lift from "./panels/lift.tsx";
import Museum from "./panels/museum.tsx";
import Pegboard from "./panels/pegboard.tsx";
import Persuasion from "./panels/persuasion.tsx";
import Salon from "./panels/salon.tsx";
import Street from "./panels/street.tsx";
import Untitled from "./panels/untitled.tsx";

export const salon =
  test("the salon never gives two marbles the same cut", (t) => {
    const ada = t.owner("Ada");
    const eve = t.sender("Eve");
    const p = Salon({});
    return [
      ada.sees(p.done, false),
      ada.sends(p.turn, undefined).refused("handler"),
      eve.sends(p.take, {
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
      eve.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.done, false),
      ada.sends(p.turn, undefined),
      ada.sees(p.done, true),
      ada.sees(p.marble, {
        run: 1,
        hair: "quiff",
        height: "low",
        pace: "slow",
      }),
      ada.sends(p.turn, undefined).refused("handler"),
      ada.sends(p.take, {
        marble: {
          run: 2,
          stop: 1,
          height: "high",
          pace: "fast",
          coat: "teal",
          hair: "quiff",
          pocket: "a bun",
        },
      }),
      ada.sees(p.done, false),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.marble, { run: 2, hair: "beehive", coat: "teal" }),
      ada.sees(p.turns, 8),
    ];
  });

export const untitled = test("Gethin has a new excuse each time", (t) => {
  const ada = t.owner("Ada");
  const p = Untitled({});
  return [
    ada.sends(p.take, {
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
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "Nothing happens."),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.done, true),
    ada.sees(p.marble, { height: "low", pace: "fast" }),
    ada.sends(p.turn, undefined).refused("handler"),
    ada.sends(p.take, {
      marble: {
        run: 2,
        stop: 1,
        height: "high",
        pace: "fast",
        coat: "teal",
        hair: "quiff",
        pocket: "a bun",
      },
    }),
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "Nothing happens again."),
  ];
});

export const persuasion =
  test("the owl needs a second reason, and remembers", (t) => {
    const ada = t.owner("Ada");
    const p = Persuasion({});
    return [
      ada.sends(p.take, {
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
      ada.sees(p.says, "The owl says: Who?"),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.says, "The owl says: Give me one good reason."),
      ada.sends(p.turn, undefined),
      ada.sees(p.done, false),
      ada.sends(p.turn, undefined),
      ada.sees(p.done, true),
      ada.sees(p.marble, { height: "low", pace: "steady" }),
      ada.sends(p.take, {
        marble: {
          run: 2,
          stop: 1,
          height: "high",
          pace: "fast",
          coat: "teal",
          hair: "quiff",
          pocket: "a bun",
        },
      }),
      ada.sees(p.says, "The owl says: You again."),
    ];
  });

export const cup = test("a cup tips over at the third marble", (t) => {
  const ada = t.owner("Ada");
  const p = Pegboard({ builder: "Priya" });
  return [
    ada.sends(p.place, { kind: "cup", col: 0, row: 1 }),
    ada.sends(p.take, {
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
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "The cup says one."),
    ada.sends(p.take, {
      marble: {
        run: 3,
        stop: 1,
        height: "middle",
        pace: "slow",
        coat: "yellow",
        hair: "",
        pocket: "",
      },
    }),
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "The cup says two, and creaks."),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.marble, { height: "middle" }),
    ada.sends(p.take, {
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
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "Three. The cup has had enough of this."),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.done, true),
    ada.sees(p.marble, { height: "low" }),
  ];
});

export const board =
  test("only whoever placed the first part moves the parts", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const p = Pegboard({ builder: "Ben" });
    return [
      ben.sends(p.place, { kind: "ramp", col: 1, row: 1 }),
      ben.sends(p.place, { kind: "spring", col: 3, row: 2 }),
      ada.sends(p.place, { kind: "bell", col: 2, row: 2 }).refused("handler"),
      ada.lacks(button("Build", p)),
      ben.sends(p.place, { kind: "bell", col: 9, row: 2 }).refused("handler"),
      ben.sends(p.place, { kind: "bell", col: 1, row: 0.5 }).refused("handler"),
      ben.presses(button("Build", p)),
      ben.sends(p.pick, { kind: "bell" }),
      ben.presses(button("Column 3, row 3", p)),
      ben.presses(button("Done", p)),
      ada.sees(p.parts, [
        { kind: "ramp", col: 1 },
        { kind: "spring", col: 3 },
        { kind: "bell", col: 2 },
      ]),
      ada.sends(p.take, {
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
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.says, "Down the ramp."),
      ada.sends(p.turn, undefined),
      ada.sees(p.says, "Ding. Nobody comes to the door."),
      ada.sends(p.turn, undefined),
      ada.sees(p.marble, { height: "middle" }),
      ben.sends(p.place, { kind: "bell", col: 2, row: 2 }),
      ben.sees(p.parts, (parts) => parts.length === 2),
    ];
  });

export const lanes = test("pins stay down until all six are down", (t) => {
  const ada = t.owner("Ada");
  const p = Lanes({});
  return [
    ada.sends(p.take, {
      marble: {
        run: 2,
        stop: 1,
        height: "high",
        pace: "fast",
        coat: "teal",
        hair: "quiff",
        pocket: "a bun",
      },
    }),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "Three pins! Somebody must have flicked it in here."),
    ada.sends(p.turn, undefined),
    ada.sees(p.done, true),
    ada.sees(p.marble, { height: "middle", pace: "steady", hair: "quiff" }),
    ada.sends(p.take, {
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
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "Two pins. Lena writes 2 and underlines her own 300."),
    ada.sends(p.take, {
      marble: {
        run: 2,
        stop: 1,
        height: "high",
        pace: "fast",
        coat: "teal",
        hair: "quiff",
        pocket: "a bun",
      },
    }),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(
      p.says,
      "*A strike, if you count every marble since the last one.",
    ),
    ada.sends(p.take, {
      marble: {
        run: 3,
        stop: 1,
        height: "middle",
        pace: "slow",
        coat: "yellow",
        hair: "",
        pocket: "",
      },
    }),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.says, "One pin, out of politeness."),
  ];
});

export const street =
  test("the bakery gives a bun and the dog eats it", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const p = Street({ builder: "Juno" });
    return [
      ada.sends(p.build, { kind: "bakery", plot: 0 }),
      ada.sends(p.build, { kind: "dog", plot: 2 }),
      ben.sends(p.build, { kind: "pond", plot: 3 }).refused("handler"),
      ada.sends(p.build, { kind: "pond", plot: 4 }).refused("handler"),
      ben.sends(p.take, {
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
      ben.sends(p.turn, undefined),
      ada.sees(p.says, "The bakery gives the marble a bun."),
      ben.sends(p.turn, undefined),
      ada.sees(p.says, "Nothing is built here yet. The marble admires it."),
      ben.sends(p.turn, undefined),
      ada.sees(p.says, "The dog has eaten the bun. It is a good dog."),
      ben.sends(p.turn, undefined),
      ada.sees(p.done, true),
      ada.sees(p.marble, { pocket: "", height: "low" }),
      ben.sends(p.take, {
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
      ben.sends(p.turn, undefined),
      ben.sends(p.turn, undefined),
      ben.sends(p.turn, undefined),
      ada.sees(p.says, "The dog is still full from last time."),
      ben.sends(p.turn, undefined),
      ada.sees(p.marble, { pocket: "a bun" }),
    ];
  });

export const lift = test("the lift lets nobody out where they got in", (t) => {
  const ada = t.owner("Ada");
  const p = Lift({});
  return [
    ada.sends(p.take, {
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
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.done, false),
    ada.sends(p.turn, undefined),
    ada.sees(p.done, true),
    ada.sees(p.marble, { height: "low", pace: "slow" }),
    ada.sends(p.take, {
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
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sends(p.turn, undefined),
    ada.sees(p.marble, { height: "high" }),
  ];
});

export const crossing =
  test("the wind takes the hair and the sea rises", (t) => {
    const ada = t.owner("Ada");
    const p = Crossing({});
    return [
      ada.sends(p.take, {
        marble: {
          run: 2,
          stop: 1,
          height: "high",
          pace: "fast",
          coat: "teal",
          hair: "quiff",
          pocket: "a bun",
        },
      }),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(
        p.says,
        "The wind takes the quiff. A fish has wanted one for ages.",
      ),
      ada.sends(p.turn, undefined),
      ada.sees(p.done, true),
      ada.sees(p.marble, { hair: "wet", height: "low", pocket: "a bun" }),
      ada.sends(p.take, {
        marble: {
          run: 3,
          stop: 1,
          height: "middle",
          pace: "slow",
          coat: "yellow",
          hair: "",
          pocket: "",
        },
      }),
      ada.sees(p.says, "The sea is one marble higher than last time."),
      ada.sends(p.take, {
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
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.marble, { hair: "wet", height: "middle" }),
    ];
  });

export const museum =
  test("the museum sells a postcard to empty pockets", (t) => {
    const ada = t.owner("Ada");
    const p = Museum({});
    return [
      ada.sends(p.take, {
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
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.done, true),
      ada.sees(p.marble, { pocket: "a postcard of itself", height: "middle" }),
      ada.sends(p.take, {
        marble: {
          run: 2,
          stop: 1,
          height: "high",
          pace: "fast",
          coat: "teal",
          hair: "quiff",
          pocket: "a bun",
        },
      }),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sends(p.turn, undefined),
      ada.sees(p.marble, { pocket: "a bun" }),
    ];
  });
