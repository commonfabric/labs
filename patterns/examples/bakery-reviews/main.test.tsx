/** Checks which reviews each member's page holds. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import BakeryReviews from "./main.tsx";

/** The baker reads every review and a customer reads their own. */
export const ownReviews = test("a customer reads their own review", (t) => {
  const lee = t.owner("Lee");
  const sam = t.writer("Sam");
  const kim = t.writer("Kim");
  const app = BakeryReviews({ baker: lee });
  return [
    sam.fills(field("Review"), "Too sweet"),
    sam.presses(button("One star")),
    kim.fills(field("Review"), "Perfect glaze"),
    kim.presses(button("Five stars")),
    lee.sees(control("note", "Review", app).all.textContent, [
      "1 of 5: Too sweet",
      "5 of 5: Perfect glaze",
    ]),
    sam.sees(control("note", "Review", app).all.textContent, [
      "1 of 5: Too sweet",
    ]),
    kim.sees(control("note", "Review", app).all.textContent, [
      "5 of 5: Perfect glaze",
    ]),
  ];
});

/** A total needs every review, so only the baker is shown one. */
export const total = test("the baker reads the total", (t) => {
  const lee = t.owner("Lee");
  const sam = t.writer("Sam");
  const app = BakeryReviews({ baker: lee });
  return [
    sam.sends(app.add, { text: "Too sweet", stars: 1 }),
    lee.sends(app.add, { text: "Try the new glaze", stars: 5 }),
    sam.sends(app.add, { text: "Best ever", stars: 500 }).refused("handler"),
    lee.sees(control("status", "Total").textContent, "6"),
    sam.sees(control("note", "Review", app).all.textContent, [
      "1 of 5: Too sweet",
    ]),
    sam.lacks(control("status", "Total")),
  ];
});
