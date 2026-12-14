/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Compares direct checkbox updates with a handler that also records a local change. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

type Features = {
  simpleEnabled: Default<boolean, false>;
  trackedEnabled: Default<boolean, false>;
  lastChange: PerSession<Default<string, "">>;
};

const setSimple = handler<{ checked: boolean }, Features>((e, s) => {
  s.simpleEnabled = e.checked;
});

const setTracked = handler<{ checked: boolean }, Features>((e, s) => {
  s.trackedEnabled = e.checked;
  s.lastChange = e.checked
    ? "Checkbox toggled to true"
    : "Checkbox toggled to false";
});

/** Shares both features and shows the most recent local toggle to its author. */
export const CheckboxDemo = pattern((s: PatternState<Features>) => {
  const simple = setSimple(s);
  const tracked = setTracked(s);
  return {
    name: "Checkbox Demo",
    simpleEnabled: s.simpleEnabled,
    trackedEnabled: s.trackedEnabled,
    [UI]: (
      <section style="display:grid;gap:1rem;padding:2rem;max-width:36rem">
        <h2>Checkbox bindings</h2>
        <cf-card>
          <h3>Simple toggle</h3>
          <cf-checkbox
            role="checkbox"
            checked={s.simpleEnabled}
            onClick={() => simple({ checked: !s.simpleEnabled })}
          >
            Enable Simple Feature
          </cf-checkbox>
          <p role="status" id="feature-status">
            {s.simpleEnabled
              ? "✓ Feature is enabled!"
              : "⚠ Feature is disabled"}
          </p>
        </cf-card>
        <cf-card>
          <h3>Toggle with a change log</h3>
          <cf-checkbox
            role="checkbox"
            checked={s.trackedEnabled}
            onClick={() => tracked({ checked: !s.trackedEnabled })}
          >
            Enable Tracked Feature
          </cf-checkbox>
          <p role="status">
            Value: {s.trackedEnabled ? "✓ Enabled" : "⚠ Disabled"}
          </p>
          <small role="log">{s.lastChange}</small>
        </cf-card>
      </section>
    ),
  };
});

export default CheckboxDemo;
