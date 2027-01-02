/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A tray for small tools. People choose which tools lie on it, and the tray
 * can hold tools that it has never seen.
 *
 * New here: a `PatternRef` is a pattern kept as a value, so a row can say which
 * pattern to show. `bind` gives a pattern some of its inputs in advance.
 */

import {
  type Default,
  handler,
  type JSX,
  pattern,
  type PatternRef,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Counter } from "./counter.tsx";
import { Dice } from "./dice.tsx";
import { Game, type GameRef } from "./game.tsx";
import { Leader } from "./leader.tsx";
import { Sticky } from "./sticky.tsx";

/**
 * A tool is any pattern that still needs a name and nothing else, and that has
 * a view. Whatever else the pattern needs has to be bound already.
 */
type Tool = PatternRef<{ name: string }, { [UI]: JSX.Element }>;

/** A place on the tray. What the tool stores belongs to this row. */
interface Widget {
  icon: string;
  name: string;
  tool: Tool;
}

interface State {
  widgets: Default<Widget[], []>;

  /** The game that is being played. */
  game?: GameRef;
  arranging: PerSession<Default<boolean, false>>;
}

/**
 * Takes a tool from the drawer. These three need nothing but the name, so
 * `bind({})` only turns the pattern into a value that a row can keep.
 */
const take = handler<{ kind: "counter" | "dice" | "note" }, State>(
  ({ kind }, s) => {
    switch (kind) {
      case "counter":
        s.widgets.push({
          icon: "☕",
          name: "Cups of coffee",
          tool: Counter.bind({}),
        });
        break;
      case "dice":
        s.widgets.push({ icon: "🎲", name: "Dice", tool: Dice.bind({}) });
        break;
      case "note":
        s.widgets.push({ icon: "📌", name: "Note", tool: Sticky.bind({}) });
        break;
    }
  },
);

/** Puts any tool on the tray. A page in the same space can send its own. */
const put = handler<{ icon: string; name: string; tool: Tool }, State>(
  ({ icon, name, tool }, s) => {
    s.widgets.push({ icon, name, tool });
  },
);

/** Sets the tray up for an evening of games. */
const begin = handler<void, State>((_, s) => {
  const game: GameRef = Game({});
  s.game = game;
  s.widgets.push({ icon: "🎲", name: "Dice", tool: Dice.bind({}) });
  s.widgets.push({ icon: "📌", name: "House rules", tool: Sticky.bind({}) });
});

const startGame = handler<void, State>((_, s) => {
  const game: GameRef = Game({});
  s.game = game;
});

/**
 * `Leader` needs a name and a game. `bind` gives it the game, and what is left
 * needs only a name, as the tray wants it. The tray never learns of the game.
 */
const watchGame = handler<void, State>((_, s) => {
  const { game } = s;
  if (game === undefined) throw new Error("Start a game first.");
  s.widgets.push({
    icon: "🏆",
    name: "Who leads",
    tool: Leader.bind({ game }),
  });
});

/** A tool that was bound to the game goes on showing it. */
const endGame = handler<void, State>((_, s) => {
  s.game = undefined;
});

const putAway = handler<{ widget: Widget }, State>(({ widget }, s) => {
  s.widgets.remove(widget);
});

/** Moves the widget before this one behind it. */
const moveForward = handler<{ widget: Widget }, State>(({ widget }, s) => {
  let before: Widget | undefined = undefined;
  for (const other of s.widgets) {
    if (other === widget) break;
    before = other;
  }
  if (before !== undefined) s.widgets.moveAfter(before, widget);
});

const arrange = handler<void, State>((_, s) => {
  s.arranging = !s.arranging;
});

const CARD =
  "display:grid;grid-template-rows:auto 1fr auto;gap:0.75rem;min-height:12rem;box-sizing:border-box;padding:0.875rem;border-radius:1rem;background-color:var(--cf-theme-color-background);box-shadow:0 2px 6px rgba(0,0,0,0.15)";
const HEADING = "margin:0;font-size:0.9375rem;font-weight:600";

export default pattern((s: PatternState<State>) => {
  const { game } = s;
  const empty = game === undefined && s.widgets.length === 0;
  return {
    names: s.widgets.map((widget) => widget.name),
    put: put(s),
    [TITLE]: "Tray",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#0f766e", dark: "#5eead4" } }}>
        <main style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:60rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <div style="display:flex;align-items:center;justify-content:space-between">
            <h1 style="margin:0;font-size:1.5rem">Tray</h1>
            {!empty && (
              <cf-button
                size="sm"
                variant="ghost"
                aria-pressed={s.arranging}
                onClick={arrange(s)}
              >
                {s.arranging ? "Done" : "Arrange"}
              </cf-button>
            )}
          </div>

          <section style="padding:1rem;border:1px solid var(--cf-theme-color-border);border-radius:1.25rem;background-color:var(--cf-theme-color-surface)">
            {empty
              ? (
                <div style="display:grid;justify-items:center;gap:1rem;padding:2.5rem 1rem;text-align:center">
                  <p aria-hidden="true" style="margin:0;font-size:3rem">
                    🏓 🎲 📌
                  </p>
                  <p style="margin:0;max-width:26rem">
                    The tray is empty. Set it up for an evening of games, or
                    take single tools from the drawer.
                  </p>
                  <cf-button
                    color="primary"
                    variant="solid"
                    size="lg"
                    onClick={begin(s)}
                  >
                    Set up a game night
                  </cf-button>
                </div>
              )
              : (
                <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(13rem, 1fr));gap:1rem">
                  {game !== undefined && (
                    <article style={CARD}>
                      <h2 style={HEADING}>🏓 Score</h2>
                      {game}
                      {s.arranging && (
                        <cf-button
                          size="sm"
                          variant="outline"
                          color="danger"
                          aria-label="Put Score away"
                          onClick={endGame(s)}
                        >
                          Put away
                        </cf-button>
                      )}
                    </article>
                  )}
                  {s.widgets.map((widget) => (
                    <article style={CARD}>
                      <h2 style={HEADING}>
                        {widget.icon} {widget.name}
                      </h2>
                      <div style="display:grid;align-items:center">
                        {/* The row says which pattern this element is. */}
                        <widget.tool name={widget.name} />
                      </div>
                      {s.arranging && (
                        <div style="display:flex;justify-content:space-between">
                          <cf-button
                            size="sm"
                            variant="outline"
                            aria-label={`Move ${widget.name} forward`}
                            onClick={() => moveForward(s)({ widget })}
                          >
                            ←
                          </cf-button>
                          <cf-button
                            size="sm"
                            variant="outline"
                            color="danger"
                            aria-label={`Put ${widget.name} away`}
                            onClick={() =>
                              putAway(s)({ widget })}
                          >
                            Put away
                          </cf-button>
                        </div>
                      )}
                    </article>
                  ))}
                </div>
              )}
          </section>

          <section style="display:grid;gap:0.75rem">
            <h2 style="margin:0;font-size:1.125rem">Drawer</h2>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              {game === undefined
                ? (
                  <cf-button variant="outline" onClick={startGame(s)}>
                    🏓 Score of a game
                  </cf-button>
                )
                : (
                  <cf-button variant="outline" onClick={watchGame(s)}>
                    🏆 Who leads the game
                  </cf-button>
                )}
              <cf-button
                variant="outline"
                onClick={() => take(s)({ kind: "counter" })}
              >
                ☕ Counter for coffee
              </cf-button>
              <cf-button
                variant="outline"
                onClick={() => take(s)({ kind: "dice" })}
              >
                🎲 Dice
              </cf-button>
              <cf-button
                variant="outline"
                onClick={() => take(s)({ kind: "note" })}
              >
                📌 Note
              </cf-button>
            </div>
          </section>
        </main>
      </cf-theme>
    ),
  };
});
