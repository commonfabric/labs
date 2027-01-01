/** Checks a list of counters. All instances of a test are in one space. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import CounterList from "./list.tsx";
import Counter from "./main.tsx";

export const currentValues = test("the list follows each counter", (t) => {
  const ann = t.owner("Ann");
  const first = Counter({ value: 3 });
  const second = Counter({ value: 5 });
  const list = CounterList({});
  return [
    ann.sees(control("p", "", list).textContent, "No counters yet."),
    ann.sends(list.add, { label: "Loaves", counter: first }),
    ann.sends(list.add, { label: " Rolls ", counter: second }),
    ann.sends(list.add, { label: " ", counter: second }).refused("handler"),
    ann.sees(button("Increment Rolls", list).all["data-pending-text"], [
      "Rolls: 6",
    ]),
    ann.sends(second.increment, {}),
    ann.sees(button("Decrement Rolls", list).all["data-pending-text"], [
      "Rolls: 5",
    ]),
    ann.sees(control("span", "", list).all.textContent, [
      "Loaves: 3",
      "Rolls: 6",
    ]),
  ];
});

export const stars = test("a star marks one entry", (t) => {
  const ann = t.owner("Ann");
  const counter = Counter({ value: 3 });
  const list = CounterList({});
  return [
    ann.sends(list.add, { label: "Loaves", counter }),
    ann.sends(list.add, { label: "Rolls", counter }),
    ann.sees(button("Star Rolls", list).all["data-pending-text"], ["★"]),
    ann.presses(button("Star Rolls", list)),
    ann.sees(button("Unstar Rolls", list).all["data-pending-text"], ["☆"]),
    ann.lacks(button("Unstar Loaves", list)),
    ann.presses(button("Unstar Rolls", list)),
    ann.lacks(button("Unstar Rolls", list)),
  ];
});

export const matchingLabels =
  test("equal entries scope star and value previews to their own item", (t) => {
    const ann = t.owner("Ann");
    const counter = Counter({ value: 3 });
    const list = CounterList({});
    return [
      ann.sends(list.add, { label: "Rolls", counter }),
      ann.sends(list.add, { label: "Rolls", counter }),
      ann.sees(button("Increment Rolls", list).all["data-pending-scope"], [
        "item",
        "item",
      ]),
      ann.sees(button("Increment Rolls", list).all["data-pending-group"], [
        "value",
        "value",
      ]),
      ann.sees(button("Decrement Rolls", list).all["data-pending-group"], [
        "value",
        "value",
      ]),
      ann.sees(button("Star Rolls", list).all["data-pending-group"], [
        "star",
        "star",
      ]),
    ];
  });
