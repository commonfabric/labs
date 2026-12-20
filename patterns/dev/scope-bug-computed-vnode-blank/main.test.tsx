/** Renders object and string styles beside a conditional name field. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Subject from "./main.tsx";

/** Check both styles and each block before and after a tick. */
export const sections =
  test("switches the background and hides only the name field", (t) => {
    const owner = t.owner("Ada");
    const subject = Subject({ name: "Ada" });
    return [
      owner.sees(subject.name, "Computed-VNode blank-render repro"),
      owner.sees(subject.counter, 0),
      owner.fills(control("status", "Counter: 0"), ""),
      owner.sees(subject.box, { backgroundColor: "#dbeafe" }),
      owner.sees(
        subject.css,
        "padding: 8px; background-color: #dbeafe; border-radius: 4px;",
      ),
      owner.fills(control("note", "W1 content"), ""),
      owner.fills(control("note", "W2 content"), ""),
      owner.fills(control("note", "Block A — counter is zero"), ""),
      owner.fills(control("note", "Block B — counter mod 2 is 0"), ""),
      owner.fills(control("note", "Block C — counter squared is 0"), ""),
      owner.fills(control("note", "Block D — counter == 5? no"), ""),
      owner.sees(subject.fieldValue, "Ada"),
      owner.fills(control("status", "Name: Ada"), ""),
      owner.lacks(control("note", "Input hidden on odd ticks")),
      owner.fills(field("Name"), "Ada"),
      owner.presses(button("Tick")),
      owner.sees(subject.counter, 1),
      owner.fills(control("status", "Counter: 1"), ""),
      owner.sees(subject.box, { backgroundColor: "#fde68a" }),
      owner.sees(
        subject.css,
        "padding: 8px; background-color: #fde68a; border-radius: 4px;",
      ),
      owner.fills(control("note", "W1 content"), ""),
      owner.fills(control("note", "W2 content"), ""),
      owner.fills(control("note", "Block A — counter is positive"), ""),
      owner.fills(control("note", "Block B — counter mod 2 is 1"), ""),
      owner.fills(control("note", "Block C — counter squared is 1"), ""),
      owner.fills(control("note", "Block D — counter == 5? no"), ""),
      owner.sees(subject.fieldValue, "Ada"),
      owner.fills(control("status", "Name: Ada"), ""),
      owner.lacks(field("Name")),
      owner.fills(control("note", "Input hidden on odd ticks"), ""),
      owner.presses(button("Tick")),
      owner.fills(field("Name"), "Bea"),
      owner.fills(control("status", "Name: Bea"), ""),
      owner.presses(button("Tick")),
      owner.presses(button("Tick")),
      owner.presses(button("Tick")),
      owner.fills(control("note", "Block D — counter == 5? yes"), ""),
    ];
  });
