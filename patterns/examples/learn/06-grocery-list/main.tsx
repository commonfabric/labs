/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One grocery list: write down what is missing, tick it off in the shop, and
 * clear it when everything is put away.
 *
 * New here: a list of rows, adding and removing a row, changing one field of a
 * row, and counting rows. The rows and the handlers that change them are in
 * `list.ts`, so that 40-household can use them too.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { add, putAway, remove, type State, tick } from "./list.ts";

function nameStyle(got: boolean): string {
  return got
    ? "text-decoration:line-through;color:var(--cf-theme-color-text-muted)"
    : "font-weight:500";
}

export default pattern((s: PatternState<State>) => {
  // Counts are computed from the rows and never stored beside them.
  const left = s.items.filter((item) => !item.got).length;
  const inBasket = s.items.length - left;
  const addItem = add(s);
  const tickItem = tick(s);
  const removeItem = remove(s);
  return {
    items: s.items,
    left,
    add: addItem,
    tick: tickItem,
    remove: removeItem,
    putAway: putAway(s),
    [TITLE]: "Groceries",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2f6b3a", dark: "#9bd6a0" } }}>
        <main style="display:grid;justify-items:center;padding:1rem">
          <section style="width:100%;max-width:26rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;overflow:hidden;background-color:var(--cf-theme-color-surface)">
            <header style="display:flex;justify-content:space-between;align-items:baseline;padding:1rem;color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)">
              <h1 style="margin:0;font-size:1.5rem">Groceries</h1>
              <span role="status">
                {left === 0 ? "Nothing to get" : `${left} to get`}
              </span>
            </header>
            {s.items.map((item) => (
              // `item` is a reference to this row. The buttons pass it on.
              <div style="display:flex;align-items:center;border-bottom:1px solid var(--cf-theme-color-border)">
                <button
                  type="button"
                  role="checkbox"
                  aria-checked={item.got}
                  style="flex:1;min-width:0;display:flex;align-items:center;gap:0.75rem;padding:0.875rem 1rem;border:0;background:transparent;color:inherit;font-family:inherit;font-size:1.0625rem;text-align:left;cursor:pointer"
                  onClick={() =>
                    tickItem({ item, got: !item.got })}
                >
                  <span style="display:flex;color:var(--cf-theme-color-primary)">
                    <svg viewBox="0 0 24 24" width="24" height="24">
                      <circle
                        cx="12"
                        cy="12"
                        r="10"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="1.5"
                      />
                      {item.got && (
                        <path
                          d="M7 12.5 L10.5 16 L17 8.5"
                          fill="none"
                          stroke="currentColor"
                          stroke-width="2.5"
                        />
                      )}
                    </svg>
                  </span>
                  <span style={nameStyle(item.got)}>{item.name}</span>
                </button>
                <cf-button
                  variant="ghost"
                  color="neutral"
                  size="lg"
                  aria-label={`Remove ${item.name}`}
                  onClick={() => removeItem({ item })}
                >
                  ×
                </cf-button>
              </div>
            ))}
            <div style="display:grid;gap:0.75rem;padding:1rem">
              <cf-message-input
                aria-label="What to buy"
                placeholder="What is missing?"
                buttonText="Add"
                oncf-send={(e) => addItem({ name: e.message })}
              />
              {inBasket > 0 && (
                <cf-button variant="outline" onClick={putAway(s)}>
                  Put away {inBasket} from the basket
                </cf-button>
              )}
            </div>
          </section>
        </main>
      </cf-theme>
    ),
  };
});
