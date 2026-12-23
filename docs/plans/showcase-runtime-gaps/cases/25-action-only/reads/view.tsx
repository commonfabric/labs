/** @jsxImportSource @commonfabric/pattern-language */
import { handler, type InstanceRef, pattern, type PatternState, UI, type Verb } from "@commonfabric/pattern-language";
type Board = InstanceRef<{ last: string; sign: Verb<{ from: string }> }>;
interface State { board?: Board; }
const connect = handler<{ board: Board }, State>(({ board }, s) => { s.board = board; });
export default pattern((s: PatternState<State>) => {
  const { board } = s;
  return { connect: connect(s), [UI]: (<div>{board !== undefined && <p>board says {board.last}</p>}{board !== undefined && <button type="button" onClick={() => board.sign({ from: "view" })}>Sign there</button>}</div>) };
});
