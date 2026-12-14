// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Landing page and public exports for reviewed surfaces. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export * from "../../system/cfc/trusted-surfaces/mod.ts";

// deno-lint-ignore ban-types -- This index has no configurable fields.
export default pattern((_s: PatternState<{}>) => ({
  name: "CFC Trusted Surfaces",
  [UI]: (
    <cf-screen title="CFC Trusted Surfaces">
      <cf-card>
        <cf-vstack slot="content" gap="2">
          <h2>Reusable trusted sub-UIs</h2>
          <span>
            Import the named exports from patterns/system/cfc to embed reviewed
            trusted surfaces inside broader host patterns.
          </span>
        </cf-vstack>
      </cf-card>
    </cf-screen>
  ),
}));
