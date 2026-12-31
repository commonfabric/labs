/** Exercises a complete match on a shared device and checks both board views. */

import { button, test } from "@commonfabric/pattern-language/test";

import Battleship from "./main.tsx";

/** The handoff protects both boards until the next player is ready. */
export const play =
  test("hands off after each shot and ends on the last hit", (t) => {
    const owner = t.owner("Ada");
    const game = Battleship({});
    return [
      owner.sees(game.phase, "playing"),
      owner.sees(game.currentTurn, 1),
      owner.sees(game.viewingAs, undefined),
      owner.sees(game.winner, undefined),
      owner.sees(game.awaitingPass, false),
      owner.sees(
        game.shots1,
        (shots) =>
          shots.length === 10 &&
          shots.every((row) =>
            row.length === 10 && row.every((shot) => shot === "empty")
          ),
      ),
      owner.sees(
        game.shots2,
        (shots) =>
          shots.length === 10 &&
          shots.every((row) =>
            row.length === 10 && row.every((shot) => shot === "empty")
          ),
      ),
      owner.sends(game.playerReady, {}),
      owner.sees(game.viewingAs, 1),
      owner.sees(game.currentTurn, 1),
      owner.sees(game.victoryStyle, "display:none;flex-direction:column"),
      owner.sees(game.transitionStyle, "display:none;flex-direction:column"),
      owner.sees(game.gameStyle, "display:block"),
      owner.sees(
        game.passStyle,
        "display:none;background-color:#1e40af;padding:16px",
      ),
      owner.lacks(button("Pass to Player 2")),
      owner.sees(
        game.own,
        (cells) =>
          cells.length === 100 && cells[0].label === "A1" &&
          cells[0].content === "" &&
          cells[0].style ===
            "background-color:#22c55e;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),
      owner.sees(
        game.own,
        (cells) =>
          cells.length === 100 && cells[90].label === "A10" &&
          cells[90].content === "" &&
          cells[90].style ===
            "background-color:#1e3a5f;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),
      owner.sees(
        game.enemy,
        (cells) =>
          cells.length === 100 && cells[90].label === "A10" &&
          cells[90].content === "" &&
          cells[90].style ===
            "background-color:#1e3a5f;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),
      owner.sees(
        game.enemy,
        (cells) =>
          cells.length === 100 && cells[12].label === "C2" &&
          cells[12].content === "" &&
          cells[12].style ===
            "background-color:#1e3a5f;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),

      owner.presses(button("A10")),
      owner.sees(game.shots2, (shots) => shots[9][0] === "miss"),
      owner.sees(game.currentTurn, 2),
      owner.sees(game.awaitingPass, true),
      owner.sees(
        game.enemy,
        (cells) =>
          cells.length === 100 && cells[90].label === "A10" &&
          cells[90].content === "O" &&
          cells[90].style ===
            "background-color:#374151;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),
      owner.sees(game.lastMessage, "A10: Miss."),
      owner.sees(
        game.passStyle,
        "display:block;background-color:#1e40af;padding:16px",
      ),
      owner.sees(game.passLabel, "Pass to Player 2"),
      owner.sends(game.passDevice, {}),
      owner.sees(game.viewingAs, undefined),
      owner.sees(game.awaitingPass, false),
      owner.sends(game.playerReady, {}),
      owner.sees(game.viewingAs, 2),
      owner.sends(game.fireShot, { row: 0, col: 0 }),
      owner.sees(game.shots1, (shots) => shots[0][0] === "hit"),
      owner.sees(game.currentTurn, 1),
      owner.sees(
        game.own,
        (cells) =>
          cells.length === 100 && cells[90].label === "A10" &&
          cells[90].content === "O" &&
          cells[90].style ===
            "background-color:#374151;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),
      owner.sees(
        game.enemy,
        (cells) =>
          cells.length === 100 && cells[0].label === "A1" &&
          cells[0].content === "X" &&
          cells[0].style ===
            "background-color:#dc2626;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),
      owner.sees(game.lastMessage, "A1: Hit!"),
      owner.sends(game.passDevice, {}),
      owner.sees(game.victoryStyle, "display:none;flex-direction:column"),
      owner.sees(game.transitionStyle, "display:flex;flex-direction:column"),
      owner.sees(game.gameStyle, "display:none"),
      owner.sees(game.own, []),
      owner.sees(game.enemy, []),
      owner.lacks(button("A10")),
      owner.sees(game.prompt, "I'm Player 1 - Ready!"),
      owner.presses(button("I'm Player 1 - Ready!")),
      owner.sees(
        game.own,
        (cells) =>
          cells.length === 100 && cells[0].label === "A1" &&
          cells[0].content === "X" &&
          cells[0].style ===
            "background-color:#dc2626;color:white;border:0;display:grid;place-items:center;font-weight:bold;aspect-ratio:1",
      ),

      // Play out the match. Player two aims only at water from here on.

      // Carrier.
      owner.sends(game.fireShot, { row: 1, col: 2 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 0 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 2, col: 2 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 1 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 2 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 2 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 4, col: 2 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 3 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 5, col: 2 }),
      owner.sees(game.lastMessage, "C6: Hit! You sunk the Carrier!"),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 4 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),

      // Battleship.
      owner.sends(game.fireShot, { row: 0, col: 6 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 5 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 0, col: 7 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 6 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 0, col: 8 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 7 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 0, col: 9 }),
      owner.sees(game.lastMessage, "J1: Hit! You sunk the Battleship!"),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 8 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),

      // Cruiser.
      owner.sends(game.fireShot, { row: 6, col: 0 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 1, col: 9 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 6, col: 1 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 0 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 6, col: 2 }),
      owner.sees(game.lastMessage, "C7: Hit! You sunk the Cruiser!"),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 1 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),

      // Submarine.
      owner.sends(game.fireShot, { row: 7, col: 4 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 2 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 8, col: 4 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 3 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 9, col: 4 }),
      owner.sees(game.lastMessage, "E10: Hit! You sunk the Submarine!"),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 4 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),

      // Destroyer.
      owner.sends(game.fireShot, { row: 9, col: 8 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 3, col: 5 }),
      owner.sends(game.passDevice, {}),
      owner.sends(game.playerReady, {}),
      owner.sees(game.phase, "playing"),
      owner.sees(game.shots2, (shots) => shots[9][9] === "empty"),
      owner.sends(game.fireShot, { row: 9, col: 9 }),
      owner.sees(game.phase, "finished"),
      owner.sees(game.winner, 1),
      owner.sees(game.viewingAs, 1),
      owner.sees(game.awaitingPass, false),
      owner.sees(game.shots2, (shots) => shots[9][9] === "hit"),
      owner.sees(
        game.lastMessage,
        "J10: Hit! You sunk the Destroyer! Player 1 wins!",
      ),
      owner.sees(game.victory, "Player 1 Wins!"),
      owner.sees(game.victoryStyle, "display:flex;flex-direction:column"),
      owner.sees(game.transitionStyle, "display:none;flex-direction:column"),
      owner.sees(game.gameStyle, "display:none"),
      owner.lacks(button("A10")),
      owner.sends(game.passDevice, {}),
      owner.sees(game.phase, "finished"),
      owner.sees(game.winner, 1),
      owner.sees(game.viewingAs, 1),
      owner.sees(game.awaitingPass, false),
      owner.sees(game.shots2, (shots) => shots[9][9] === "hit"),
      owner.sees(
        game.lastMessage,
        "J10: Hit! You sunk the Destroyer! Player 1 wins!",
      ),
      owner.sees(game.victory, "Player 1 Wins!"),
      owner.sees(game.victoryStyle, "display:flex;flex-direction:column"),
      owner.sees(game.transitionStyle, "display:none;flex-direction:column"),
      owner.sees(game.gameStyle, "display:none"),
      owner.lacks(button("A10")),
      owner.sends(game.resetGame, {}),
      owner.sees(game.phase, "playing"),
      owner.sees(game.currentTurn, 1),
      owner.sees(game.viewingAs, undefined),
      owner.sees(game.winner, undefined),
      owner.sees(
        game.shots1,
        (shots) =>
          shots.length === 10 &&
          shots.every((row) =>
            row.length === 10 && row.every((shot) => shot === "empty")
          ),
      ),
      owner.sees(
        game.shots2,
        (shots) =>
          shots.length === 10 &&
          shots.every((row) =>
            row.length === 10 && row.every((shot) => shot === "empty")
          ),
      ),
    ];
  });

/** Refused and out-of-sequence actions cannot advance a match. */
export const guards =
  test("locks the boards during handoff and rejects reader writes", (t) => {
    const owner = t.owner("Ada");
    const reader = t.reader("Ben");
    const guest = t.stranger("Cam");
    const game = Battleship({});
    return [
      guest.sends(game.playerReady, {}).refused("not-found"),
      reader.lacks(button("A1")),
      reader.sends(game.playerReady, {}).refused("role"),
      owner.sends(game.fireShot, { row: 9, col: 0 }),
      owner.sees(game.currentTurn, 1),
      owner.presses(button("I'm Player 1 - Ready!")),
      owner.sends(game.passDevice, {}),
      owner.sees(game.viewingAs, 1),
      owner.sends(game.fireShot, { row: -1, col: 0 }),
      owner.sees(game.awaitingPass, false),
      owner.presses(button("A10")),
      owner.sends(game.playerReady, {}),
      owner.sends(game.fireShot, { row: 0, col: 0 }),
      owner.sees(game.shots1, (shots) => shots[0][0] === "empty"),
      owner.sees(game.currentTurn, 2),
      reader.sees(game.awaitingPass, true),
      reader.sends(game.passDevice, {}).refused("role"),
      owner.presses(button("Pass to Player 2")),
      owner.presses(button("I'm Player 2 - Ready!")),
      reader.lacks(button("Pass to Player 2")),
      reader.sends(game.fireShot, { row: 0, col: 0 }).refused("role"),
      owner.sees(button("A1").all["data-pending-text"], ["Target: A1"]),
      owner.presses(button("A1")),
      owner.presses(button("Pass to Player 1")),
      owner.presses(button("I'm Player 1 - Ready!")),
      owner.sends(game.fireShot, { row: 9, col: 0 }),
      owner.sees(game.currentTurn, 1),
      owner.sees(game.awaitingPass, false),
      reader.sees(game.viewingAs, 1),
      reader.sends(game.resetGame, {}).refused("role"),
      owner.presses(button("Reset Game")),
      owner.sees(game.viewingAs, undefined),
      owner.lacks(button("A10")),
    ];
  });

export const suppliedBoard =
  test("reset clears custom shots on a supplied board", (t) => {
    const owner = t.owner("Ada");
    const game = Battleship({
      squares: [{
        row: 0,
        col: 0,
        label: "A1",
        first: "Carrier",
        second: "",
        shot1: "empty",
        shot2: "unknown",
      }],
    });
    return [
      owner.sees(game.shots2, (shots) => shots[0][0] === "unknown"),
      owner.sends(game.resetGame, {}),
      owner.sees(game.shots2, (shots) => shots[0][0] === "empty"),
      owner.sends(game.resetGame, {}),
      owner.sees(game.shots2, (shots) => shots[0][0] === "empty"),
    ];
  });
