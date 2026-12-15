/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Presents the trusted submit control and its event contract. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- This story has no configurable fields.
export default pattern((_s: PatternState<{}>) => {
  const controls =
    "No interactive controls. The submit button's trusted click carries the typed text in event.target.value. Use it when submitting must authorize an owner-protected write.";
  return {
    name: "cf-submit-input Story",
    controls,
    [UI]: (
      <section style="display:grid;gap:1rem;max-width:400px;padding:1rem">
        <cf-submit-input
          role="group"
          aria-label="Create profile"
          id="story-submit-input"
          placeholder="Your name..."
          buttonText="Create profile"
        />
        <aside role="note">{controls}</aside>
      </section>
    ),
  };
});
