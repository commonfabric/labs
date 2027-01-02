/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps score for two sides at a table game, and marks the games that each
 * side has won.
 *
 * Practice for level 1. Uses what 01, 02, 03 and 05 show.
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

type Side = "us" | "them";

/** What one half of the pad shows. */
interface Column {
  side: Side;
  points: number;
  games: number;
}

interface State {
  /** Points in this game. */
  us: Default<number, 0>;
  them: Default<number, 0>;

  /** Games won. */
  usGames: Default<number, 2>;
  themGames: Default<number, 1>;

  /** The points that win a game. */
  goal: Default<number, 100>;

  /** What was added last, for undoing it. 0 if there is nothing to undo. */
  lastSide: Default<Side, "us">;
  lastPoints: Default<number, 0>;

  /** Whether this tab asks before it clears the pad. */
  asking: PerSession<Default<boolean, false>>;
}

/** The side that has won, or `undefined` while the game goes on. */
function winnerOf(us: number, them: number, goal: number): Side | undefined {
  // With equal points, the game goes on until one side leads.
  if (us >= goal && us > them) return "us";
  if (them >= goal && them > us) return "them";
  return undefined;
}

const add = handler<{ side: Side; points: number }, State>((event, s) => {
  if (winnerOf(s.us, s.them, s.goal) !== undefined) {
    throw new Error("This game is won. Start the next one first.");
  }
  // Next to a huge number the points from before would be lost, also for `undo`.
  const { points } = event;
  if (!Number.isInteger(points) || points < 1 || points > 1000) {
    throw new Error("Points are whole numbers from 1 to 1,000.");
  }
  if (event.side === "us") s.us = s.us + event.points;
  else s.them = s.them + event.points;
  s.lastSide = event.side;
  s.lastPoints = event.points;
});

const undo = handler<void, State>((_, s) => {
  if (s.lastSide === "us") s.us = s.us - s.lastPoints;
  else s.them = s.them - s.lastPoints;
  s.lastPoints = 0;
});

const chooseGoal = handler<{ goal: number }, State>((event, s) => {
  s.goal = event.goal;
});

const nextGame = handler<void, State>((_, s) => {
  const winner = winnerOf(s.us, s.them, s.goal);
  // If two people press at once, the second press finds no winner.
  if (winner === undefined) return;
  if (winner === "us") s.usGames = s.usGames + 1;
  else s.themGames = s.themGames + 1;
  s.us = 0;
  s.them = 0;
  s.lastPoints = 0;
});

const ask = handler<{ asking: boolean }, State>((event, s) => {
  s.asking = event.asking;
});

const clearPad = handler<void, State>((_, s) => {
  s.us = 0;
  s.them = 0;
  s.usGames = 0;
  s.themGames = 0;
  s.lastPoints = 0;
  s.asking = false;
});

/** Up to five tally marks. The fifth one crosses the other four. */
function marks(count: number): string {
  if (count === 1) return "M18 4v22";
  if (count === 2) return "M14 4v22M22 4v22";
  if (count === 3) return "M10 4v22M18 4v22M26 4v22";
  if (count === 4) return "M6 4v22M14 4v22M22 4v22M30 4v22";
  return "M6 4v22M14 4v22M22 4v22M30 4v22M1 22L35 8";
}

function nameOf(side: Side): string {
  return side === "us" ? "Us" : "Them";
}

function gamesWon(games: number): string {
  return games === 1 ? "1 game" : `${games} games`;
}

/** Says who leads or has won. */
function standingOf(us: number, them: number, goal: number): string {
  const winner = winnerOf(us, them, goal);
  if (winner === "us") return "We win this game.";
  if (winner === "them") return "They win this game.";
  if (us >= goal) return "A tie at the end. Play one more round.";
  if (us === them) return `First to ${goal} wins.`;
  return us > them
    ? `We lead by ${us - them}, and need ${goal - us} more.`
    : `They lead by ${them - us}, and need ${goal - them} more.`;
}

/** One rule runs down the middle of the pad, between the two sides. */
function columnStyle(side: Side): string {
  const rule = side === "us"
    ? "border-right:2px solid var(--cf-theme-color-primary)"
    : "border-right:0 solid transparent";
  return `display:grid;justify-items:center;gap:0.75rem;padding:1rem 0.5rem;${rule}`;
}

export default pattern((s: PatternState<State>) => {
  const columns: Column[] = [
    { side: "us", points: s.us, games: s.usGames },
    { side: "them", points: s.them, games: s.themGames },
  ];
  // Larger steps save presses in a long game.
  const steps = s.goal > 100 ? [5, 10, 50] : [1, 5, 10];
  const winner = winnerOf(s.us, s.them, s.goal);
  const standing = standingOf(s.us, s.them, s.goal);
  const addPoints = add(s);
  const choose = chooseGoal(s);
  const setAsking = ask(s);
  return {
    us: s.us,
    them: s.them,
    usGames: s.usGames,
    themGames: s.themGames,
    standing,
    add: addPoints,
    nextGame: nextGame(s),
    [TITLE]: "Score pad",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b3261e", dark: "#ff9c94" } }}>
        <section style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem;box-sizing:border-box;width:100%;max-width:36rem;margin:0 auto;padding:1rem">
          <div style="border-radius:0.5rem;border-top:1.25rem solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-surface);box-shadow:0 3px 14px #0003">
            <div style="display:grid;grid-template-columns:minmax(0, 1fr) minmax(0, 1fr)">
              {columns.map((column) => (
                <div style={columnStyle(column.side)}>
                  <h2 style="margin:0;font-size:1.25rem">
                    {nameOf(column.side)}
                  </h2>
                  <strong style="font-size:4.5rem;line-height:1;font-variant-numeric:tabular-nums">
                    {column.points}
                  </strong>
                  {winner === undefined && (
                    <div style="display:flex;gap:0.25rem">
                      {steps.map((step) => (
                        <cf-button
                          size="lg"
                          color="neutral"
                          aria-label={`${step} for ${nameOf(column.side)}`}
                          onClick={() =>
                            addPoints({ side: column.side, points: step })}
                        >
                          {step}
                        </cf-button>
                      ))}
                    </div>
                  )}
                  {/* Three groups of five. The text below counts on. */}
                  <div style="display:flex;gap:0.5rem;height:30px">
                    {[0, 1, 2].map((group) =>
                      column.games > 5 * group && (
                        <svg viewBox="0 0 36 30" width="36" height="30">
                          <path
                            d={marks(column.games - 5 * group)}
                            fill="none"
                            stroke="currentColor"
                            stroke-width="2.5"
                            stroke-linecap="round"
                          />
                        </svg>
                      )
                    )}
                  </div>
                  <span style="color:var(--cf-theme-color-text-muted)">
                    {gamesWon(column.games)}
                  </span>
                </div>
              ))}
            </div>
          </div>
          <p
            role="status"
            style="margin:0;text-align:center;font-size:1.125rem;font-weight:600"
          >
            {standing}
          </p>
          {winner !== undefined && (
            <cf-button
              color="primary"
              variant="solid"
              size="lg"
              onClick={nextGame(s)}
            >
              Mark it and deal again
            </cf-button>
          )}
          {s.us + s.them === 0 && (
            <div
              role="group"
              aria-label="Points to win"
              style="display:flex;justify-content:center;gap:0.5rem"
            >
              {[21, 100, 500].map((goal) => (
                <cf-button
                  color={s.goal === goal ? "primary" : "neutral"}
                  aria-label={`Play to ${goal}`}
                  aria-pressed={s.goal === goal}
                  onClick={() => choose({ goal })}
                >
                  to {goal}
                </cf-button>
              ))}
            </div>
          )}
          {s.asking
            ? (
              // The question takes the place of "Clear the pad", so the second
              // press of a double click reaches no answer.
              <div style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.5rem">
                <p style="flex:1 0 100%;margin:0;line-height:2.25rem;text-align:center">
                  Clear everything?
                </p>
                <cf-button color="primary" onClick={clearPad(s)}>
                  Yes, clear
                </cf-button>
                <cf-button
                  color="neutral"
                  onClick={() =>
                    setAsking({ asking: false })}
                >
                  Keep it
                </cf-button>
              </div>
            )
            : (
              <div style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.5rem">
                {s.lastPoints > 0 && (
                  <cf-button
                    color="neutral"
                    aria-label={`Undo ${s.lastPoints} for ${
                      nameOf(s.lastSide)
                    }`}
                    onClick={undo(s)}
                  >
                    Undo {s.lastPoints} for {nameOf(s.lastSide)}
                  </cf-button>
                )}
                <cf-button
                  variant="ghost"
                  onClick={() => setAsking({ asking: true })}
                >
                  Clear the pad
                </cf-button>
              </div>
            )}
        </section>
      </cf-theme>
    ),
  };
});
