/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A note that stays on the tray until somebody writes another one. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  /** Comes from the tray. */
  name: string;
  text: Default<string, "Whoever loses makes the tea.">;
}

const write = handler<{ value: string }, State>(({ value }, s) => {
  s.text = value;
});

export const Sticky = pattern((s: PatternState<State>) => ({
  text: s.text,
  [UI]: (
    <textarea
      aria-label={s.name}
      rows={4}
      value={s.text}
      onInput={(e) => write(s)({ value: e.value })}
      style="box-sizing:border-box;width:100%;height:100%;padding:0.5rem;border:0;border-radius:2px;background:#ffe27a;color:#3b2f00;font-family:inherit;font-size:1rem;line-height:1.4"
    />
  ),
}));
