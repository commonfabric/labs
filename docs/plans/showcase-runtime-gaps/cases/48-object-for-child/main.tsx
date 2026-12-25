/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Both { title: string; price: string }
interface State { title: Default<string, "Pear"> }
interface Part { both: Both; presses: PerSession<Default<number, 0>> }
const use = handler<void, Part>((_, s) => { if (s.both.title === "Pear") s.presses = s.presses + 1; });
const Pair = pattern((s: PatternState<Part>) => ({ [UI]: <button type="button" onClick={use(s)}>{s.both.title} {s.both.price} {s.presses}</button> }));
export default pattern((s: PatternState<State>) => ({ [UI]: <main><Pair both={{ title: s.title, price: "x" }} /></main> }));
