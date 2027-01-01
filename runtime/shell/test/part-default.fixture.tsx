// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

export const Card = pattern((
  s: PatternState<{ title: string; count: Default<number, 7> }>,
) => ({ [UI]: <p>{`${s.title} counts ${s.count}`}</p> }));

export const Given = pattern((
  s: PatternState<{ title: string; count: Default<number, 7> }>,
) => ({ [UI]: <p>{`${s.title} counts ${s.count}`}</p> }));

export const Page = pattern((
  s: PatternState<{ title: Default<string, "Oven"> }>,
) => ({
  [UI]: (
    <main>
      <Card title={s.title} />
      <Given title="Pan" count={3} />
    </main>
  ),
}));
export default Page;
