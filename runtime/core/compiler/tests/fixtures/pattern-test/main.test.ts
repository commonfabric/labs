import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import Tasting from "./main.tsx";

export const countedOnce = test("a vote is counted once", (t) => {
  const ada = t.owner("ada");
  const ben = t.writer("ben");
  const tasting = Tasting({ title: "Autumn flavors" });

  return [
    ada.fills(field("New flavor"), "plum"),
    ada.presses(button("Add flavor")),
    ben.lacks(button("Add flavor")),
    ben.sends(tasting.vote, ({ read }) => ({
      flavor: read(tasting.flavors)[0],
    })),
    ben.sends(tasting.vote, { flavor: "fig" }).refused("handler"),
    ada.sees(tasting.tally, [{ name: "plum", votes: 1 }]),
    wait({ hours: 25 }),
    ben.sends(tasting.close, {}).refused("policy"),
  ];
});
