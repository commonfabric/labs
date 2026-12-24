/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, UI } from "@commonfabric/pattern-language";
interface State { steps: PerSpace<Default<number, 0>>; text: PerSession<Default<string, "">>; at: PerSession<Default<string, "50">>; }
const step = handler<void, Pick<State, "steps">>((_, s) => { s.steps = s.steps + 1; });
const type = handler<{ value: string }, Pick<State, "text">>(({ value }, s) => { s.text = value; });
const slide = handler<{ value: string }, Pick<State, "at">>(({ value }, s) => { s.at = value; });
export default pattern((s: PatternState<State>) => ({
  [UI]: (<main><p>steps {s.steps}, slider {s.at}, text [{s.text}]</p><button type="button" onClick={step(s)}>Step</button>
    <textarea aria-label="Words" onInput={type(s)} /><input type="range" aria-label="Try" value="50" onInput={slide(s)} /></main>),
}));
