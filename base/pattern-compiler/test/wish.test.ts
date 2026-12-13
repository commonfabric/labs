import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  compilePatternSource,
  decodeExecutablePlan,
  evaluatePlain,
} from "../src/mod.ts";
import { installBundle } from "./harness/native.ts";

const compile = (source: string) =>
  compilePatternSource({ "/main.tsx": source }, "/main.tsx");

describe("T-LANG-23 wishes", () => {
  it("compiles and installs the tasting sheet with two named home inputs", async () => {
    const result = compile(
      Deno.readTextFileSync(
        new URL(
          "../../../runtime/core/compiler/tests/fixtures/tasting.tsx",
          import.meta.url,
        ),
      ),
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const plan = decodeExecutablePlan(result.planBytes);
    expect(
      [...plan.inputs.values()].flatMap((i) => i.wish ? [i.wish] : []).sort((
        a,
        b,
      ) => a.name.localeCompare(b.name)),
    ).toEqual([{ source: { variant: "Home" }, name: "taster" }, {
      source: { variant: "Home" },
      name: "tasterChooser",
    }]);
    expect(await installBundle([result])).toBe(1);
  });
  for (
    const [reason, declarations, body] of [
      [
        "row field",
        "interface Row { x:Wish<string,'space','x'> } interface Input { xs:Row[] }",
        "<p/>",
      ],
      [
        "broad name",
        "interface Input { x:Wish<string,'space',string> }",
        "<p/>",
      ],
      [
        "unknown source",
        "interface Input { x:Wish<string,'other','x'> }",
        "<p/>",
      ],
      [
        "space scope",
        "interface Input { x:PerSpace<Wish<string,'home','x'>> }",
        "<p/>",
      ],
      [
        "session scope",
        "interface Input { x:Wish<PerSession<string>,'home','x'> }",
        "<p/>",
      ],
      [
        "unguarded rows",
        "interface Row { x:string } interface Input { xs:Wish<Row[],'space','xs'> }",
        "<p>{s.xs.map(r=><span>{r.x}</span>)}</p>",
      ],
    ]
  ) {
    it("rejects " + reason, () => {
      const result = compile(
        `import {pattern,UI,type Wish,type PerSpace,type PerSession,type PatternState} from '@commonfabric/pattern-language'; ${declarations} export const App=pattern((s:PatternState<Input>)=>({[UI]:${body}}));`,
      );
      expect(result.accepted).toBe(false);
    });
  }
  it("uses the supplied binding in plain evaluation", () => {
    expect(evaluatePlain([{ taster: { name: "Alex" } }], (s) => s.taster.name))
      .toBe("Alex");
  });
});

describe("T-LANG-23 wish consumers", () => {
  it("uses the declared input in handler state", async () => {
    const result = compile(
      `import {pattern,handler,UI,type PatternState,type Wish,type Default} from "@commonfabric/pattern-language";
interface Input { x:Wish<string,"home","fruit">; written:Default<string,""> }
const copy=handler<void,Input>((_,s)=>{s.written=s.x;});
export const App=pattern((s:PatternState<Input>)=>({[UI]:<button onClick={copy(s)}>{s.written}</button>}));`,
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const plan = decodeExecutablePlan(result.planBytes);
    const wish = [...plan.inputs].find(([, i]) => i.wish)?.[0];
    expect(
      [...plan.handlers.values()].some((h) =>
        [...h.state.values()].includes(wish!)
      ),
    ).toBe(true);
    expect(await installBundle([result])).toBe(1);
  });
  it("exposes refusal to the authored availability guard", async () => {
    const result = compile(
      `import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Input { x:Wish<string,"home","fruit"> }
export const App=pattern((s:PatternState<Input>)=>({[UI]:<p>{isReady(s.x)?s.x:"waiting"}</p>}));`,
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const plan = decodeExecutablePlan(result.planBytes);
    expect(
      [...plan.queries.values()].some((q) =>
        q.viewerDependent && q.guards.length
      ),
    ).toBe(true);
    expect(await installBundle([result])).toBe(1);
  });
});

describe("T-LANG-23 collection availability", () => {
  it("guards a wished count before reading it", async () => {
    const result = compile(
      `import {pattern,UI,isReady,type PatternState,type Wish} from "@commonfabric/pattern-language";
interface Row { x:string }
interface Input { xs:Wish<Row[],"space","fruit"> }
export const App=pattern((s:PatternState<Input>)=>({[UI]:<p>{isReady(s.xs)?s.xs.length:0}</p>}));`,
    );
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    const plan = decodeExecutablePlan(result.planBytes);
    expect([...plan.queries.values()].some((q) => q.guards.length)).toBe(true);
    expect(await installBundle([result])).toBe(1);
  });
});
