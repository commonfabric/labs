// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring entry point.
import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { displayName, initials } from "./presentation.ts";

/** Shows a participant's current name and marks the viewer's own card. */
export const IdentityCard = pattern(
  (state: PatternState<{ name: string; self: boolean }>) => ({
    [UI]: (
      <span
        title={state.name}
        style={{
          display: "inline-flex",
          alignItems: "center",
          gap: "6px",
          borderRadius: "24px",
          padding: "3px 10px 3px 3px",
          fontSize: "12px",
          fontWeight: 600,
          color: "#20513c",
          backgroundColor: state.self ? "#dbf0e2" : "#f1f5ef",
          borderStyle: "solid",
          borderWidth: "1px",
          borderColor: state.self ? "#76b797" : "#e1e9e2",
        }}
      >
        <span style="display:inline-flex;align-items:center;justify-content:center;min-width:24px;height:24px;border-radius:50%;background-color:#2f6f4e;color:white;font-size:11px">
          {initials(state.name)}
        </span>
        {displayName(state.name)}
        {state.self ? " · you" : ""}
      </span>
    ),
  }),
);
