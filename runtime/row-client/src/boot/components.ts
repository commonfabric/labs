/** Upgrades display wrappers only after the first screen has been checked. */

import { registerRowComponents } from "../../../ui/src/v2/row-components.ts";

import { registerRowControls } from "../bindings/controls.ts";

/** Registers the concrete components once the host accepts the first screen. */
export function registerComponents() {
  registerRowControls();
  registerRowComponents();
}
