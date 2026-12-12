import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  checkPattern,
  compilePatternSource,
  decodeDebugFrame,
  explainRefusal,
  type FlowDecider,
  loadFlowDecider,
  type PolicyDef,
} from "../src/mod.ts";
import { createPatternProgram } from "../src/lower/source.ts";
import { installBundle, runNativePlan } from "./harness/native.ts";

async function kernel() {
  const result = await new Deno.Command("cargo", {
    cwd: new URL("../../../runtime/core/", import.meta.url),
    args: [
      "build",
      "--quiet",
      "--locked",
      "-p",
      "commonfabric-core-wasm",
      "--target",
      "wasm32-unknown-unknown",
      "--release",
      "--message-format=json",
    ],
    stderr: "inherit",
  }).output();
  if (!result.success) throw new Error("Kernel build failed.");
  for (
    const line of new TextDecoder().decode(result.stdout).trim().split("\n")
  ) {
    const artifact = JSON.parse(line);
    if (artifact.target?.name === "commonfabric_core_wasm") {
      for (const file of artifact.filenames ?? []) {
        if (file.endsWith(".wasm")) {
          return loadFlowDecider(
            await Deno.readFile(file),
          );
        }
      }
    }
  }
  throw new Error("Missing flow tooling build.");
}
let instance: Promise<FlowDecider> | undefined;
function decide() {
  return instance ??= kernel();
}

const source =
  `import {pattern,handler,type PatternState,type Default,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Secret<T>=Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"did:key:alice"}]>;
interface Row { value:number }
interface State {rows:Secret<Default<Row[],[]>>; result:Default<number,0>}
function inner(rows:Row[]){ return rows.length>0; }
function outer(rows:Row[]){return inner(rows);}
const write=handler<void,State>((_,state)=>{
 if(outer(state.rows)) state.result=1;
});
export const App=pattern((state:PatternState<State>)=>({write:write(state)}));`;
const write = "if(outer(state.rows)) state.result=1;";
const permitted = source.replace(
  "result:Default<number,0>",
  "result:Secret<Default<number,0>>",
);
const dependent = source.replace(
  "result:Default<number,0>",
  'result:Confidential<Default<number,0>,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>',
);
function compile(text: string, flowDecider?: FlowDecider, file = "/main.tsx") {
  return compilePatternSource({ [file]: text }, file, { flowDecider });
}
function accepted(result: ReturnType<typeof compile>) {
  if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
  return result;
}
function forViewer(policies: ReadonlyMap<number, PolicyDef>, viewer: string) {
  const resolved = structuredClone(policies);
  for (const policy of resolved.values()) {
    for (const clause of policy.confidentiality.clauses) {
      for (const atom of clause.alternatives) {
        Object.assign(atom, {
          parameters: atom.parameters.map((term) =>
            term.variant === "Context"
              ? { variant: "Principal", value: viewer }
              : term
          ),
        });
      }
    }
  }
  return resolved;
}

describe("Kernel flow verdicts", () => {
  it("reports flows in accepted bodies alongside an unsupported sibling", async () => {
    const text = source + "\nexport const unsupported=()=>Date.now();";
    const program = createPatternProgram({ "/main.tsx": text }, "/main.tsx");
    const check = await decide();
    for (
      const result of [
        checkPattern(program, undefined, check),
        compile(text, check),
      ]
    ) {
      expect(result.accepted).toBe(false);
      expect(result.flowAnalysis).toBe("enabled");
      expect(result.diagnostics.some((d) => d.rule === "PLAN-80")).toBe(true);
      expect(result.diagnostics.some((d) => d.rule !== "PLAN-80")).toBe(true);
      expect(result.flows.some((site) => site.verdict === "Refused")).toBe(
        true,
      );
    }
    expect(checkPattern(program).flowAnalysis).toBe("disabled");
    expect(compile(source).flowAnalysis).toBe("disabled");
    const empty = accepted(
      compile(
        source.split("interface Row")[0] +
          "export const App=pattern((s:PatternState<{}>)=>({}));",
        check,
      ),
    );
    expect(empty.flowAnalysis).toBe("enabled");
    expect(empty.flows).toEqual([]);
  });
  it("T-PLAN-19 names the lookup and the write and accepts the same read at a matching destination", async () => {
    const check = await decide();
    const refused = compile(source, check);
    expect(refused.accepted).toBe(false);
    const error = refused.diagnostics[0];
    expect(error.rule).toBe("PLAN-80");
    expect(error.message).toContain("/main.tsx:8:24-8:38");
    expect(error.message).toContain("Branch read /main.tsx:5:36-5:47");
    expect(error.message).toContain("did:key:alice");
    const allowed = accepted(compile(permitted, check));
    expect(allowed.diagnostics).toEqual([]);
    expect(allowed.flows.map((s) => s.verdict)).toEqual(["Allowed"]);
  });
  it("T-PLAN-19 and T-LABEL-28 retain caller checks and only disclose the call path with clearance", async () => {
    const check = await decide();
    const result = accepted(compile(dependent, check));
    const [flow] = result.flows;
    expect(flow.verdict).toBe("DecideAtRuntime");
    for (const caller of ["did:key:alice", "did:key:bob", "did:key:carol"]) {
      expect(check(forViewer(result.plan.policies, caller), flow.pairs))
        .toEqual([caller === "did:key:alice" ? "Allowed" : "Refused"]);
    }
    const debug = decodeDebugFrame(result.debugBytes, result.planHash);
    const site = structuredClone(flow.site!);
    expect(explainRefusal(debug, site, false)).toEqual({ message: "Refused" });
    const explanation = explainRefusal(debug, site, true);
    expect(explanation.write).toEqual(flow.location);
    expect(explanation.reads?.[0].location).toEqual(flow.reads[0].location);
    expect(explanation.reads?.[0].calls.map((c) => c.start.line)).toEqual([
      8,
      6,
    ]);
  });
  it("T-PLAN-20 traces value, destination and control through two helper calls", async () => {
    const check = await decide();
    for (
      const [kind, statement] of [
        ["Value", "state.result=outer(state.rows);"],
        [
          "Destination",
          "const row=state.visible.find(row=>row.value===outer(state.rows));if(row!==undefined)row.value=1;",
        ],
        ["Branch", "if(outer(state.rows)>0)state.result=1;"],
        ["Branch", "if(outer(state.rows)>0)return;state.result=1;"],
        [
          "Branch",
          'if(outer(state.rows)>0)throw new Error("stop");state.result=1;',
        ],
        [
          "Branch",
          "for(const row of state.rows.slice(0,outer(state.rows)))state.result=1;",
        ],
      ]
    ) {
      const text = source.replace("rows.length>0", "rows.length").replace(
        write,
        statement,
      ).replace("result:Default", "visible:Default<Row[],[]>;result:Default");
      const result = compile(text, check);
      expect(result.accepted).toBe(false);
      expect(result.diagnostics[0].message).toContain(
        kind + " read /main.tsx:5:36-5:47 via /main.tsx:8:",
      );
      expect(result.diagnostics[0].message).toContain("via /main.tsx:6:");
      const renamed = compile(
        text.replaceAll("inner", "first").replaceAll("outer", "other"),
        check,
      );
      expect(renamed.diagnostics).toEqual(result.diagnostics);
    }
  });
  it("keeps the runtime check and identifies a refused arm in a notice", async () => {
    const result = accepted(
      compile(
        source.replace(
          write,
          "state.result=state.result===0?state.rows.length:2;",
        ),
        await decide(),
      ),
    );
    expect(result.flows[0].verdict).toBe("Notice");
    expect(result.diagnostics[0].severity).toBe("notice");
  });
  it("T-PLAN-21 agrees with the kernel over generated declarations", async () => {
    const check = await decide();
    for (const src of ["alice", "bob"]) {
      for (const dst of ["alice", "bob"]) {
        const text = dependent.replace("did:key:alice", "did:key:" + src)
          .replace("subject:CurrentPrincipal", 'subject:"did:key:' + dst + '"');
        const result = compile(text, check);
        const deferred = accepted(
          compile(dependent.replace("did:key:alice", "did:key:" + src), check),
        );
        const [actual] = check(
          forViewer(deferred.plan.policies, "did:key:" + dst),
          deferred.flows[0].pairs,
        );
        expect(
          result.accepted
            ? result.flows[0].verdict
            : result.diagnostics[0].rule,
        ).toBe(actual === "Allowed" ? "Allowed" : "PLAN-80");
      }
    }
  });
  it("T-PLAN-21 keeps event checks in both engines for public and private arguments", async () => {
    const text = source.replace(
      "handler<void,State>((_,state)",
      "handler<{value:number},State>(({value},state)",
    ).replace(write, "if(state.rows.length>0)state.result=value;");
    const result = accepted(compile(text, await decide()));
    expect(result.flows[0].verdict).toBe("DecideAtRuntime");
    const { lock } = result;
    const relation = lock.relations.active["entry#App/PerSpace"];
    const list = lock.relations.active["entry#App.rows"];
    const rows = [{
      relation,
      id: 1,
      fields: { [lock.fields[relation].active.result]: 0 },
    }, {
      relation: list,
      id: 1,
      fields: { [lock.fields[list].active.value]: 1 },
    }];
    const handlerRuns = ["alice", "bob"].map((issuer, i) => ({
      issuer,
      handler: lock.handlers.active["entry#write"],
      ingress: i + 1,
      args: [{ 0: 1 }, { relation, id: 1 }],
      secretEvent: i === 1,
    }));
    const request = { plan: result.planBytes.toHex(), rows, handlerRuns };
    const runs = await runNativePlan<
      { fault: string | null; changes: object[] }[]
    >(request);
    expect(await runNativePlan(request, "exec")).toEqual(runs);
    expect(
      await runNativePlan({
        ...request,
        plan: accepted(compile(text)).planBytes.toHex(),
      }),
    ).toEqual(runs);
    expect(runs[0].changes.length).toBe(1);
    // The native fixture serializes RunFault using Rust's Debug format.
    const match =
      /WriteRefused\(InstructionSite \{ function: FunctionId\((\d+)\), block_path: (\[[\d, ]*\]), instruction: (\d+) \}\)/
        .exec(runs[1].fault ?? "");
    if (!match) {
      throw new Error("Expected a native refusal site, got " + runs[1].fault);
    }
    const refusal = {
      function: Number(match[1]),
      blockPath: JSON.parse(match[2]) as number[],
      instruction: Number(match[3]),
    };
    expect(refusal).toEqual(result.flows[0].site);
    const absent = { ...request, rows: rows.slice(0, 1) };
    const skipped = await runNativePlan<
      { fault: string | null; changes: object[] }[]
    >(absent);
    expect(await runNativePlan(absent, "exec")).toEqual(skipped);
    expect(skipped[1].fault).toBeNull();
    expect(skipped[1].changes).toEqual([]);
    expect(explainRefusal(result.debug, refusal, false)).toEqual({
      message: "Refused",
    });
    expect(
      explainRefusal(result.debug, refusal, true).reads?.some((read) =>
        read.kind === "Branch" && read.location.start.line === 8
      ),
    ).toBe(true);
  });
  it("T-PLAN-22 follows the order key when only its field is confidential", async () => {
    const text = source.split("function inner")[0].replace(
      "value:number",
      "value:Secret<number>",
    ).replace("Secret<Default<Row[],[]>>", "Default<Row[],[]>") +
      "export const App=pattern((state:PatternState<State>)=>({result:state.rows.toSorted((a,b)=>a.value-b.value)}));";
    const result = compile(text, await decide());
    expect(result.accepted).toBe(false);
    expect(result.diagnostics[0].message).toContain("User(did:key:alice)");
  });
  it("T-PLAN-22 identifies count, predicate and order observations", async () => {
    const check = await decide();
    for (
      const [kind, query] of [
        ["Value", "state.rows.length"],
        ["Branch", "state.rows.filter(row=>row.value>0)"],
        ["Destination", "state.rows.toSorted((a,b)=>a.value-b.value)"],
      ]
    ) {
      const text = source.split("function inner")[0] +
        "export const App=pattern((state:PatternState<State>)=>({result:" +
        query + "}));";
      const result = compile(text, check);
      expect(result.accepted).toBe(false);
      expect(result.diagnostics[0].rule).toBe("PLAN-80");
      expect(result.diagnostics[0].message).toContain(
        kind + " read /main.tsx:5:",
      );
    }
  });
  for (
    const file of [
      "lunch-poll/main.tsx",
      "topics/main.ts",
      "topics/ui.tsx",
      "fabrichat/main.tsx",
      "home/main.tsx",
    ]
  ) {
    it(
      "T-LABEL-28 preserves the executable and lists runtime checks in " + file,
      async () => {
        const entry = "/survey/" + file;
        const text = await Deno.readTextFile(
          new URL("../../pattern-language" + entry, import.meta.url),
        );
        const before = accepted(compile(text, undefined, entry));
        const after = accepted(compile(text, await decide(), entry));
        const bundle = [...after.children.values(), after];
        expect(await installBundle(bundle)).toBe(bundle.length);
        for (const artifact of [after, ...after.children.values()]) {
          const original = artifact === after
            ? before
            : before.children.get(artifact.path)!;
          expect(artifact.planBytes.toHex()).toBe(original.planBytes.toHex());
          expect(artifact.planHash).toEqual(original.planHash);
          expect(artifact.debugHash).not.toEqual(original.debugHash);
          expect(
            artifact.flows.some((site) => site.verdict === "DecideAtRuntime"),
          ).toBe(true);
          expect(
            artifact.flows.every((site) =>
              site.verdict === "Allowed" || site.verdict === "DecideAtRuntime"
            ),
          ).toBe(true);
          expect(
            artifact.flows.filter((s) => s.kind === "Write").every((s) =>
              s.site && artifact.debug.influences.has(s.site)
            ),
          ).toBe(true);
        }
      },
    );
  }
});
