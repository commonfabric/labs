/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Two players share one device and hide the boards during each handoff. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** One position on both boards, with the shots received by each player. */
interface Square {
  /** Zero-based row from the top. */
  row: number;

  /** Zero-based column from the left. */
  col: number;

  /** Coordinate printed in the result of a shot. */
  label: string;

  /** Player one's ship, or open water. */
  first: string;

  /** Player two's ship, or open water. */
  second: string;

  /** Result on player one's board. */
  shot1: string;

  /** Result on player two's board. */
  shot2: string;
}

/** Shared match state. Both boards are allocated on first reveal. */
type Match = {
  /** Player who takes the next turn, or the winner. */
  currentTurn: Default<number, 1>;

  /** Whether the device is between players. */
  hidden: Default<boolean, true>;

  /** Whether the previous player is still reading the result. */
  awaitingPass: Default<boolean, false>;

  /** Whether all seventeen squares of one fleet have been hit. */
  finished: Default<boolean, false>;

  /** Result or turn prompt on the active screen. */
  lastMessage: Default<string, "Player 1's turn">;

  /** Board positions in reading order. */
  squares: Default<Square[], []>;
};

// deno-lint-ignore ban-types -- These controls have no event fields.
type Click = {};

/** Returns the first fleet's ship at a coordinate, or empty water. */
function firstShip(row: number, col: number): string {
  if (row === 0 && col < 5) return "Carrier";
  if (row === 2 && col >= 1 && col <= 4) return "Battleship";
  if (col === 3 && row >= 4 && row <= 6) return "Cruiser";
  if (row === 5 && col >= 7) return "Submarine";
  if (col === 5 && row >= 8) return "Destroyer";
  return "";
}

/** Returns the second fleet's ship at a coordinate, or empty water. */
function secondShip(row: number, col: number): string {
  if (col === 2 && row >= 1 && row <= 5) return "Carrier";
  if (row === 0 && col >= 6) return "Battleship";
  if (row === 6 && col <= 2) return "Cruiser";
  if (col === 4 && row >= 7) return "Submarine";
  if (row === 9 && col >= 8) return "Destroyer";
  return "";
}

const ready = handler<Click, Match>((_, s) => {
  if (!s.hidden || s.finished) return;
  if (s.squares.length === 0) {
    for (const row of [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]) {
      for (const col of [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]) {
        s.squares.push({
          row,
          col,
          label: `${"ABCDEFGHIJ".slice(col, col + 1)}${row + 1}`,
          first: firstShip(row, col),
          second: secondShip(row, col),
          shot1: "empty",
          shot2: "empty",
        });
      }
    }
  }
  s.hidden = false;
  s.lastMessage = `Player ${s.currentTurn}'s turn - fire at the enemy board!`;
});

const pass = handler<Click, Match>((_, s) => {
  if (s.finished || !s.awaitingPass) return;
  s.hidden = true;
  s.awaitingPass = false;
});

const reset = handler<Click, Match>((_, s) => {
  for (const result of ["hit", "miss"]) {
    for (const sq of s.squares.filter((sq) => sq.shot1 === result)) {
      sq.shot1 = "empty";
    }
    for (const sq of s.squares.filter((sq) => sq.shot2 === result)) {
      sq.shot2 = "empty";
    }
  }
  // A supplied board can use other text for a shot.
  if (
    s.squares.filter((sq) => sq.shot1 === "empty").length !==
      s.squares.length ||
    s.squares.filter((sq) => sq.shot2 === "empty").length !== s.squares.length
  ) {
    for (const sq of s.squares) {
      sq.shot1 = "empty";
      sq.shot2 = "empty";
    }
  }
  s.currentTurn = 1;
  s.finished = false;
  s.hidden = true;
  s.awaitingPass = false;
  s.lastMessage = "Player 1's turn";
});

const fire = handler<{ row: number; col: number }, Match>(({ row, col }, s) => {
  if (s.finished || s.hidden || s.awaitingPass) return;
  const target = s.squares.find((sq) => sq.row === row && sq.col === col);
  if (target === undefined) return;
  const first = s.currentTurn === 1;
  const prior = first ? target.shot2 : target.shot1;
  if (prior !== "empty") return;
  const ship = first ? target.second : target.first;
  const hit = ship !== "";
  const sunk = hit &&
    !s.squares.some((sq) =>
      sq !== target && (first ? sq.second : sq.first) === ship &&
      (first ? sq.shot2 : sq.shot1) === "empty"
    );
  const won = sunk &&
    !s.squares.some((sq) =>
      sq !== target && (first ? sq.second : sq.first) !== "" &&
      (first ? sq.shot2 : sq.shot1) === "empty"
    );
  const result = sunk ? `Hit! You sunk the ${ship}!` : hit ? "Hit!" : "Miss.";
  const message = `${target.label}: ${result}`;
  if (first) target.shot2 = hit ? "hit" : "miss";
  else target.shot1 = hit ? "hit" : "miss";
  if (won) {
    s.lastMessage = `${message} Player ${s.currentTurn} wins!`;
    s.finished = true;
  } else {
    s.lastMessage = message;
    s.currentTurn = first ? 2 : 1;
    s.awaitingPass = true;
  }
});

/** Returns the marker visible after a shot. */
function mark(shot: string): string {
  return shot === "hit" ? "X" : shot === "miss" ? "O" : "";
}

/** Colors untried water alike across the entire opposing board. */
function tileStyle(shot: string, ownShip: boolean): string {
  const color = shot === "hit"
    ? "#dc2626"
    : shot === "miss"
    ? "#374151"
    : ownShip
    ? "#22c55e"
    : "#1e3a5f";
  return `background-color:${color};color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1`;
}

/** A fixed-fleet match with a separate reveal and handoff on each turn. */
export default pattern((s: PatternState<Match>) => {
  const playerReady = ready(s);
  const passDevice = pass(s);
  const resetGame = reset(s);
  const fireShot = fire(s);
  const viewer = s.awaitingPass ? (s.currentTurn === 1 ? 2 : 1) : s.currentTurn;
  const playing = !s.hidden && !s.finished;
  const own = s.squares.filter(() => playing).map((sq) => ({
    label: sq.label,
    content: mark(viewer === 1 ? sq.shot1 : sq.shot2),
    style: tileStyle(
      viewer === 1 ? sq.shot1 : sq.shot2,
      (viewer === 1 ? sq.first : sq.second) !== "",
    ),
  }));
  const enemy = s.squares.filter(() => playing).map((sq) => ({
    label: sq.label,
    row: sq.row,
    col: sq.col,
    content: mark(viewer === 1 ? sq.shot2 : sq.shot1),
    style: tileStyle(viewer === 1 ? sq.shot2 : sq.shot1, false),
  }));
  const prompt = `I'm Player ${s.currentTurn} - Ready!`;
  const victory = `Player ${s.currentTurn} Wins!`;
  const passLabel = `Pass to Player ${s.currentTurn}`;
  const axis = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
  const columns = s.squares.filter((sq) => playing && sq.row === 0);
  const rows = s.squares.filter((sq) => playing && sq.col === 0);
  const grid =
    "display:grid;grid-template-columns:1.5rem repeat(10,minmax(0,1fr));gap:2px";
  const transitionStyle = `display:${
    s.hidden ? "flex" : "none"
  };flex-direction:column`;
  const victoryStyle = `display:${
    s.finished ? "flex" : "none"
  };flex-direction:column`;
  const gameStyle = `display:${playing ? "block" : "none"}`;
  const passStyle = `display:${
    s.awaitingPass ? "block" : "none"
  };background-color:#1e40af;padding:16px`;
  return {
    name: "Battleship",
    playerReady,
    passDevice,
    resetGame,
    fireShot,
    currentTurn: s.currentTurn,
    viewingAs: s.hidden ? undefined : viewer,
    winner: s.finished ? s.currentTurn : undefined,
    phase: s.finished ? "finished" : "playing",
    awaitingPass: s.awaitingPass,
    lastMessage: s.lastMessage,
    shots1: axis.map((row) =>
      s.squares.length === 0
        ? axis.map(() => "empty")
        : s.squares.slice(row * 10, row * 10 + 10).map((sq) => sq.shot1)
    ),
    shots2: axis.map((row) =>
      s.squares.length === 0
        ? axis.map(() => "empty")
        : s.squares.slice(row * 10, row * 10 + 10).map((sq) => sq.shot2)
    ),
    own,
    enemy,
    prompt,
    victory,
    passLabel,
    transitionStyle,
    victoryStyle,
    gameStyle,
    passStyle,
    [UI]: (
      <section style="font-family:system-ui;color:#e2e8f0;background-color:#0f172a;text-align:center;padding:20px">
        <h1>BATTLESHIP</h1>
        <span
          data-pending-output="turn"
          role="status"
          style="display:block;min-height:1.5em"
        >
          {playing ? s.lastMessage : ""}
        </span>
        <div style={transitionStyle}>
          {s.hidden && (
            <div>
              <h2>Pass device to Player {s.currentTurn}</h2>
              <p>Make sure the other player isn't looking!</p>
              <button
                type="button"
                data-pending-group="turn"
                data-pending-text={`Player ${s.currentTurn}'s turn - fire at the enemy board!`}
                onClick={() => playerReady({})}
              >
                {prompt}
              </button>
            </div>
          )}
        </div>
        <div style={victoryStyle}>
          {s.finished && (
            <div>
              <h2>{victory}</h2>
              <p>All enemy ships have been sunk!</p>
              <button
                type="button"
                data-pending-group="turn"
                data-pending-text="New game · Player 1's turn"
                onClick={() => resetGame({})}
              >
                Play Again
              </button>
            </div>
          )}
        </div>
        <div style={gameStyle}>
          {playing && (
            <div>
              <div style={passStyle}>
                {s.awaitingPass && (
                  <button
                    type="button"
                    data-pending-group="turn"
                    data-pending-text={`Next turn: Player ${s.currentTurn}`}
                    onClick={() => passDevice({})}
                  >
                    {passLabel}
                  </button>
                )}
              </div>
              <div style="display:flex;gap:2rem;flex-wrap:wrap;justify-content:center">
                <div style="width:100%;max-width:24rem">
                  <h3>Your Fleet</h3>
                  <div style={grid}>
                    <span />
                    {columns.map((sq) => <span>{sq.label.slice(0, 1)}</span>)}
                    {rows.map((sq) => (
                      <span style={`grid-column:1;grid-row:${sq.row + 2}`}>
                        {sq.row + 1}
                      </span>
                    ))}
                    {own.map((cell) => (
                      <span title={cell.label} style={cell.style}>
                        {cell.content}
                      </span>
                    ))}
                  </div>
                </div>
                <div style="width:100%;max-width:24rem">
                  <h3>Enemy Waters</h3>
                  <div style={grid}>
                    <span />
                    {columns.map((sq) => <span>{sq.label.slice(0, 1)}</span>)}
                    {rows.map((sq) => (
                      <span style={`grid-column:1;grid-row:${sq.row + 2}`}>
                        {sq.row + 1}
                      </span>
                    ))}
                    {enemy.map((cell) => (
                      <button
                        type="button"
                        aria-label={cell.label}
                        title={cell.label}
                        data-pending-group="turn"
                        data-pending-text={`Target: ${cell.label}`}
                        style={cell.style}
                        disabled={s.awaitingPass || cell.content !== ""}
                        onClick={() =>
                          fireShot({ row: cell.row, col: cell.col })}
                      >
                        {cell.content}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
              <p>
                <span style="color:#22c55e">■ Your Ship</span>{" "}
                · Unknown · X Hit · O Miss
              </p>
            </div>
          )}
        </div>
        <button
          type="button"
          data-pending-group="turn"
          data-pending-text="New game · Player 1's turn"
          onClick={() => resetGame({})}
        >
          Reset Game
        </button>
      </section>
    ),
  };
});
