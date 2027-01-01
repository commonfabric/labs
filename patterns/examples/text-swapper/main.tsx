/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Two shared labels with a private editor for each session. */

import {
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** Labels and the uncommitted snapshot of one side. */
type Swapper = {
  /** Label preceding the swap control. */
  leftText: Default<string, "Hello">;

  /** Label following the swap control. */
  rightText: Default<string, "World">;

  /** A closed dialog has no selected side. */
  editingSide: PerSession<Default<"left" | "right" | "closed", "closed">>;

  /** Editing starts with the label as it was when the dialog opened. */
  editValue: PerSession<Default<string, "">>;
};

// deno-lint-ignore ban-types -- Buttons send an empty event.
type Click = {};

const swap = handler<Click, Swapper>((_, s) => {
  const left: string = s.leftText;
  const right: string = s.rightText;
  s.leftText = right;
  s.rightText = left;
});

const open = handler<{ left: boolean }, Swapper>((e, s) => {
  if (e.left) s.editingSide = "left";
  else s.editingSide = "right";
  const initial: string = e.left ? s.leftText : s.rightText;
  s.editValue = initial;
});

const edit = handler<{ value: string }, Swapper>((e, s) => {
  if (s.editingSide !== "closed") s.editValue = e.value;
});

const close = handler<{ save: boolean }, Swapper>((e, s) => {
  const value: string = s.editValue;
  if (e.save && s.editingSide === "left") s.leftText = value;
  if (e.save && s.editingSide === "right") s.rightText = value;
  s.editingSide = "closed";
  s.editValue = "";
});

/** Swaps the labels or commits a draft to the chosen side. */
export const TextSwapper = pattern((s: PatternState<Swapper>) => {
  const exchange = swap(s);
  const start = open(s);
  const change = edit(s);
  const finish = close(s);
  const canSave = myRole() === "owner" || myRole() === "writer";
  const editing = s.editingSide !== "closed";
  const heading = s.editingSide === "left"
    ? "Edit Left Text"
    : "Edit Right Text";
  return {
    leftText: s.leftText,
    rightText: s.rightText,
    modalOpen: editing,
    editValue: s.editValue,
    swap: exchange,
    open: start,
    edit: change,
    close: finish,
    [UI]: (
      <section style="display:flex;align-items:center;justify-content:center;gap:1rem;padding:1.5rem">
        <button
          type="button"
          aria-label={s.leftText === "" || s.leftText === s.rightText
            ? "Edit left label"
            : s.leftText}
          disabled={editing}
          style="padding:12px 24px;border:0;border-radius:8px;background:#f3f4f6;font-size:1.25rem;min-width:100px"
          onClick={() => start({ left: true })}
        >
          {s.leftText}
        </button>
        <button
          type="button"
          disabled={editing || !canSave}
          onClick={() => exchange({})}
        >
          ⇄ Swap
        </button>
        <button
          type="button"
          aria-label={s.rightText === "" || s.leftText === s.rightText
            ? "Edit right label"
            : s.rightText}
          disabled={editing}
          style="padding:12px 24px;border:0;border-radius:8px;background:#f3f4f6;font-size:1.25rem;min-width:100px"
          onClick={() => start({ left: false })}
        >
          {s.rightText}
        </button>
        {editing && (
          <div style="position:absolute;inset:0;display:grid;place-items:center;background:#0005">
            <button
              type="button"
              aria-label="Dismiss"
              style="position:absolute;inset:0;border:0;background:transparent"
              onClick={() => finish({ save: false })}
            >
            </button>
            <section
              role="dialog"
              aria-label={heading}
              style="position:relative;padding:1rem;background:white;color:#111827;border-radius:12px;display:grid;gap:1rem"
            >
              <strong>{heading}</strong>
              <label>
                Text<input
                  aria-label={heading}
                  placeholder="Enter text..."
                  value={s.editValue}
                  onChange={change}
                />
              </label>
              <div style="display:flex;gap:8px;justify-content:flex-end">
                <button type="button" onClick={() => finish({ save: false })}>
                  Cancel
                </button>
                {canSave && (
                  <button
                    type="button"
                    onClick={() => finish({ save: true })}
                  >
                    Save
                  </button>
                )}
              </div>
            </section>
          </div>
        )}
      </section>
    ),
  };
});

export default TextSwapper;
