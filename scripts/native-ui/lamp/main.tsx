// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language
import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Light {
  level: number;
  presenter: string;
}

const setLevel = handler<{ level: number }, Light>(({ level }, state) => {
  if (level < 0 || level > 100) throw new Error("Choose 0 to 100");
  state.level = level;
});

export default pattern((s: PatternState<Light>) => {
  const set = setLevel(s);
  return {
    level: s.level,
    setLevel: set,
    presentations: { terminal: s.presenter, swiftUI: s.presenter },
    [UI]: (
      <section>
        <h1>Studio light</h1>
        <p>{s.level}% brightness</p>
        <button type="button" onClick={() => set({ level: 20 })}>Low</button>
        <button type="button" onClick={() => set({ level: 90 })}>High</button>
      </section>
    ),
  };
});
