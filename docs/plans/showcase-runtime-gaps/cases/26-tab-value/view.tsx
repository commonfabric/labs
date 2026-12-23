/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

type Board = InstanceRef<{
  free: boolean;
  finish: Verb<{ machine: number }>;
}>;

type State = { board?: Board };

const connect = handler<{ board: Board }, State>(({ board }, s) => {
  s.board = board;
});

export default pattern((s: PatternState<State>) => {
  const { board } = s;
  return {
    connect: connect(s),
    line: board === undefined ? "none" : board.free ? "free" : "in use",
    [UI]: (
      <div>
        {board !== undefined && (
          <button
            type="button"
            onClick={() => board.finish({ machine: 2 })}
          >
            I have finished
          </button>
        )}
      </div>
    ),
  };
});
