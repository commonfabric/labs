// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type TrustedActionWriteWithIntegrity,
  UI,
} from "@commonfabric/pattern-language";

interface Light {
  level: number;
  presenter: string;
  locked: TrustedActionWriteWithIntegrity<
    Default<boolean, false>,
    typeof lock,
    "Lock",
    "LockLight",
    ["LockLight"]
  >;
}

const lock = handler<void, { locked: boolean }>((_, state) => {
  if (state.locked) throw new Error("Already locked");
  state.locked = true;
});

const setLevel = handler<{ level: number }, Light>(({ level }, state) => {
  if (state.locked) throw new Error("Light is locked");
  if (level < 0 || level > 100) throw new Error("Choose 0 to 100");
  state.level = level;
});

export default pattern((s: PatternState<Light>) => {
  const set = setLevel(s);
  return {
    level: s.level,
    locked: s.locked,
    lock: lock(s),
    setLevel: set,
    presentations: {
      android: s.presenter,
      terminal: s.presenter,
      swiftUI: s.presenter,
      web: s.presenter,
    },
    [UI]: (
      <section>
        <h1>Studio light</h1>
        <p>{s.level}% brightness</p>
        <p>Keep {s.level}% until restart</p>
        <button type="button" onClick={lock(s)}>Lock this light</button>
        <p>{s.locked ? "Locked" : "Adjustable"}</p>
        <button type="button" onClick={() => set({ level: 20 })}>Low</button>
        <button type="button" onClick={() => set({ level: 90 })}>High</button>
      </section>
    ),
  };
});
