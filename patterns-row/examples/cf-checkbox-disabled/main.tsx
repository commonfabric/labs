/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Exposes a checkbox's disabled state on the host and in a status message. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Shared state of the probe. */
type Input = {
  /** Whether the checkbox rejects interaction. */
  controlDisabled: Default<boolean, false>;
};

// deno-lint-ignore ban-types -- The toggle takes no event data.
type Click = {};

const toggleDisabled = handler<Click, Input>((_, state) => {
  state.controlDisabled = !state.controlDisabled;
});

/** Toggles the probe independently of its checked state. */
export const CfCheckboxDisabled = pattern((state: PatternState<Input>) => ({
  name: "cf-checkbox-disabled",
  controlDisabled: state.controlDisabled,
  [UI]: (
    <cf-vstack gap="2" style="padding:2rem">
      <cf-checkbox
        role="checkbox"
        id="probe-checkbox"
        disabled={state.controlDisabled}
      >
        Probe checkbox
      </cf-checkbox>
      <p id="checkbox-disabled-status" role="status">
        {state.controlDisabled ? "Checkbox disabled" : "Checkbox enabled"}
      </p>
      <cf-button
        role="button"
        id="toggle-disabled"
        onClick={toggleDisabled(state)}
      >
        Toggle disabled
      </cf-button>
    </cf-vstack>
  ),
}));

export default CfCheckboxDisabled;
