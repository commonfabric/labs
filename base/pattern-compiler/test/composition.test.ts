import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  type CompiledPattern,
  compilePatternSource,
  decodeExecutablePlan,
  encodeExecutablePlan,
} from "../src/mod.ts";
import { createPatternProgram } from "../src/lower/source.ts";
import { runNativePlan } from "./harness/native.ts";
import { fixtureView, runPlainProbe } from "./harness/plain-module.ts";

function compile(source: string, entry = "/main.tsx") {
  const result = compilePatternSource({ [entry]: source }, entry);
  if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
  return result;
}
function survey(name: string) {
  const entry = "/survey/" + name + "/main.tsx";
  const source = Deno.readTextFileSync(
    new URL("../../pattern-language" + entry, import.meta.url),
  );
  return {
    entry,
    program: createPatternProgram({ [entry]: source }, entry),
    result: compile(source, entry),
  };
}

function scenario(result: CompiledPattern, values: Record<string, unknown>) {
  const { lock, name } = result;
  const bindings: Record<
    number,
    { relation: number; id: number; field: number }
  > = {};
  const rows = [];
  for (const [path, relation] of Object.entries(lock.relations.active)) {
    if (!path.startsWith("entry#" + name + "/")) continue;
    const fields: Record<number, unknown> = {};
    for (const [key, field] of Object.entries(lock.fields[relation].active)) {
      if (key in values) fields[field] = values[key];
      for (const kind of ["input", "state"]) {
        const id = lock.exports.active[kind + ":entry#" + name + "." + key];
        if (id !== undefined) bindings[id] = { relation, id: 1, field };
      }
    }
    rows.push({ relation, id: 1, fields });
  }
  function step(
    handlerName: string,
    issuer: string,
    ingress: number,
    event: object = {},
  ) {
    const handler = lock.handlers.active["entry#" + handlerName];
    const def = result.plan.handlers.get(handler)!;
    const args = [
      event,
      ...[...def.state].sort(([a], [b]) => a - b).map(([, input]) =>
        bindings[input]
      ),
    ];
    return { handler, args, issuer, ingress, bindings };
  }
  return { rows, step };
}

type Run = {
  fault: string | null;
  queries: Record<number, Record<number, unknown>[]>;
  changes: Record<string, unknown>[];
};

async function engines(
  result: CompiledPattern,
  rows: object[],
  handlerRuns: object[],
) {
  const request = { plan: result.planBytes.toHex(), rows, handlerRuns };
  const reference = await runNativePlan<Run[]>(request);
  expect(await runNativePlan(request, "exec")).toEqual(reference);
  return reference;
}

describe("Composition", () => {
  for (
    const [name, children] of [["fabrichat", [
      "FabriChatMessageRow",
      "FabriChatThreadComposer",
    ]], ["home", ["HomeItemShelf", "HomeOverview"]]] as const
  ) {
    it(
      "verifies every " + name +
        " declaration, including the child applications",
      async () => {
        const { result } = survey(name);
        expect([...result.children.keys()].sort()).toEqual(children);
        expect([...new Set(result.links.values())].sort()).toEqual(children);
        for (const artifact of [result, ...result.children.values()]) {
          const plan = decodeExecutablePlan(artifact.planBytes);
          expect(plan.views.get(0)?.template).toBeDefined();
          for (
            const entry of [
              ...plan.interface.queries.values(),
              ...plan.interface.verbs.values(),
            ]
          ) expect(entry.work.firstResultRoundTrips).toBe(1);
          await runNativePlan({ plan: artifact.planBytes.toHex(), runs: [] });
        }
        for (const [id, use] of result.plan.subPlans) {
          expect(use.mode.variant).toBe(name === "home" ? "Once" : "PerRow");
          const child = result.children.get(result.links.get(id)!)!;
          expect(
            use.target.variant === "Reference" &&
              child.plan.interface.provides.has(use.target.interface),
          ).toBe(true);
          if (use.target.variant !== "Reference") {
            throw new Error("Expected an application interface.");
          }
          const contract = child.plan.interface.provides.get(
            use.target.interface,
          )!;
          const required = result.plan.interface.requires.get(
            use.target.interface,
          )!;
          for (const [id, input] of required.inputs) {
            expect(input.ty.ty).toBe(contract.inputs.get(id)?.ty.ty);
          }
          for (const [id, input] of contract.inputs) {
            if (!input.ty.optional) {
              expect(required.inputs.has(id)).toBe(true);
            }
          }
          if (use.mode.variant === "PerRow") {
            expect(result.plan.queries.get(use.mode.query)?.identity.variant)
              .not.toBe("Untraced");
          }
        }
      },
    );
  }
  it("agrees on the FabriChat room outputs for two readers and composer updates", async () => {
    const { result, program, entry } = survey("fabrichat");
    const { rows, step } = scenario(result, {
      title: "Room",
      kind: 0,
      windowCount: 2,
      showComposer: false,
      draft: "",
    });
    const relation = result.lock.relations.active["entry#FabriChat.messages"];
    const fields = result.lock.fields[relation].active;
    const messages = [1, 2, 3].map((sentAt) => ({
      sentAt,
      body: { kind: "text", text: "message " + sentAt },
      reactions: [],
    }));
    for (const { sentAt, body } of messages) {
      rows.push({
        relation,
        id: sentAt,
        fields: {
          [fields.sentAt]: sentAt,
          [fields.body]: { tag: 3, payload: { 0: body.kind, 1: body.text } },
          [fields.reactions]: [],
        },
      });
    }
    const runs = await engines(
      result,
      rows,
      ["alice", "bob"].map((issuer, i) =>
        step("toggleComposer", issuer, i + 1)
      ),
    );
    for (const [i, run] of runs.entries()) {
      expect(run.fault).toBeNull();
      expect(run.changes[0].value).toBe(i === 0);
      const expected = runPlainProbe(program, entry, {
        name: "FabriChat",
        inputs: () => ({
          args: [{
            title: "Room",
            kind: "direct",
            messages,
            titles: [],
            windowCount: 2,
            showComposer: i === 0,
            draft: "",
          }, { viewer: i ? "bob" : "alice" }],
        }),
        observe: ({ FabriChat }, ...args) => {
          if (typeof FabriChat !== "function") throw new Error();
          const { window, thread, ownersMayObliterate } = FabriChat(...args);
          return {
            window: window.map((message: { sentAt: number }) => ({
              relation,
              id: message.sentAt,
            })),
            thread,
            ownersMayObliterate,
          };
        },
      });
      const answers = Object.fromEntries(
        [...result.plan.interface.queries.values()].map((
          { name, query },
        ) => [name.current, run.queries[query]]),
      );
      const id = result.lock.exports
        .active["output:entry#FabriChat.ownersMayObliterate"];
      expect({
        ...answers,
        ownersMayObliterate:
          run.queries[result.plan.views.get(id)!.query][0][0],
      }).toEqual(expected);
    }
  });
  it("selects Home's unavailable and owner views and protects the owner's actions", async () => {
    const { result, program, entry } = survey("home");
    const { rows, step } = scenario(result, {
      owner: "alice",
      tab: 1,
      defaultAppUrl: "private",
    });
    const viewers = ["alice", "bob"];
    const runs = await engines(
      result,
      rows,
      viewers.map((viewer, i) => step("selectTab", viewer, i + 1, { 0: 1 })),
    );
    for (const [i, viewer] of viewers.entries()) {
      const expected = runPlainProbe(program, entry, {
        name: "Home",
        inputs: () => ({
          args: [{
            owner: "alice",
            favorites: [],
            managed: [],
            shared: [],
            tab: "overview",
            defaultAppUrl: "private",
          }, { viewer }],
        }),
        observe: ({ Home }, ...args) => {
          if (typeof Home !== "function") throw new Error();
          const output = Home(...args);
          return {
            available: !!output.actions,
            url: output.defaultAppUrl ?? null,
          };
        },
      });
      const run = runs[i];
      const view = result.plan.views.get(0)!;
      const id = result.lock.exports.active["output:entry#Home.defaultAppUrl"];
      expect({
        available: run.queries[view.query][0][0],
        url: run.queries[result.plan.views.get(id)!.query][0][0] ?? null,
      }).toEqual(expected);
      expect(run.fault === null).toBe(viewer === "alice");
    }
  });
  it("writes through a supplied shelf setting and omits the toggle for an absent setting", async () => {
    const { program, entry, result } = survey("home");
    const shelf = result.children.get("HomeItemShelf")!;
    const [handler] = shelf.plan.handlers.keys();
    const relation =
      shelf.lock.relations.active["entry#HomeItemShelf.showSummaries/target"];
    // The native fixture hosts both sides of the binding in one world.
    // Supply the external writable's row without changing the handler.
    const ref = shelf.plan
      .types[
        shelf.plan.inputs.get(
          shelf.lock.exports
            .active["input:entry#HomeItemShelf.showSummaries"],
        )!.ty
      ];
    if (ref.variant !== "Reference" || ref.kind.variant !== "Writable") {
      throw new Error();
    }
    const { field, rowType } = ref.kind;
    const row = shelf.plan.types[rowType];
    if (row.variant !== "Row") throw new Error();
    const relations = new Map(shelf.plan.relations);
    const base = relations.get(
      shelf.lock.relations.active["entry#HomeItemShelf/PerSpace"],
    )!;
    relations.set(relation, {
      ...base,
      rowType,
      fields: new Map([[field, {
        ty: row.fields.get(field)!,
        default: undefined,
        storage: { variant: "Packed" },
        nestedPath: undefined,
        floor: undefined,
        writeCeiling: undefined,
      }]]),
    });
    const planBytes = encodeExecutablePlan({ ...shelf.plan, relations }).bytes;
    const runs = await engines({ ...shelf, planBytes }, [{
      relation,
      id: 1,
      fields: { [field]: false },
    }], [{ handler, ingress: 1, args: [{}, { relation, id: 1 }] }]);
    expect(runs[0].changes[0]).toMatchObject({ relation, field, value: true });
    expect(
      [...shelf.plan.handlers.values()][0].effects.writesThroughParameters.size,
    ).toBe(1);
    for (const present of [true, false]) {
      let value = false;
      const view = runPlainProbe(program, entry, {
        name: shelf.name,
        inputs: () => ({
          args: [{
            title: "Inbox",
            items: [],
            showSummaries: present
              ? { get: () => value, set: (v: boolean) => value = v }
              : undefined,
          }],
        }),
        observe: ({ HomeItemShelf }, ...args) => {
          if (typeof HomeItemShelf !== "function") throw new Error();
          const view = fixtureView(HomeItemShelf(...args)) as {
            props: { children: { props: { onClick: () => void } }[] };
          };
          const button = view.props.children[1];
          if (button) button.props.onClick();
          return !!button;
        },
      });
      expect(view).toBe(present);
      expect(value).toBe(present);
    }
  });
  it("binds a parent's writable field and presence bit to its child", async () => {
    const result = compile(
      `import {pattern,handler,UI,type Writable,type PatternState} from "@commonfabric/pattern-language";
const toggle=handler<void,{setting:Writable<boolean>}>((_,{setting})=>setting.set(!setting.get()));
export const Child=pattern(({setting}:PatternState<{setting?:Writable<boolean>}>)=>({[UI]:<div>{setting!==undefined&&<button type="button" onClick={toggle({setting})}>Go</button>}</div>}));
export const Parent=pattern((s:PatternState<{setting:Writable<boolean>}>)=>({[UI]:<Child setting={s.setting}/>}));`,
    );
    expect(result.name).toBe("Parent");
    const child = result.children.get("Child")!;
    const [contract] = child.plan.interface.provides.values();
    expect(
      [...contract.inputs.values()].map((field) => field.name.current).sort(),
    ).toEqual(["setting", "setting.present"]);
    for (const artifact of [result, child]) {
      await runNativePlan({ plan: artifact.planBytes.toHex(), runs: [] });
    }
  });
  it("separates binding a pattern from instance creation", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
type Kind=PatternRef<{text:string},{title:string}>;interface State{kind:Kind}
const create=handler<void,State>((_,state)=>{const x=state.kind.bind({text:"a"});x({});});
export const App=pattern((state:PatternState<State>)=>({create:create(state)}));`,
    );
    const { plan } = result;
    expect(
      plan.functions.flatMap((fn) =>
        fn.body.instructions.map((i) => i.operation.variant)
      ),
    ).toEqual(expect.arrayContaining(["PatternBind", "InstanceCreateRef"]));
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
  it("exports a parameterized query", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
interface Item{label:string};export const App=pattern((state:PatternState<{items:Item[]}>)=>({filtered:(needle:string)=>state.items.filter(row=>row.label===needle)}))`,
    );
    const { plan } = result;
    expect([...plan.interface.queries.values()][0].parameters[0].source.variant)
      .toBe("Caller");
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
  it("supplies the argument to an input query", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
export const App=pattern((state:PatternState<{items:(a:string)=>string[]}>)=>({names:state.items("a")}))`,
    );
    const { plan } = result;
    expect([...plan.queries.values()][0].nodes[0].operator.variant).toBe(
      "Input",
    );
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
  it("applies a stored pattern per owner", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
interface Row{kind:PatternRef<{text:string},{title:string}>;text:string}; export const App=pattern((state:PatternState<{rows:Row[]}>)=>({[UI]:<div>{state.rows.map(row=><row.kind text={row.text}/>)}</div>}))`,
    );
    const { plan } = result;
    expect(
      [...plan.queries.values()].some((q) =>
        q.nodes.some((n) => n.operator.variant === "PerRowRef")
      ),
    ).toBe(true);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
  it("guards integrity with a declared policy", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
type Evidence={type:"https://commonfabric.org/cfc/atom/Service";subject:"did:web:a.com"}; export const App=pattern((state:PatternState<{x:string}>)=>({ok:hasIntegrity<readonly [Evidence]>(state.x)}))`,
    );
    const { plan } = result;
    expect([...plan.queries.values()].some((q) => q.guards.length)).toBe(true);
    expect(
      plan.functions.some((fn) =>
        fn.body.instructions.some((i) => i.operation.variant === "LabelMeets")
      ),
    ).toBe(true);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
  it("links a named reference by hash", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
export const Child=pattern((state:PatternState<{title:string}>)=>({title:state.title}));export const App=pattern((state:PatternState<{}>)=>({kind:Child}))`,
    );
    const { plan } = result;
    expect(plan.subPlans.get(0)?.target).toEqual({
      variant: "Plan",
      hash: result.children.get("Child")!.planHash,
    });
    expect(
      plan.functions.some((fn) =>
        fn.body.instructions.some((i) => i.operation.variant === "PatternRef")
      ),
    ).toBe(true);
    await runNativePlan({
      plan: result.children.get("Child")!.planBytes.toHex(),
      runs: [],
    });
  });
  it("declares the member collection interface", async () => {
    const result = compile(
      `import {pattern,handler,UI,hasIntegrity,type PatternRef,type PatternState,type Members,type Default} from "@commonfabric/pattern-language";
interface Fields{title:string};export const App=pattern((state:PatternState<{members:Members<Fields>}>)=>({listing:state.members}))`,
    );
    const { plan } = result;
    expect(plan.interface.requires.size).toBeGreaterThan(0);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
});
