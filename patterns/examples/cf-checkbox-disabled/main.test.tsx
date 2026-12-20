import { button, control, test } from "@commonfabric/pattern-language/test";

import CfCheckboxDisabled from "./main.tsx";

/** Checks the exported state and rendered message after each button press. */
export const toggle =
  test("disables and re-enables the probe checkbox", (t) => {
    const owner = t.owner("Ada");
    const probe = CfCheckboxDisabled({});
    return [
      owner.sees(probe.controlDisabled, false),
      owner.fills(control("status", "Checkbox enabled", probe), ""),
      owner.presses(button("Toggle disabled", probe)),
      owner.sees(probe.controlDisabled, true),
      owner.fills(control("status", "Checkbox disabled", probe), ""),
      owner.presses(button("Toggle disabled", probe)),
      owner.sees(probe.controlDisabled, false),
      owner.fills(control("status", "Checkbox enabled", probe), ""),
    ];
  });
