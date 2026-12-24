/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/** A page in another space, which shows the board and calls it in two ways. */

import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
type Board = InstanceRef<{ total: number; add: Verb<{ by: number }> }>;
type State = { board?: PerSpace<Board> };
const connect = handler<{ board: Board }, State>(({ board }, s) => {
  s.board = board;
});
const addTwo = handler<void, State>((_, { board }) => {
  if (board === undefined) throw new Error("Choose a board first.");
  board.add({ by: 2 });
});
export default pattern((s: PatternState<State>) => {
  const { board } = s;
  return {
    connect: connect(s),
    [UI]: (
      <div>
        {board !== undefined && <p>View total {board.total}</p>}
        <button type="button" onClick={addTwo(s)}>Add two</button>
        {board !== undefined && (
          <button
            type="button"
            onClick={() => board.add({ by: 1 })}
          >
            Add one
          </button>
        )}
      </div>
    ),
  };
});
