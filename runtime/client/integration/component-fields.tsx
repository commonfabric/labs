// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Passes objects to components as constants and as values read from state. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  accent: Default<string, "#ff0000">;
  surface: Default<string, "#fff8e7">;
  dense: Default<boolean, false>;
  scheme: Default<"auto" | "light" | "dark", "auto">;
  tone: Default<"muted" | "success", "muted">;
}

const restyle = handler<void, State>((_, state) => {
  state.accent = "#008000";
  state.surface = "url(/load)";
  state.dense = true;
  state.scheme = "dark";
  state.tone = "success";
});

/** Shows each theme on a paragraph that reads the variables around it. */
export const Fields = pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <cf-theme theme={{ accentColor: "#ff0000" }}>
        <p
          id="partial"
          style="color: var(--cf-theme-color-primary); background-color: var(--cf-theme-color-surface)"
        >
          Partial
        </p>
      </cf-theme>
      <cf-theme
        theme={{
          borderRadius: "7px",
          colors: {
            primary: { light: "#00aa00", dark: "#0000ff" },
            surface: "#123456",
          },
        }}
      >
        <p
          id="nested"
          style="color: var(--cf-theme-color-primary); background-color: var(--cf-theme-color-surface); border-radius: var(--cf-theme-border-radius)"
        >
          Nested
        </p>
      </cf-theme>
      <cf-theme
        theme={{
          accentColor: state.accent,
          colorScheme: state.scheme,
          colors: { surface: state.surface },
          density: state.dense ? "compact" : "comfortable",
        }}
      >
        <p
          id="computed"
          style="color: var(--cf-theme-color-primary); background-color: var(--cf-theme-color-surface)"
        >
          Computed
        </p>
      </cf-theme>
      <cf-theme
        theme={{
          accentColor: "url(/load)",
          colors: { surface: "url(/load)", text: "#00ff00" },
        }}
      >
        <p
          id="unsafe"
          style="color: var(--cf-theme-color-text); background-color: var(--cf-theme-color-surface)"
        >
          Unsafe
        </p>
      </cf-theme>
      <cf-text tone={state.tone}>Tone</cf-text>
      <cf-tabs value={state.tone} />
      <cf-markdown content={state.tone} />
      <cf-copy-button text={{ "text/plain": state.accent }} />
      <cf-button onClick={restyle(state)}>Restyle</cf-button>
    </section>
  ),
}));

export default Fields;
