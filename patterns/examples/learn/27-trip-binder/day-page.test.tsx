/** Uses one page of the binder without a binder. */

import { button, test } from "@commonfabric/pattern-language/test";
import { DayPage } from "./day-page.tsx";

export const plans =
  test("reads the time and strikes off what is done", (t) => {
    const ada = t.owner("Ada");
    const page = DayPage({ place: "Alfama" });
    return [
      ada.sees(page.left, 0),
      ada.sends(page.add, { line: " 9:30  Fado museum " }),
      ada.sends(page.add, { line: "Look for tiles" }),
      ada.sees(page.plans, [
        { time: "09:30", text: "Fado museum" },
        { time: "", text: "Look for tiles" },
      ]),
      ada.sees(page.left, 2),
      ada.sends(page.check, ({ read }) => ({ plan: read(page.plans)[0] })),
      ada.sees(page.left, 1),
      ada.presses(button("Remove Look for tiles")),
      ada.sees(page.left, 0),
      ada.sends(page.add, { line: "   " }).refused("handler"),
    ];
  });
