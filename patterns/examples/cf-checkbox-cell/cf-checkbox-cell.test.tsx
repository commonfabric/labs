/** Compares two initial states and activates each checkbox in the rendered view. */

import { control, test } from "@commonfabric/pattern-language/test";

import CheckboxDemo from "./main.tsx";

/** A fill with no input binding checks the exact text of the unique status node. */
export const features =
  test("toggles the tracked feature independently of the simple one", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const off = CheckboxDemo({ simpleEnabled: false, trackedEnabled: false });
    const on = CheckboxDemo({ simpleEnabled: true, trackedEnabled: false });
    return [
      ada.sees(off.name, "Checkbox Demo"),
      ada.fills(control("status", "⚠ Feature is disabled", off), ""),
      ada.fills(control("status", "✓ Feature is enabled!", on), ""),
      ada.sees(off.trackedEnabled, false),
      ada.fills(control("status", "Value: ⚠ Disabled", off), ""),
      ada.presses(control("checkbox", "Enable Tracked Feature", off)),
      ada.sees(off.trackedEnabled, true),
      ada.fills(control("status", "Value: ✓ Enabled", off), ""),
      ada.fills(control("log", "Checkbox toggled to true", off), ""),
      ben.sees(off.trackedEnabled, true),
      ben.lacks(control("log", "Checkbox toggled to true", off)),
      ada.presses(control("checkbox", "Enable Tracked Feature", off)),
      ada.sees(off.trackedEnabled, false),
      ada.sees(off.simpleEnabled, false),
      ada.fills(control("status", "Value: ⚠ Disabled", off), ""),
      ada.fills(control("log", "Checkbox toggled to false", off), ""),
      ben.presses(control("checkbox", "Enable Simple Feature", off)),
      ada.sees(off.simpleEnabled, true),
      ada.sees(off.trackedEnabled, false),
      ada.fills(control("status", "✓ Feature is enabled!", off), ""),
      ben.presses(control("checkbox", "Enable Simple Feature", on)),
      ada.sees(on.simpleEnabled, false),
      ada.sees(off.simpleEnabled, true),
    ];
  });
