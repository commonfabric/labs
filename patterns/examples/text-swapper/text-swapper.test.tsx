/** A second writer can change a label while the first writer edits it. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import TextSwapper from "./main.tsx";

/** Save restores a snapshot and Cancel keeps the concurrent edit. */
export const labels =
  test("swaps labels and edits either side independently", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Bert");
    const app = TextSwapper({});
    return [
      owner.sees(app.leftText, "Hello"),
      owner.sees(app.rightText, "World"),
      owner.sees(app.modalOpen, false),
      owner.sees(app.editValue, ""),
      owner.lacks(button("Save")),
      owner.presses(button("⇄ Swap")),
      owner.sees(app.leftText, "World"),
      owner.sees(app.rightText, "Hello"),
      owner.presses(button("World")),
      owner.sees(app.modalOpen, true),
      owner.sees(app.editValue, "World"),
      writer.sees(app.modalOpen, false),
      writer.sees(app.editValue, ""),
      writer.presses(button("World")),
      writer.fills(field("Edit Left Text"), "Changed"),
      writer.presses(button("Save")),
      owner.sees(app.leftText, "Changed"),
      owner.sees(app.editValue, "World"),
      owner.presses(button("Save")),
      owner.sees(app.leftText, "World"),
      owner.sees(app.rightText, "Hello"),
      owner.sees(app.modalOpen, false),
      owner.sees(app.editValue, ""),
      owner.lacks(field("Edit Left Text")),
      owner.presses(button("Hello")),
      owner.sees(app.modalOpen, true),
      owner.sees(app.editValue, "Hello"),
      writer.presses(button("Hello")),
      writer.fills(field("Edit Right Text"), "Changed"),
      writer.presses(button("Save")),
      owner.sees(app.rightText, "Changed"),
      owner.presses(button("Save")),
      owner.sees(app.rightText, "Hello"),
      owner.sees(app.leftText, "World"),
      owner.sees(app.modalOpen, false),
      owner.sees(app.editValue, ""),
      owner.presses(button("Hello")),
      writer.presses(button("Hello")),
      writer.fills(field("Edit Right Text"), "Changed"),
      writer.presses(button("Save")),
      owner.presses(button("Cancel")),
      owner.sees(app.rightText, "Changed"),
      owner.sees(app.modalOpen, false),
      owner.sees(app.editValue, ""),
      owner.lacks(field("Edit Right Text")),
    ];
  });

/** Empty labels remain editable, and a reader cannot change either side. */
export const access =
  test("saves empty strings and refuses reader edits", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Bert");
    const reader = t.reader("Cam");
    const app = TextSwapper({ leftText: "A", rightText: "B" });
    return [
      owner.sends(app.swap, {}),
      reader.sees(app.leftText, "B"),
      writer.sends(app.open, { left: true }),
      writer.sends(app.edit, { value: "" }),
      writer.sends(app.close, { save: true }),
      reader.sees(app.leftText, ""),
      writer.sends(app.open, { left: true }),
      writer.sends(app.edit, { value: "New" }),
      writer.sends(app.close, { save: false }),
      reader.sees(app.leftText, ""),
      owner.presses(button("Edit left label")),
      owner.sees(app.editValue, ""),
      owner.fills(field("Edit Left Text"), "A"),
      owner.presses(button("Save")),
      owner.sees(app.leftText, "A"),
      owner.presses(button("Edit left label")),
      owner.fills(field("Edit Left Text"), ""),
      owner.presses(button("Save")),
      owner.sees(app.leftText, ""),
      owner.presses(button("A")),
      owner.fills(field("Edit Right Text"), "Discard"),
      owner.presses(button("Dismiss")),
      owner.sees(app.modalOpen, false),
      owner.sees(app.editValue, ""),
      reader.sends(app.swap, {}).refused("role"),
      reader.sends(app.open, { left: false }),
      reader.sends(app.edit, { value: "Changed" }),
      reader.sees(app.editValue, "Changed"),
      owner.sees(app.editValue, ""),
      reader.sends(app.close, { save: true }).refused("role"),
      owner.sees(app.leftText, ""),
      owner.sees(app.rightText, "A"),
    ];
  });
