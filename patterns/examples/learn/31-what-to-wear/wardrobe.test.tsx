/** Hangs a new garment up and gives it away. */

import { button, test } from "@commonfabric/pattern-language/test";
import { Wardrobe } from "./wardrobe.tsx";

export const hangsAndGives = test("hangs up, and gives away", (t) => {
  const ada = t.owner("Ada");
  const wardrobe = Wardrobe({ clothes: [] });
  return [
    ada.sends(wardrobe.hang, { name: " ", kind: "scarf", feel: "cold" })
      .refused("handler"),
    ada.sends(wardrobe.hang, {
      name: " Silk scarf ",
      kind: "scarf",
      feel: "cold",
    }),
    ada.sees(wardrobe.clothes, [
      { name: "Silk scarf", kind: "scarf", from: 4, to: 11 },
    ]),
    ada.presses(button("Give away Silk scarf")),
    ada.sees(wardrobe.clothes, [{ name: "Silk scarf", gone: true }]),
    ada.presses(button("Take back Silk scarf")),
    ada.sees(wardrobe.clothes, [{ gone: false }]),
  ];
});
