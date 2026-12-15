import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import {
  type CompiledPattern,
  compilePatternSource,
  decodeExecutablePlan,
  encodeExecutablePlan,
} from "../src/mod.ts";
import { createPatternProgram } from "../src/lower/source.ts";
import { installBundle, runNativePlan } from "./harness/native.ts";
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
  // Both execution fixtures take one plan. Verify all imports first, then
  // isolate the handler and query tables from the child mount templates.
  let bytes = result.planBytes;
  if (result.children.size) {
    await installBundle([...result.children.values(), result]);
    bytes = encodeExecutablePlan({
      ...result.plan,
      handlers: new Map([...result.plan.handlers].map(([id, handler]) => [
        id,
        { ...handler, bound: false },
      ])),
      templates: new Map(),
      subPlans: new Map(),
      views: new Map(
        [...result.plan.views].map((
          [id, v],
        ) => [id, { ...v, template: undefined }]),
      ),
    }).bytes;
  }
  const request = { plan: bytes.toHex(), rows, handlerRuns };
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
        const paths = children.map((n) => "entry#" + n);
        expect([...result.children.keys()].sort()).toEqual(paths);
        const bundle = [...result.children.values(), result];
        expect(new Set(bundle.map((p) => p.plan.header.lineage.toHex())).size)
          .toBe(3);
        expect(await installBundle(bundle)).toBe(3);
        expect([...new Set(result.links.values())].sort()).toEqual(paths);
        for (const artifact of [result, ...result.children.values()]) {
          const plan = decodeExecutablePlan(artifact.planBytes);
          expect(plan.views.get(0)?.template).toBeDefined();
          for (
            const entry of [
              ...plan.interface.queries.values(),
              ...plan.interface.verbs.values(),
            ]
          ) expect(entry.work.firstResultRoundTrips).toBe(1);
          if (artifact !== result) {
            await runNativePlan({ plan: artifact.planBytes.toHex(), runs: [] });
          }
        }
        for (const [id, use] of result.plan.subPlans) {
          expect(use.mode.variant).toBe(name === "home" ? "Once" : "PerRow");
          const child = result.children.get(result.links.get(id)!)!;
          expect(use.target).toEqual({ variant: "Plan", hash: child.planHash });
          const [[contractId, contract]] = child.plan.interface.provides;
          const required = result.plan.interface.requires.get(contractId)!;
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
            actions: output.actions ? Object.keys(output.actions).sort() : null,
            available: !!output.actions,
            url: output.defaultAppUrl ?? null,
          };
        },
      });
      const run = runs[i];
      const view = result.plan.views.get(0)!;
      const id = result.lock.exports.active["output:entry#Home.defaultAppUrl"];
      const actions = result.lock.exports.active["output:entry#Home.actions"];
      const handles = run.queries[result.plan.views.get(actions)!.query][0][0];
      expect(result.plan.interface.outputs.size).toBe(2);
      expect(result.plan.interface.verbs.size).toBe(9);
      expect({
        actions: handles
          ? Object.entries(handles).map(([key, value]) => {
            expect(value).toBe(key);
            const verb = result.plan.interface.verbs.get(Number(key))!;
            const name = verb.name.current.replace(/^actions\./, "");
            expect(verb.handler).toBe(
              result.lock.handlers.active["entry#" + name],
            );
            return name;
          }).sort()
          : null,
        available: run.queries[view.query][0][0],
        url: run.queries[result.plan.views.get(id)!.query][0][0] ?? null,
      }).toEqual(expected);
      expect(run.fault === null).toBe(viewer === "alice");
    }
  });
  it("writes through a supplied shelf setting and omits the toggle for an absent setting", async () => {
    const { program, entry, result } = survey("home");
    const shelf = result.children.get("entry#HomeItemShelf")!;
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
    const child = result.children.get("entry#Child")!;
    const [contract] = child.plan.interface.provides.values();
    expect(
      [...contract.inputs.values()].map((field) => field.name.current).sort(),
    ).toEqual(["setting", "setting.present"]);
    expect(await installBundle([child, result])).toBe(2);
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
  it("retains the original field IDs on a partially bound reference", async () => {
    const result = compile(
      `import {pattern,handler,type PatternRef,type PatternState} from "@commonfabric/pattern-language";
interface State{kind:PatternRef<{text:string,value:string},{title:string}>}
const create=handler<void,State>((_,state)=>{const x=state.kind.bind({text:"a"});x({value:"b"});});
export const App=pattern((state:PatternState<State>)=>({create:create(state)}));`,
    );
    const { plan } = result;
    const target = plan.subPlans.get(0)!.target;
    if (target.variant !== "Reference") throw new Error("Expected a reference");
    const remaining = plan.interface.requires.get(target.interface)!;
    expect([...remaining.inputs].map(([id, input]) => [id, input.name.current]))
      .toEqual([[1, "value"]]);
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
    const item = [...plan.templates.values()].find(
      (t) => t.root.variant === "Application",
    )!;
    expect(plan.subPlans.get(0)!.mode).toEqual({
      variant: "PerRow",
      query: plan.views.get(item.view)!.query,
    });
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
      hash: result.children.get("entry#Child")!.planHash,
    });
    expect(
      plan.functions.some((fn) =>
        fn.body.instructions.some((i) => i.operation.variant === "PatternRef")
      ),
    ).toBe(true);
    await runNativePlan({
      plan: result.children.get("entry#Child")!.planBytes.toHex(),
      runs: [],
    });
  });
  it("merges the entire early return with the final record", async () => {
    const source =
      `import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
      interface State {expanded:Default<boolean,false>}
      const set=handler<{expanded:boolean},State>((e,s)=>{s.expanded=e.expanded;});
      export const App=pattern((s:PatternState<State>)=>{
        const details=s.expanded?{caption:"hello"}:undefined;
        const change=set(s);
        if(details===undefined)return {[UI]:<p>closed</p>,details,status:"closed",change,closed:true};
        return {[UI]:<p>open</p>,details,status:"open",change};
      });`;
    const result = compile(source);
    const program = createPatternProgram({ "/main.tsx": source }, "/main.tsx");
    const { rows, step } = scenario(result, { expanded: false });
    const runs = await engines(
      result,
      rows,
      [true, false].map((expanded, i) =>
        step("set", "owner", i + 1, { 0: expanded })
      ),
    );
    for (const [i, run] of runs.entries()) {
      expect(run.fault).toBeNull();
      const expected = runPlainProbe(program, "/main.tsx", {
        name: "App",
        inputs: () => ({ args: [{ expanded: i === 0 }] }),
        observe: ({ App }, ...args) => {
          if (typeof App !== "function") throw new Error();
          const out = App(...args);
          return {
            status: out.status,
            closed: out.closed ?? null,
            details: out.details?.caption ?? null,
          };
        },
      });
      expect(
        Object.fromEntries(
          [...result.plan.interface.outputs].map(([id, { name }]) => {
            const v = run.queries[result.plan.views.get(id)!.query][0][0];
            return [
              name.current,
              v && typeof v === "object" ? Object.values(v)[0] : v ?? null,
            ];
          }),
        ),
      ).toEqual(expected);
      expect(result.plan.interface.verbs.size).toBe(1);
    }
  });
  it("requires a member's event and query signatures beside its data", async () => {
    const result = compile(
      `import {pattern,type PatternState,type Members,type Verb as Save} from "@commonfabric/pattern-language";
      interface Fields {title:string;save:Save<{s:string}>; search:(s:string)=>string[]}
      export const App=pattern((s:PatternState<{members:Members<Fields>}>)=>({listing:s.members}));`,
    );
    const { plan } = result;
    const [contract] = plan.interface.requires.values();
    expect(contract.outputs.size).toBe(1);
    const [save] = contract.verbs.values();
    expect(save.name.current).toBe("save");
    const row = plan.types[save.argumentRowType];
    if (row.variant !== "Row") throw new Error();
    expect([...row.fields.values()].map((f) => plan.types[f.ty].variant))
      .toEqual(["String"]);
    expect(plan.types[save.result].variant).toBe("Unit");
    const [query] = contract.queries.values();
    expect(query.name.current).toBe("search");
    expect(plan.types[query.parameters[0].ty].variant).toBe("String");
    expect(plan.types[query.rowType].variant).toBe("String");
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });
  it("rejects a title-only provider at a Members contract that requires save", async () => {
    for (const withSave of [true, false]) {
      const result = compile(
        `import {pattern,handler,type PatternState,type Members,type Verb} from "@commonfabric/pattern-language";
        interface Fields {title:string;save:Verb<{s:string}>}
        const save=handler<{s:string},{}>(()=>{});
        export const Card=pattern((s:PatternState<{}>)=>({title:"test"${
          withSave ? ",save:save(s)" : ""
        }}));
        export const App=pattern((s:PatternState<{members:Members<Fields>}>)=>({listing:s.members,kind:Card}));`,
      );
      const child = result.children.get("entry#Card")!;
      const [[contract, provided]] = child.plan.interface.provides;
      const required = [...result.plan.interface.requires].find(([id]) =>
        id !== contract
      )![1];
      // Install under the consumer's member slots. The verifier compares
      // signatures across separate type tables at the PatternRef instruction.
      const provider = encodeExecutablePlan({
        ...child.plan,
        interface: {
          ...child.plan.interface,
          provides: new Map([[contract, {
            ...provided,
            outputs: new Map([[0, [...provided.outputs.values()][0]]]),
            verbs: new Map([...provided.verbs.values()].map((v, i) => [i, v])),
          }]]),
        },
      });
      const [[id, sub]] = result.plan.subPlans;
      const consumer = encodeExecutablePlan({
        ...result.plan,
        subPlans: new Map([[id, {
          ...sub,
          target: { variant: "Plan", hash: provider.planHash },
        }]]),
        interface: {
          ...result.plan.interface,
          requires: new Map([...result.plan.interface.requires, [
            contract,
            required,
          ]]),
        },
      });
      const installed = installBundle(
        [provider, consumer].map(({ bytes, planHash }) => ({
          planHash,
          planBytes: bytes,
        })),
      );
      if (withSave) expect(await installed).toBe(2);
      else await expect(installed).rejects.toThrow("UnknownVerb");
    }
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
