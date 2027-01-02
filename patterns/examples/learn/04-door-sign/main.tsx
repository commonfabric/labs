/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A sign for the door. Everybody who opens the page sees what hangs there, and
 * nobody sees the next text until it is hung up.
 *
 * New here: a shared value beside a draft of it, and a form whose button sends
 * two events.
 *
 * Whoever may only read the page can write a draft, but not hang it up. The
 * server refuses that press, and the page says so without code for it here. The
 * draft is gone then too. Example 21 shows a control only to people who can use
 * it.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  /** The text on the door, the same for everybody. Empty means no sign. */
  sign: Default<string, "Baby asleep. Please knock softly.">;

  /** The text being written. It stays in this tab until it is hung up. */
  draft: PerSession<Default<string, "">>;
}

const write = handler<{ value: string }, State>((event, s) => {
  s.draft = event.value;
});

/**
 * The button sends no text, and the handler takes the stored draft. The text
 * that the page shows can lack the last letter if somebody presses right after
 * typing it. An agent, which writes no draft, sends a text.
 */
const hangUp = handler<{ text?: string }, State>((event, s) => {
  const text = (event.text ?? s.draft).trim();
  if (text === "") return;
  s.sign = text;
});

/**
 * A press on the submit button, or the Enter key, sends two events: the click of
 * the button hangs up the text, and then the form empties the field. A plain
 * `button` is needed for this, because a `cf-button` does not submit a form.
 *
 * This is a handler of its own, because one that changes only values of the tab
 * runs in the browser at once. The answer of the server to `hangUp` comes later,
 * when the person may be typing the next text.
 */
const clearDraft = handler<void, State>((_, s) => {
  s.draft = "";
});

const takeDown = handler<void, State>((_, s) => {
  s.sign = "";
});

export default pattern((s: PatternState<State>) => {
  const writeDraft = write(s);
  const hang = hangUp(s);
  return {
    sign: s.sign,
    hangUp: hang,
    takeDown: takeDown(s),
    [TITLE]: "Door sign",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1f6f54", dark: "#8ad8b8" } }}>
        <div style="display:grid;gap:2rem;box-sizing:border-box;width:100%;max-width:28rem;margin:0 auto;padding:1rem">
          {s.sign === ""
            ? (
              <p
                role="status"
                style="margin:0;padding:4rem 1rem;border:2px dashed var(--cf-theme-color-border);border-radius:1rem;text-align:center;color:var(--cf-theme-color-text-muted)"
              >
                Nothing hangs on the door.
              </p>
            )
            : (
              <section
                aria-label="On the door"
                style="display:grid;justify-items:center;color:var(--cf-theme-color-primary)"
              >
                <svg viewBox="0 0 200 60" width="200" height="60">
                  <path
                    d="M20 60L100 8L180 60"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="3"
                  />
                  <circle cx="100" cy="8" r="6" fill="currentColor" />
                </svg>
                <div style="box-sizing:border-box;width:100%;padding:0.5rem;border-radius:1rem;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);box-shadow:0 6px 16px #0003">
                  <p
                    role="status"
                    style="margin:0;padding:2rem 1rem;border:2px solid;border-radius:0.625rem;text-align:center;font-size:2rem;font-weight:700;line-height:1.25;overflow-wrap:anywhere"
                  >
                    {s.sign}
                  </p>
                </div>
              </section>
            )}
          <form
            role="form"
            aria-label="New sign"
            onSubmit={clearDraft(s)}
            style="display:grid;gap:0.75rem"
          >
            <label style="display:grid;gap:0.25rem">
              Write the next sign
              <input
                aria-label="Next sign"
                value={s.draft}
                onInput={writeDraft}
                style="padding:0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:inherit;font-size:1rem"
              />
            </label>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              <cf-button
                color="neutral"
                onClick={() =>
                  writeDraft({ value: "Back at three" })}
              >
                Back at three
              </cf-button>
              <cf-button
                color="neutral"
                onClick={() => writeDraft({ value: "Come in, it is open" })}
              >
                Come in, it is open
              </cf-button>
            </div>
            {/* On two sides, so that a double click never presses both. */}
            <div style="display:flex;justify-content:space-between;min-height:2.5rem">
              {/* Always here: without a button, Enter would only empty the field. */}
              <div>
                <button
                  type="submit"
                  onClick={() => hang({})}
                  style="padding:0.625rem 1rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.875rem;font-weight:500;cursor:pointer"
                >
                  Hang it up
                </button>
              </div>
              {s.sign !== "" && (
                <cf-button
                  color="neutral"
                  variant="outline"
                  size="lg"
                  onClick={takeDown(s)}
                >
                  Take the sign down
                </cf-button>
              )}
            </div>
          </form>
        </div>
      </cf-theme>
    ),
  };
});
