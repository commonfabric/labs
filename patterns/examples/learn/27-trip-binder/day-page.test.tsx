/** Uses one page of the binder without a binder. */

import { button, control, test } from "@commonfabric/pattern-language/test";
import { DayPage } from "./day-page.tsx";

export const plans =
  test("puts plans in order and strikes off what is done", (t) => {
    const ada = t.owner("Ada");
    const page = DayPage({ place: "Alfama" });
    return [
      ada.sees(page.left, 0),
      ada.sends(page.add, { line: "14:00 Lunch" }),
      ada.sends(page.add, { line: " 9:30  Fado museum " }),
      ada.sends(page.add, { line: "Look for tiles" }),
      ada.sees(page.plans, [
        { time: "", text: "Look for tiles" },
        { time: "09:30", text: "Fado museum" },
        { time: "14:00", text: "Lunch" },
      ]),
      ada.sees(page.left, 3),
      ada.sends(page.check, ({ read }) => ({
        plan: read(page.plans)[1],
        done: true,
      })),
      ada.sees(page.left, 2),
      ada.presses(button("Remove what is done")),
      ada.sees(page.plans, [{ text: "Look for tiles" }, { text: "Lunch" }]),
      ada.lacks(button("Remove what is done")),
      ada.sends(page.add, { line: "   " }).refused("handler"),
    ];
  });

export const together = test("two people tick the same plan", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = DayPage({
    place: "Alfama",
    plans: [{ time: "", text: "Fado", done: false }],
  });
  return [
    // Both pages showed an empty box when Ada and Ben pressed it.
    ada.sends(page.check, ({ read }) => ({
      plan: read(page.plans)[0],
      done: true,
    })),
    ben.sends(page.check, ({ read }) => ({
      plan: read(page.plans)[0],
      done: true,
    })),
    ben.sees(page.left, 0),
    ben.presses(control("checkbox", "Done: Fado")),
    ada.sees(page.left, 1),
    ada.lacks(button("Remove what is done")),
  ];
});

export const noSuchTime = test("keeps an impossible time in the text", (t) => {
  const ada = t.owner("Ada");
  const page = DayPage({ place: "Alfama" });
  return [
    ada.sends(page.add, { line: "24:10 Night bus" }),
    ada.sees(page.plans, [{ time: "", text: "24:10 Night bus" }]),
  ];
});
