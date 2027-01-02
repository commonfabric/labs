/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A note that stays on the tray until somebody writes another one. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  /** Comes from the tray. */
  name: string;
  text: Default<string, "Whoever loses makes the tea.">;

  /**
   * What each person types. Others see it after "Keep it". A `PerSession` field
   * here would make every tool disappear while the tray shows a game.
   */
  draft: PerUser<Default<string, "">>;
  editing: PerUser<Default<boolean, false>>;
}

const write = handler<{ value: string }, State>(({ value }, s) => {
  s.draft = value;
  s.editing = true;
});

/**
 * The button sends no text. What the page shows can lack the last letter if
 * somebody presses right after typing it, and `draft` has it.
 */
const keep = handler<void, State>((_, s) => {
  s.text = s.draft;
  s.editing = false;
});

export const Sticky = pattern((s: PatternState<State>) => {
  const shown = s.editing ? s.draft : s.text;
  return {
    text: s.text,
    [UI]: (
      <div style="display:grid;gap:0.375rem">
        <textarea
          aria-label={s.name}
          rows={4}
          value={shown}
          onInput={(e) => write(s)({ value: e.value })}
          style="box-sizing:border-box;width:100%;padding:0.5rem;border:0;border-radius:2px;background:#ffe27a;color:#3b2f00;font-family:inherit;font-size:1rem;line-height:1.4"
        />
        {s.editing && (
          <cf-button
            size="sm"
            color="primary"
            variant="solid"
            onClick={keep(s)}
          >
            Keep it
          </cf-button>
        )}
      </div>
    ),
  };
});
