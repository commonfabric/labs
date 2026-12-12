import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { census, report } from "../src/cli/census.ts";
import { createPatternProgram } from "../src/lower/source.ts";
import { checkPattern, compilePattern } from "../src/mod.ts";

const imports =
  'import { pattern, handler, type PatternState, UI } from "@commonfabric/pattern-language";';

describe("census", () => {
  it("rejects an empty selection even when other sources are available", async () => {
    await expect(census({})).rejects.toThrow("at least one source file");
    await expect(census({ "/unused.ts": "export {}" }, [])).rejects.toThrow(
      "at least one source file",
    );
  });
  it("reports every scanned directory including directories with no entries", async () => {
    const modules = await census({
      "/one/app.ts": "export const x=Date.now();",
    });
    const output = report(modules, ["one", "two/empty"]);
    expect(output).toContain("one");
    expect(output).toContain("two/empty");
  });
  it("counts each nested body once and shares imported bodies across entries", async () => {
    const files = {
      "/one.tsx": imports + `
        import {twice} from "./shared.ts";
        const App=pattern((s:PatternState<{n:number}>)=>{
          const change=handler<void,{n:number}>((_,row)=>{
            const increment=()=>row.n++;
            increment();
          });
          const values=[s.n].map(value=>twice(value));
          return {values,change:change(s)};
        });
      `,
      "/two.ts":
        'import {twice} from "./shared.ts"; export function sum(){return twice(1)}',
      "/shared.ts": "export const twice=(n:number)=>n*2;",
    };
    const modules = await census(files, [...Object.keys(files), "/one.tsx"]);
    expect(modules.map((m) => [m.path, m.bodies])).toEqual([["/one.tsx", 4], [
      "/shared.ts",
      1,
    ], ["/two.ts", 1]]);
    expect(modules.reduce((sum, m) => sum + m.bodies, 0)).toBe(6);
  });
  it("agrees with the compiler on diagnostics and resolves actual library members", async () => {
    const files = {
      "/broken.ts": `
      const x=[1,2].copyWithin(0,1);
      const local={copyWithin(){return 1}};
      local.copyWithin();
      export const clock=()=>Date.now();
    `,
    };
    const [result] = await census(files);
    const program = createPatternProgram(files, result.path);
    const check = checkPattern(program);
    const compiled = compilePattern(program);
    expect(result.bodies).toBe(check.bodyCount);
    expect(result.errors).toEqual(compiled.diagnostics);
    expect(Object.values(result.counts).reduce((a, b) => a + b, 0)).toBe(
      compiled.diagnostics.length,
    );
    expect(result.members).toEqual({ "Array.copyWithin": 1 });
    expect(result.accepted).toBe(false);
    expect(result.plans).toBe(0);
  });
  it("keeps imported errors separate from the importing module", async () => {
    const files = {
      "/a.ts": 'import { now } from "./b.ts"; export const tick=()=>now();',
      "/b.ts": "export const now=()=>Date.now();",
    };
    const [entry, dependency] = await census(files);
    expect(entry.counts.dependency).toBe(1);
    expect(entry.imported).toEqual(dependency.counts);
    expect(entry.bodies + dependency.bodies).toBe(2);
    expect(entry.accepted).toBe(false);
  });
  it("uses resolved keys and array symbols to count migration sites", async () => {
    const [result] = await census({
      "/a.ts":
        'export function record(key:string,items:number[]){const local={join:()=>"x"};return {[key]:items.join(",")+local.join()+JSON.stringify(items)}}',
    });
    expect(result.sites.keys).toBe(1);
    expect(result.sites.lists).toBe(2);
  });
  it("verifies and compares the native results and JSX of each accepted module", async () => {
    const modules = await census({
      "/a.tsx": imports +
        `export const A=pattern((s:PatternState<{n:number}>)=>({double:s.n*2,[UI]:<p>{s.n}</p>}));`,
      "/b.tsx": imports +
        `export const B=pattern((s:PatternState<{title:string}>)=>({label:s.title+"!"}));`,
    });
    expect(modules.map((m) => m.failures)).toEqual([[], []]);
    expect(modules.map((m) => [m.accepted, m.plans, m.verified, m.compared]))
      .toEqual([[true, 1, 1, 1], [true, 1, 1, 1]]);
  });
  it("withholds acceptance when verification succeeds without an observable JS result", async () => {
    const [result] = await census({
      "/a.tsx": imports + `
      const add=handler<void,{n:number}>((_,s)=>{s.n=s.n+1;});
      export const A=pattern((s:PatternState<{n:number}>)=>({add:add(s)}));`,
    });
    expect(result.verified).toBe(1);
    expect(result.compared).toBe(0);
    expect(result.accepted).toBe(false);
    expect(result.counts.plain).toBe(1);
  });
});
