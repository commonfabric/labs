import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { main } from "../src/cli/compile.ts";
import {
  compilePatternSource,
  decodeExecutablePlan,
  parsePlanLock,
} from "../src/mod.ts";
import { installBundle } from "./harness/native.ts";

const imports =
  'import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";';
const files = {
  "/app.tsx": imports + `
    import {Card as A} from "./a.tsx";
    import {Card as B} from "./b.tsx";
    export const App=pattern((s:PatternState<{title:string}>)=>({[UI]:<div><A title={s.title}/><B title={s.title}/></div>}));
  `,
  "/a.tsx": imports +
    "export const Card=pattern((s:PatternState<{title:string}>)=>({[UI]:<p>{s.title}</p>}));",
  "/b.tsx": imports +
    "export const Card=pattern((s:PatternState<{title:string}>)=>({[UI]:<div>{s.title}</div>}));",
};
function state(event: string, extra: boolean) {
  return imports + `
    interface Row{label:string; ${extra ? "rank?:number" : ""}}
    interface State{rows:Default<Row[],[]>}
    const add=handler<{label:string},State>((${event},state)=>{state.rows.push({label:${event}.label});});
    export const App=pattern((s:PatternState<State>)=>({add:add(s)}));
  `;
}

describe("compiling durable plans", () => {
  it("installs both Card declarations under distinct hashes and lineages", async () => {
    const result = compilePatternSource(files, "/app.tsx");
    if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
    expect([...result.children.keys()].sort()).toEqual([
      "./a.tsx#Card",
      "./b.tsx#Card",
    ]);
    const children = [...result.children.values()];
    expect(new Set(children.map((p) => p.plan.header.lineage.toHex())).size)
      .toBe(2);
    expect(new Set(children.map((p) => p.planHash.toHex())).size).toBe(2);
    expect([...result.links.values()].sort()).toEqual(
      [...result.children.keys()].sort(),
    );
    for (const [id, sub] of result.plan.subPlans) {
      expect(sub.target).toEqual({
        variant: "Plan",
        hash: result.children.get(result.links.get(id)!)!.planHash,
      });
    }
    expect(await installBundle([...children, result])).toBe(3);
  });
  it("keeps allocation identities on a parameter rename and reserves retired fields", () => {
    const entry = "/main.ts";
    const first = compilePatternSource({ [entry]: state("e", true) }, entry);
    if (!first.accepted) throw new Error(JSON.stringify(first.diagnostics));
    const second = compilePatternSource({ [entry]: state("ev", true) }, entry, {
      lock: first.lock,
    });
    if (!second.accepted) throw new Error(JSON.stringify(second.diagnostics));
    expect(second.lock).toEqual(first.lock);
    expect(second.planBytes).toEqual(first.planBytes);
    expect(Object.keys(first.lock.derivedSites.active).length).toBeGreaterThan(
      0,
    );
    const removed = compilePatternSource(
      { [entry]: state("ev", false) },
      entry,
      { lock: second.lock, updateLock: true },
    );
    if (!removed.accepted) throw new Error(JSON.stringify(removed.diagnostics));
    const rel = first.lock.relations.active["entry#App.rows"];
    const rank = first.lock.fields[rel].active.rank;
    expect(removed.lock.fields[rel].retired).toContain(rank);
    const restored = compilePatternSource(
      { [entry]: state("ev", true) },
      entry,
      { lock: removed.lock, updateLock: true },
    );
    if (!restored.accepted) {
      throw new Error(JSON.stringify(restored.diagnostics));
    }
    expect(restored.lock.fields[rel].active.rank).not.toBe(rank);
  });
  // The package's read-only test job exercises the in-memory cases above.
  if (Deno.permissions.querySync({ name: "write" }).state === "granted") {
    it("installs a complete bundle from just the CLI manifest and plan files", async () => {
      const dir = Deno.makeTempDirSync();
      try {
        for (const [path, text] of Object.entries(files)) {
          Deno.writeTextFileSync(dir + path, text);
        }
        const entry = dir + "/app.tsx";
        expect(main([entry, "--init-lock"])).toBe(0);
        const manifest = JSON.parse(
          Deno.readTextFileSync(dir + "/app.plan.manifest.json"),
        );
        const hashes = Object.keys(manifest.plans);
        expect(hashes).toHaveLength(3);
        const root = manifest.plans[manifest.root];
        expect(Object.values(root.edges).sort()).toEqual(
          hashes.filter((h) => h !== manifest.root).sort(),
        );
        const frames = hashes.map((hash) => {
          const artifact = manifest.plans[hash];
          const planBytes = Deno.readFileSync(dir + "/" + artifact.filename);
          expect(decodeExecutablePlan(planBytes).header.lineage.toHex()).toBe(
            artifact.lineage,
          );
          return { planBytes, planHash: Uint8Array.fromHex(hash) };
        });
        expect(await installBundle(frames)).toBe(3);
      } finally {
        Deno.removeSync(dir, { recursive: true });
      }
    });
    it("creates locks exclusively and updates from the existing history", () => {
      const dir = Deno.makeTempDirSync();
      try {
        const entry = dir + "/main.ts";
        const lock = dir + "/durable.lock";
        const args = [entry, "--lock", lock];
        Deno.writeTextFileSync(entry, state("e", true));
        expect(() => main(args)).toThrow("--init-lock");
        expect(main([...args, "--init-lock"])).toBe(0);
        const previous = Deno.readTextFileSync(lock);
        expect(() => main([...args, "--init-lock"])).toThrow("--update-lock");
        Deno.writeTextFileSync(entry, state("ev", true));
        expect(main(args)).toBe(0);
        expect(Deno.readTextFileSync(lock)).toBe(previous);
        Deno.writeTextFileSync(entry, state("ev", false));
        expect(main([entry, "--out-lock", lock])).toBe(1);
        expect(Deno.readTextFileSync(lock)).toBe(previous);
        expect(main([...args, "--update-lock"])).toBe(0);
        const fresh = parsePlanLock(Deno.readTextFileSync(lock));
        const rel = fresh.relations.active["entry#App.rows"];
        expect(fresh.fields[rel].retired).toContain(
          parsePlanLock(previous).fields[rel].active.rank,
        );
      } finally {
        Deno.removeSync(dir, { recursive: true });
      }
    });
  }
});
