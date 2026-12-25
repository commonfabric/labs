// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Binds one text to each kind of control. Once somebody has written the text,
 * only that person may see it.
 */

import {
  type AuthoredByCurrentUser,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type RequiresIntegrity,
  UI,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Author = readonly [{ kind: "authored-by"; subject: CurrentPrincipal }];
type Written = AuthoredByCurrentUser<
  WriteAuthorizedBy<Default<string, "loose">, typeof write>
>;

interface State {
  text: RequiresIntegrity<Written, Author>;
  writes: Default<number, 0>;
}

const write = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.text = detail.value;
  s.writes += 1;
});
const count = handler<{ value: string }, State>((_, s) => {
  s.writes += 1;
});
const check = handler<{ checked: boolean }, State>((_, s) => {
  s.writes += 1;
});

export default pattern((s: PatternState<State>) => {
  const say = write(s);
  return {
    [UI]: (
      <main>
        <h2>{s.writes} writes</h2>
        <p>{s.text}</p>
        <cf-input value={s.text} oncf-input={write(s)} />
        <cf-textarea value={s.text} oncf-input={write(s)} />
        <select value={s.text} onChange={count(s)}>
          <option value="pear">Pear</option>
          <option value="plum">Plum</option>
        </select>
        <cf-checkbox checked={s.text === "pear"} oncf-change={check(s)}>
          Is it a pear?
        </cf-checkbox>
        <input value={s.text} onInput={count(s)} />
        <textarea value={s.text} onInput={count(s)} />
        <cf-textarea
          aria-label="New text"
          oncf-input={write(s)}
        />
        <button
          type="button"
          onClick={() => say({ detail: { value: "pear" } })}
        >
          Pear
        </button>
        <button
          type="button"
          onClick={() => say({ detail: { value: "plum" } })}
        >
          Plum
        </button>
      </main>
    ),
  };
});
