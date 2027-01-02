/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Two people play four in a row, each on their own device, and others watch.
 * Hours can pass between two moves. The page keeps the score for each two
 * people who have played.
 *
 * Practice for level 5. Uses what 05, 06, 21 and 22 show. `board.ts` has the
 * rules of the board, and `game.ts` what the page stores and who may do what.
 *
 * The server checks each move. Nothing tells a player that it is their turn
 * while the page is closed. Somebody who has not moved for three days can lose
 * their seat, and with it the game.
 */

import {
  myRole,
  pattern,
  type PatternState,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf, type Person } from "../../people.ts";
import {
  boardOf,
  cellsOf,
  COLUMNS,
  heightOf,
  inWords,
  onTurn,
  other,
  ROWS,
  type Side,
  winningCells,
} from "./board.ts";
import {
  ask,
  drop,
  freeSeat,
  isOver,
  nextGame,
  pairOf,
  PATIENCE,
  sit,
  standUp,
  type State,
} from "./game.ts";
import {
  chip,
  cover,
  half,
  heading,
  page,
  piece,
  plate,
  quiet,
  rings,
  row,
  slot,
  stand,
  waiting,
  wrap,
} from "./styles.ts";

/** A finished game, for a page on which nobody has played. */
const EXAMPLE = "544225334234132";

/** How many scores the page shows. */
const SCORES = 10;

function nameFor(people: readonly Person[], who: Principal): string {
  const person = people.find((p) => p.principal === who);
  return person === undefined ? "Somebody" : nameOf(person);
}

/**
 * A name for the lines above the board. Long ones would take more lines on a
 * phone, and the board would move while somebody presses a column.
 */
function short(name: string): string {
  const letters = [...name];
  return letters.length <= 18 ? name : `${letters.slice(0, 17).join("")}…`;
}

/** How long ago something was, from whole hours. */
function ago(seconds: number): string {
  const hours = Math.floor(seconds / 3600);
  if (hours < 1) return "less than an hour ago";
  if (hours < 48) return hours === 1 ? "1 hour ago" : `${hours} hours ago`;
  return `${Math.floor(hours / 24)} days ago`;
}

export default pattern((s: PatternState<State>, { viewer, time }) => {
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  const joined = canWrite && s.people.some((p) => p.principal === viewer);
  const mySeat = s.seats.find((seat) => seat.by === viewer);
  const seated = canWrite && mySeat !== undefined;

  const isExample = s.pairs.length === 0;
  const moves = isExample ? EXAMPLE : s.moves;
  const first: Side = isExample ? "red" : s.first;
  const board = boardOf(moves, first);
  const won = winningCells(moves);
  const over = isOver(moves);
  const full = s.seats.length === 2;
  const playing = full && !over;
  const turn = onTurn(moves, first);
  const myTurn = playing && seated && mySeat?.side === turn;
  const last = cellsOf(moves).slice(-1);

  const red = s.seats.find((seat) => seat.side === "red");
  const yellow = s.seats.find((seat) => seat.side === "yellow");
  const pair = red === undefined || yellow === undefined
    ? undefined
    : pairOf(s.pairs, red.by, yellow.by);
  const quietFor = time({ hours: 1 }) - s.since;
  const late = quietFor >= PATIENCE;

  const places = [
    { side: "red" as Side, label: "Red", seat: red },
    { side: "yellow" as Side, label: "Yellow", seat: yellow },
  ].map(({ side, label, seat }) => ({
    side,
    label,
    taken: seat !== undefined,
    mine: seat !== undefined && seat.by === viewer,
    active: playing && turn === side,
    late: late && seat !== undefined && (!playing || turn === side),
    games: seat === undefined || pair === undefined
      ? 0
      : pair.one === seat.by
      ? pair.oneWon
      : pair.twoWon,
    name: seat === undefined ? "Empty seat" : nameFor(s.people, seat.by),
  }));

  const winner = won.length === 0 ? undefined : other(turn);
  const turnName = short(places.find((p) => p.side === turn)?.name ?? "");
  const lastName = short(places.find((p) => p.side !== turn)?.name ?? "");
  const left = s.left;
  const status = playing
    ? myTurn ? "Your turn" : `${turnName}’s turn`
    : !full
    ? s.seats.length === 1
      ? "Waiting for a second player"
      : "Who wants to play?"
    : winner === undefined
    ? "The board is full. Nobody wins."
    : winner === mySeat?.side
    ? "You win!"
    : `${lastName} wins!`;
  const detail = isExample
    ? "The board shows an example. Red has four in a row."
    : !full && left !== undefined
    ? `${short(nameFor(s.people, left.by))} has left the board${
      left.lost ? " and lost that game" : ""
    }.`
    : !full
    ? ""
    : moves === ""
    ? `${first === "red" ? "Red" : "Yellow"} begins.`
    : `${lastName} chose column ${moves.slice(-1)}, ${ago(quietFor)}.`;

  const scores = s.pairs
    .filter((p) => p.oneWon + p.twoWon + p.drawn > 0)
    .toSorted((a, b) => b.at - a.at).slice(0, SCORES);

  const joinHere = join(s);
  const take = sit(s);
  const put = drop(s);
  const again = nextGame(s);
  const askFirst = ask(s);
  const leave = standUp(s);
  const free = freeSeat(s);

  return {
    moves: s.moves,
    status,
    detail,
    won,
    players: places.map((p) => ({ name: p.name, games: p.games })),
    scores: scores.map((p) => ({
      one: nameFor(s.people, p.one),
      oneWon: p.oneWon,
      two: nameFor(s.people, p.two),
      twoWon: p.twoWon,
      drawn: p.drawn,
    })),
    join: joinHere,
    sit: take,
    drop: put,
    nextGame: again,
    standUp: leave,
    freeSeat: free,
    [TITLE]: "Four in a row",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#1f57a8", dark: "#8fb8f5" } }}>
        <div style={page}>
          <section
            aria-label="Players"
            style="flex:1 1 17rem;min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem"
          >
            <header>
              <h1 style={quiet}>Four in a row</h1>
              <p
                role="status"
                style={`margin:0;font-size:1.75rem;font-weight:700;line-height:1.2;${wrap}`}
              >
                {status}
              </p>
              <p style={`${quiet};${wrap}`}>{detail}</p>
            </header>

            <div style="display:flex;gap:0.75rem">
              {places.map((p) => {
                const sitLabel = `Play ${p.label.toLowerCase()}`;
                return (
                  <div
                    role="group"
                    aria-label={`${p.label} player`}
                    style={half(p.active)}
                  >
                    <div style="display:flex;align-items:center;gap:0.5rem;width:100%">
                      <span style={chip(p.side)} />
                      <strong style="margin-left:auto;font-size:2rem;line-height:1;font-variant-numeric:tabular-nums">
                        {p.taken && full ? p.games : ""}
                      </strong>
                    </div>
                    {
                      /* As high as the button, so that the board stays in its place
                        and a double click drops no piece. */
                    }
                    <div style="display:flex;align-items:center;width:100%;min-height:2.25rem">
                      {!p.taken && joined && !seated
                        ? (
                          <cf-button
                            color="primary"
                            variant="solid"
                            onClick={() => take({ side: p.side })}
                          >
                            {sitLabel}
                          </cf-button>
                        )
                        : (
                          <span style={wrap}>
                            {p.name}
                            {p.mine ? " (you)" : ""}
                          </span>
                        )}
                    </div>
                  </div>
                );
              })}
            </div>

            {!canWrite && <p style={quiet}>You can watch, but not play.</p>}
            <Join
              why="Join to take a seat. The others see your name."
              people={s.people}
              profile={s.profile}
              join={joinHere}
            />
          </section>

          <section
            aria-label="Board"
            style="flex:1 1 22rem;min-width:0;max-width:34rem"
          >
            <div style={stand}>
              {[0, 1, 2, 3, 4, 5].map((line) => (
                <div style="display:contents">
                  {[0, 1, 2, 3, 4, 5, 6].map((column) => {
                    const cell = line * COLUMNS + column;
                    return <div style={piece(board[cell] ?? "", cell)} />;
                  })}
                </div>
              ))}
              <div style={cover}>
                <svg
                  viewBox="0 0 76 88"
                  width="100%"
                  role="img"
                  aria-label={inWords(moves, first)}
                >
                  <path
                    d="M6 77h8l-3 10h-9z M62 77h8l4 10h-9z"
                    fill="#173f7c"
                  />
                  <path d={plate()} fill="#1f57a8" />
                  <path
                    d={rings(over ? won : last, over ? 2.6 : 0.9)}
                    fill={over ? "none" : "#ffffff"}
                    stroke="#ffffff"
                    stroke-width={over ? 1.4 : 0}
                  />
                </svg>
              </div>
              {playing && seated && [1, 2, 3, 4, 5, 6, 7].map((column) => {
                const open = myTurn && heightOf(moves, column) < ROWS;
                return (
                  <button
                    type="button"
                    aria-label={`Column ${column}`}
                    disabled={!open}
                    style={slot(column, open)}
                    onClick={() => put({ column, after: moves })}
                  >
                    {open && <span style={waiting(turn)} />}
                  </button>
                );
              })}
            </div>
          </section>

          <div style="flex:1 1 17rem;min-width:0;display:grid;justify-items:start;gap:0.75rem">
            {
              /* Below the board, and the text comes next. So the second press of
                a double click finds no other button here. */
            }
            {full && over && seated && (
              <cf-button
                color="primary"
                variant="solid"
                size="lg"
                onClick={again}
              >
                Next game
              </cf-button>
            )}
            <p style={quiet}>
              After three days without a move, others can free the seat of the
              player whose turn it is. If both have made a move, that player
              loses the game.
            </p>
            {seated && !s.asking && (
              <cf-button
                variant="ghost"
                onClick={() => askFirst({ asking: true })}
              >
                Leave the board
              </cf-button>
            )}
            {seated && s.asking && (
              <p style="margin:0">
                {playing && moves.length >= 2
                  ? "You lose this game if you leave now."
                  : "Your seat becomes free."}
              </p>
            )}
            {seated && s.asking && (
              <div style={row}>
                <cf-button
                  color="primary"
                  onClick={() => askFirst({ asking: false })}
                >
                  Stay
                </cf-button>
                <cf-button variant="outline" onClick={leave}>
                  Yes, leave
                </cf-button>
              </div>
            )}
            {places.map((p) => {
              // The names can be private, so the label does without them.
              const freeLabel = `Free the ${p.label.toLowerCase()} seat`;
              return p.late && joined && !p.mine && (
                <cf-button
                  variant="outline"
                  onClick={() => free({ side: p.side })}
                >
                  {freeLabel}
                </cf-button>
              );
            })}
          </div>

          <section
            aria-label="Scores"
            style="flex:1 1 22rem;min-width:0;max-width:34rem;display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;align-self:flex-start"
          >
            {scores.length > 0 && <h2 style={heading}>Scores</h2>}
            {scores.map((p) => (
              <div style={row}>
                <span style={`flex:1;${wrap}`}>
                  {nameFor(s.people, p.one)} and {nameFor(s.people, p.two)}
                </span>
                {p.drawn > 0 && <span style={quiet}>{p.drawn} drawn</span>}
                <strong>{p.oneWon} : {p.twoWon}</strong>
              </div>
            ))}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
