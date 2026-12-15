/** Extra controls for a row host that has loaded the cell runtime. */

import { register, registerRowComponents } from "./row-components.ts";

/**
 * Registers the complete set in hosts with the cell runtime. Load these
 * modules after adoption because some register nested elements on import.
 */
export async function registerRowComponentsWithRuntime() {
  registerRowComponents();
  const [
    { CFCellLink },
    { CFCodeEditor },
    { CFProfileBadge },
    { CFSubmitInput },
  ] = await Promise.all([
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-cell-link/cf-cell-link.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-code-editor/cf-code-editor.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-profile-badge/cf-profile-badge.ts"),
    // deno-lint-ignore cf-imports/no-inline-module-import -- Requires the cell runtime.
    import("./components/cf-submit-input/cf-submit-input.ts"),
  ]);
  register({
    "cf-cell-link": CFCellLink,
    "cf-code-editor": CFCodeEditor,
    "cf-profile-badge": CFProfileBadge,
    "cf-submit-input": CFSubmitInput,
  });
}
