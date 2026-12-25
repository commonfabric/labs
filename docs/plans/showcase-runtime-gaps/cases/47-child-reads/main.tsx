/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSession, UI, type WriteAuthorizedBy } from "@commonfabric/pattern-language";
interface State { title: WriteAuthorizedBy<Default<string, "">, typeof add> }
const add = handler<void, State>((_, s) => { s.title = "Pear"; });
interface Part { text: string; presses: PerSession<Default<number, 0>> }
const use = handler<void, Part>((_, s) => { if (s.text === "Pear") s.presses = s.presses + 1; });
const Memo = pattern((s: PatternState<Part>) => ({ [UI]: <button type="button" onClick={use(s)}>Use {s.presses}</button> }));
export default pattern((s: PatternState<State>) => ({ [UI]: <div><button type="button" onClick={add(s)}>Add</button><Memo text={s.title} /></div> }));
