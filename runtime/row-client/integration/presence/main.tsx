// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exercises the local and mixed paths with the same rendered list. */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Presence,
  present,
  UI,
} from "@commonfabric/pattern-language";

interface Board {
  pointer: Presence<number>;
  saved: Default<number, 0>;
}

const drag = handler<void, Board>((_, board) => {
  board.pointer = 42;
});

const drop = handler<void, Board>((_, board) => {
  board.saved = 42;
  board.pointer = undefined;
});

export const Pointers = pattern((board: PatternState<Board>) => ({
  [UI]: (
    <div>
      <button type="button" onClick={drag(board)}>Drag</button>
      <button type="button" onClick={drop(board)}>Drop</button>
      <strong>{board.saved}</strong>
      {present(board.pointer).map((entry) => (
        <span>{entry.own ? entry.value : board.saved + entry.value}</span>
      ))}
    </div>
  ),
}));
