/** Checks compiler-emitted handler bytes against the native reference interpreter. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type CompiledPattern,
  compilePatternSource,
  decodeDebugFrame,
  decodeExecutablePlan,
  deriveSiteId,
  encodeExecutablePlan,
  evaluatePlainSource,
  serializePlanLock,
} from "../src/mod.ts";
import type { Block, Operation } from "../src/plan/schema.ts";
import { runNativePlan } from "./harness/native.ts";

const entry = "app.tsx";
const imports = `
  import {
    handler, pattern, UI, type Default, type PatternState, type PerSpace,
    type Principal, type WriteAuthorizedBy,
  } from "@commonfabric/pattern-language";
`;

const helpers = `
  function increment(state: PatternState<Pick<State, "count">>): void {
    function apply(): void { state.count += 1; }
    apply();
  }
`;

const create =
  `({ name, at }: Event, state: PatternState<State>, { issuer, time, utcDay }: HandlerContext) => {
  increment(state);
  state.note = undefined;
  state.things.push({name, author: issuer, at: time, day: utcDay});
  if (at < 0) throw new Error("invalid event");
}`;

const declaration = `
  interface Item { name: string; author: Principal; at: number; day: number }
  interface State {
    things: PerSpace<Default<Item[], []>>;
    count: Default<number, 0>;
    note?: string;
  }
  interface Event { name: string; at: number }
`;

const main = `
  const add = handler<Event, State>(${create.replace(": HandlerContext", "")});
  const bump = handler<void, Pick<State, "count">>((_, state) => { increment(state); });
  export const App = pattern((state: PatternState<State>) => {
    const addHere = add(state);
    return {
      count: state.count, things: state.things, add: addHere,
      [UI]: <section><h1>{state.count}</h1><button onClick={bump(state)}>Bump</button>
        <ul>{state.things.map((row) => <li>{row.name}</li>)}</ul></section>,
    };
  });
`;

const source = imports + declaration + helpers + main;

function compile(text = source, path = entry): CompiledPattern {
  const result = compilePatternSource({ [path]: text }, path);
  if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
  return result;
}

function ops(block: Block): Operation[] {
  return block.instructions.flatMap(({ operation }) => {
    if (operation.variant === "If") {
      return [operation, ...ops(operation.yes.body), ...ops(operation.no.body)];
    }
    if (operation.variant === "Block") {
      return [operation, ...ops(operation.arm.body)];
    }
    if (operation.variant === "Loop") {
      return [operation, ...ops(operation.body)];
    }
    return [operation];
  });
}

function handlerFor(result: CompiledPattern, name: string) {
  const entry = [...result.plan.interface.verbs.values()].find((
    { name: verb },
  ) => verb.current === name);
  if (!entry) throw new Error(`Missing handler ${name}`);
  return {
    id: entry.handler,
    definition: result.plan.handlers.get(entry.handler)!,
  };
}

interface NativeRun {
  readonly fault: string | null;
  readonly public: boolean;
  readonly visible: string;
  readonly rows: readonly {
    id: string;
    relation: number;
    fields: Record<string, unknown>;
  }[];
  readonly queries: Record<number, { id: number; relation: number }[]>;
  readonly changes: readonly Record<string, unknown>[];
}

describe("lowerHandlers", () => {
  it("distinguishes the authenticated signing key from the issuer", async () => {
    const result = compile(
      source.replace("{ issuer, time", "{ sessionKey, time")
        .replace("author: issuer", "author: sessionKey"),
    );
    const { definition } = handlerFor(result, "add");
    expect([...definition.effects.context].map(({ variant }) => variant).sort())
      .toEqual(["SessionKey", "Time"]);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("lowers row find and includes to membership probes in queries and handlers", async () => {
    const result = compile(
      imports + `
      interface Item { title: string }
      interface State { items: PerSpace<Default<Item[], []>>; selected: Item; found: Default<boolean,false> }
      const check = handler<{target:Item},State>(({target},state)=>{
        state.found = state.items.includes(target);
      });
      export const App = pattern((state:PatternState<State>)=>({
        found:state.items.includes(state.selected),
        chosen:state.items.find(item=>item===state.selected),
        check:check(state),
      }));
    `,
    );
    const operations = result.plan.functions.flatMap((fn) => ops(fn.body));
    expect(operations.filter((op) => op.variant === "RowResolve")).toHaveLength(
      3,
    );
    expect(operations.some((op) => op.variant === "RowScan")).toBe(false);
    for (const query of result.plan.queries.values()) {
      expect(query.nodes.some((node) => node.operator.variant === "Scan")).toBe(
        false,
      );
    }
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("indexes 4,000 local map and set entries and updates a returned alias", async () => {
    const result = compile(
      imports + `
      interface State { count: Default<number,0> }
      function accumulate(values:number[]):number[]{
        const items:number[] = [];
        for (const value of values) items.push(value);
        return items;
      }
      const count = handler<{values:number[]},State>(({values},state)=>{
        const items = accumulate(values);
        items.push(4001);
        const table = new Map<number,number>();
        for(const item of items) table.set(item,item);
        const distinct = new Set<number>(values);
        table.set(1,7);
        if(distinct.has(4000) && !distinct.has(4001)) {
          state.count = (table.get(1) ?? 0) + (table.get(4001) ?? 0);
        }
      });
      export const App = pattern((state: PatternState<State>)=>({count:count(state)}));
    `,
    );
    const relation = result.lock.relations.active["entry#App/PerSpace"];
    const field = result.lock.fields[relation].active.count;
    const ref = { relation, id: 1 };
    const values = Array.from({ length: 4000 }, (_, i) => i + 1);
    for (const engine of ["exec", "reference"] as const) {
      const [run] = await runNativePlan<NativeRun[]>({
        plan: result.planBytes.toHex(),
        rows: [{ ...ref, fields: { [field]: 0 } }],
        handlerRuns: [{
          handler: handlerFor(result, "count").id,
          ingress: 1,
          args: [{ 0: values }, { ...ref, field }],
        }],
      }, engine);
      expect(run.fault).toBeNull();
      expect(run.changes.map((change) => change.value)).toEqual([4008]);
    }
  });

  it("confirms server time even when the only write is session scoped", async () => {
    const result = compile(
      imports.replace("type PerSpace", "type PerSession") + `
      interface State { stamp: PerSession<Default<number,0>> }
      const stamp = handler<void,State>((_,state,{time})=>{state.stamp = time;});
      export const App = pattern((state:PatternState<State>)=>({
        stamp:stamp(state),
        [UI]: <button onClick={stamp(state)}>{state.stamp}</button>
      }));
    `,
    );
    const root =
      result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
    if (root.variant !== "Element") throw new Error("Expected button");
    expect(root.events.get("click")!.prediction.variant).toBe("ConfirmedOnly");
    expect(result.diagnostics.some((d) => d.message.includes("server time")))
      .toBe(true);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  for (const expression of ["ctx.random()", "state.saved + 0"]) {
    it(`keeps a session write using ${expression} off the local route`, () => {
      const result = compile(
        imports.replace("type PerSpace", "type PerSession, type PerSpace") + `
        interface State { stamp: PerSession<Default<number,0>>; saved: PerSpace<Default<number,1>> }
        const stamp = handler<void,State>((_,state,ctx)=>{state.stamp = ${expression};});
        export const App = pattern((state:PatternState<State>)=>({
          stamp:stamp(state),
          [UI]: <button onClick={stamp(state)}>{state.stamp}</button>
        }));
      `,
      );
      const root =
        result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
      if (root.variant !== "Element") throw new Error("Expected button");
      expect(root.events.get("click")!.prediction.variant).not.toBe(
        "SessionLocal",
      );
    });
  }

  it("checks nested event integrity and refuses unsupported trusted contracts", () => {
    const app = (event: string) =>
      imports.replace(
        "type PerSpace",
        "type PerSession, type RequiresIntegrity, type CurrentPrincipal, type TrustedActionUiContract",
      ) + `
      interface State { draft: PerSession<Default<number,0>> }
      const set = handler<${event},State>((_,s)=>{s.draft=1;});
      export const App = pattern((s:PatternState<State>)=>({
        set:set(s), [UI]:<button onClick={set(s)}>Set</button>
      }));
    `;
    const result = compile(app(
      '{r:{n:RequiresIntegrity<number, readonly [{kind:"authored-by";subject:CurrentPrincipal}]>}}',
    ));
    const root =
      result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
    if (root.variant !== "Element") throw new Error("Expected button");
    expect(root.events.get("click")!.prediction.variant).toBe("ConfirmedOnly");
    expect(() =>
      compile(app('TrustedActionUiContract<{n:number},"Save","Surface">'))
    )
      .toThrow("uiContract");
  });

  for (const first of [true, false]) {
    it(`predicts only the owning selector when the button comes ${first ? "before" : "after"} its region`, async () => {
      const button = "<button onClick={increment(state)}>Increment</button>";
      const result = compile(
        imports + `
        interface State { count: Default<number,0>; other: Default<number,1> }
        const increment = handler<void,State>((_,state)=>{state.count += 1;});
        export const App = pattern((state: PatternState<State>)=>({
          increment:increment(state),
          [UI]: <section>{state.other}${first ? button : ""}
            {state.other > 0 && <span>{state.count}{state.count + 1}{state.count + 2}</span>}
            ${first ? "" : button}</section>
        }));
      `,
      );
      const root =
        result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
      if (root.variant !== "Element") throw new Error("Expected section");
      const [event] = root.children.flatMap((child) =>
        child.variant === "Element" ? [...child.events.values()] : []
      );
      expect(event.prediction).toEqual({
        variant: "Predict",
        holes: new Set([1]),
      });
      await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
    });
  }

  it("routes exported session writes locally and tracks session reads of a private durable click", async () => {
    const result = compile(
      imports.replace("type PerSpace", "type PerSession") + `
      interface State { draft: PerSession<Default<number,0>>; count: Default<number,0> }
      const next = handler<void,State>((_,state)=>{state.draft += 1;});
      const save = handler<void,State>((_,state)=>{state.count = state.draft;});
      export const App = pattern((state: PatternState<State>)=>({
        next:next(state),
        [UI]:<section><button onClick={next(state)}>Next</button>
          <button onClick={save(state)}>Save</button><span>{state.count + 1}</span><span>{state.draft}</span></section>
      }));
    `,
    );
    const root =
      result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
    if (root.variant !== "Element") throw new Error("Expected section");
    const [next, save] = root.children.flatMap((child) =>
      child.variant === "Element" ? [...child.events.values()] : []
    );
    expect(next.prediction.variant).toBe("SessionLocal");
    expect(next.target).toEqual({
      variant: "Handler",
      handler: handlerFor(result, "next").id,
    });
    const relation = result.lock.relations.active["entry#App/PerSession"];
    const field = result.lock.fields[relation].active.draft;
    for (const binding of [next, save]) {
      expect(binding.sessionReads).toEqual(new Set([{ relation, field }]));
    }
    const id = result.lock.handlers.active["entry#save"];
    expect(save.target).toEqual({ variant: "Handler", handler: id });
    expect(result.plan.handlers.get(id)!.bound).toBe(true);
    expect(result.plan.handlers.get(id)!.exportedVerb).toBeUndefined();
    expect(handlerFor(result, "next").definition.bound).toBe(true);
    expect(save.prediction).toEqual({
      variant: "Predict",
      holes: new Set([0]),
    });
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("verifies the public compiler’s plans and keyed JSX with the real Rust verifier", async () => {
    const result = compile();
    expect(encodeExecutablePlan(decodeExecutablePlan(result.planBytes)).bytes)
      .toEqual(result.planBytes);
    expect(decodeDebugFrame(result.debugBytes, result.planHash)).toEqual(
      result.debug,
    );
    expect(result.plan.handlers.size).toBe(2);
    expect(result.plan.templates.size).toBe(2);
    const root =
      result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
    expect(root.variant).toBe("Element");
    if (root.variant !== "Element") {
      throw new Error("Expected the entry element");
    }
    const [, button, list] = root.children.filter(({ variant }) =>
      variant === "Element"
    );
    if (button.variant !== "Element" || list.variant !== "Element") {
      throw new Error("Expected controls and list");
    }
    const click = button.events.get("click")!;
    const bump = result.lock.handlers.active["entry#bump"];
    expect(click.target).toEqual({ variant: "Handler", handler: bump });
    expect(result.plan.handlers.get(bump)!.bound).toBe(true);
    expect(result.plan.handlers.get(bump)!.exportedVerb).toBeUndefined();
    expect(handlerFor(result, "add").definition.bound).toBe(false);
    expect(click.prediction).toEqual({
      variant: "Predict",
      holes: new Set([0]),
    });
    expect(list.children[0].variant).toBe("List");
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("reconciles allocation IDs across formatting and rejects a frozen-lock change", () => {
    const first = compile();
    const formatted = source.replace(
      "push({name, author: issuer, at: time, day: utcDay})",
      "push( { name,  author: issuer, at: time, day: utcDay } )",
    );
    const second = compilePatternSource({ [entry]: formatted }, entry, {
      lock: first.lock,
    });
    expect(second.accepted).toBe(true);
    if (!second.accepted) throw new Error(JSON.stringify(second.diagnostics));
    expect(second.planBytes).toEqual(first.planBytes);
    expect(serializePlanLock(second.lock)).toBe(serializePlanLock(first.lock));
    const sites = Object.keys(first.lock.derivedSites.active).filter((key) =>
      key.includes("/row-create:")
    );
    expect(sites.length).toBe(1);
    const { definition } = handlerFor(first, "add");
    const allocation = ops(first.plan.functions[definition.function].body).find(
      (op) => op.variant === "RowCreate",
    );
    expect(allocation?.site).toEqual(deriveSiteId(first.lock, sites[0]));
    const edited = source.replace(
      "state.things.push",
      'state.things.push({name: "new", author: issuer, at: time, day: utcDay}); state.things.push',
    );
    const changed = compilePatternSource({ [entry]: edited }, entry, {
      lock: first.lock,
    });
    expect(changed.accepted).toBe(false);
    expect(changed.diagnostics.some(({ rule }) => rule === "PLAN-11")).toBe(
      true,
    );
    const updated = compilePatternSource({ [entry]: edited }, entry, {
      lock: first.lock,
      updateLock: true,
    });
    expect(updated.accepted).toBe(true);
    if (!updated.accepted) throw new Error(JSON.stringify(updated.diagnostics));
    expect(deriveSiteId(updated.lock, sites[0])).toEqual(
      deriveSiteId(first.lock, sites[0]),
    );
  });

  it("traces nested helper writes, uses trusted event context, and atomically stages faults", async () => {
    const result = compile();
    const { id, definition } = handlerFor(result, "add");
    const lock = result.lock;
    const relations = Object.entries(lock.relations.active);
    const [itemsPath, items] = relations.find(([path]) =>
      path.endsWith(".things")
    )!;
    const [singletonPath, singleton] = relations.find(([path]) =>
      path.endsWith("/PerSpace")
    )!;
    const fields = lock.fields[items].active;
    const state = lock.fields[singleton].active;
    const argument = { 0: 123, 1: "Noodles" };
    const stateRef = { relation: singleton, id: 1 };
    const args = [
      argument,
      ...[...definition.state].sort(([a], [b]) => a - b).map(() => stateRef),
    ];
    expect(itemsPath).toContain("#App");
    expect(singletonPath).toContain("#App");
    expect([...definition.effects.context].map(({ variant }) => variant).sort())
      .toEqual(["Principal", "Time"]);
    expect(
      [...definition.effects.writesThroughParameters.values()].flatMap((
        value,
      ) => [...value]).sort(),
    ).toEqual(
      [state.count, state.note].sort(),
    );
    const rejected = {
      handler: id,
      args: [{ ...argument, 0: -1 }, ...args.slice(1)],
      ingress: 1,
    };
    const event = {
      handler: id,
      args,
      issuer: "alice",
      time: 86_405,
      ingress: 2,
    };
    const native = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      rows: [{
        ...stateRef,
        fields: { [state.count]: 0, [state.note]: "draft" },
      }],
      handlerRuns: [rejected, { ...event, apply: false }, event, {
        ...event,
        ingress: 3,
      }],
    });
    const plainState = { count: 0, note: "draft", things: [] };
    const oracle =
      `(event, state, ctx) => { ${helpers} return (${create})(event, state, ctx); }`;
    expect(() =>
      evaluatePlainSource([
        { name: "Noodles", at: -1 },
        structuredClone(plainState),
        {},
      ], oracle)
    )
      .toThrow("invalid event");
    expect(native[0].fault).toContain("invalid event");
    expect(native[0].changes).toEqual([]);
    expect(native[0].rows[0].fields[state.note]).toBe("draft");
    for (const run of native.slice(1)) expect(run.fault).toBe(null);
    expect(native[1].changes).toEqual(native[2].changes);
    expect(native[2].changes.find((change) => "create" in change)).not.toEqual(
      native[3].changes.find((change) => "create" in change),
    );

    for (const run of native.slice(2)) {
      evaluatePlainSource([{ name: "Noodles", at: 123 }, plainState, {
        issuer: "alice",
        time: 86_405,
        utcDay: 1,
      }], oracle);
      const rows = run.rows.filter(({ relation }) => relation === items);
      expect(rows.map(({ fields: row }) => ({
        name: row[fields.name],
        author: row[fields.author],
        at: row[fields.at],
        day: row[fields.day],
      }))).toEqual(plainState.things);
      const current = run.rows.find(({ relation }) => relation === singleton)!;
      expect(current.fields[state.count]).toBe(plainState.count);
      expect(current.fields[state.note]).toBe(null);
      expect(plainState.note).toBe(undefined);
      expect(run.public).toBe(true);
    }
  });

  it("preserves the branch label on an early return and refusal", async () => {
    const result = compile(
      imports + `
      const branch = handler<{secret: boolean}, {}>(({secret}) => {
        const chosen = secret && true;
        if (!chosen) return;
        throw new Error("secret");
      });
      export const App = pattern((state: PatternState<{}>) => ({ branch: branch(state) }));
    `,
    );
    const { id } = handlerFor(result, "branch");
    const native = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      handlerRuns: [true, false].map((secret) => ({
        handler: id,
        args: [{ 0: secret }],
        ingress: 1,
        secretEvent: true,
      })),
    });
    expect(native[0].fault).toContain("secret");
    expect(native[1].fault).toBe(null);
    expect(native.map(({ public: readable }) => readable)).toEqual([
      false,
      false,
    ]);
    expect(native[0].visible).toBe(native[1].visible);
  });

  it("rolls back a loop over 10,000 items when the event exhausts fuel", async () => {
    const result = compile(
      imports + `
      interface Item { name: string }
      interface State { items: PerSpace<Default<Item[], []>> }
      const create = handler<{names: string[]}, State>(({names}, state) => {
        for (const name of names) state.items.push({name});
      });
      export const App = pattern((state: PatternState<State>) => ({ create: create(state) }));
    `,
    );
    const { id } = handlerFor(result, "create");
    const [refused, accepted] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      handlerRuns: [
        {
          handler: id,
          args: [{
            0: Array.from({ length: 10_000 }, (_, index) => String(index)),
          }],
          ingress: 1,
          fuel: 2_000,
        },
        { handler: id, args: [{ 0: ["a", "b", "c"] }], ingress: 1 },
      ],
    });
    expect(refused.fault).toBe("ResourceLimit");
    expect(refused.changes).toEqual([]);
    expect(refused.rows).toEqual([]);
    expect(accepted.fault).toBe(null);
    expect(accepted.rows.length).toBe(3);
  });

  it("applies a row patch and clears an optional field through an authenticated binding", async () => {
    const result = compile(
      imports + `
      interface Item { title: string; note?: string }
      interface State { items: PerSpace<Default<Item[], []>>; selected: Item }
      function patch(row: Item, title: string) { Object.assign(row, { title, note: undefined }); }
      const edit = handler<{ title: string }, State>(({title}, state) => {
        patch(state.selected, title);
      });
      const remove = handler<void, State>((_, state) => {
        state.items.remove(state.selected);
      });
      export const App = pattern((state: PatternState<State>) => ({
        edit: edit(state), remove: remove(state),
      }));
    `,
    );
    const edit = handlerFor(result, "edit");
    const remove = handlerFor(result, "remove");
    const relation = [...result.plan.relations.keys()].find((id) =>
      Object.keys(result.lock.fields[id].active).includes("title")
    )!;
    const row = { relation, id: 1 };
    const fields = result.lock.fields[relation].active;
    const [edited, removed] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      rows: [{
        ...row,
        fields: { [fields.title]: "Before", [fields.note]: "Draft" },
      }],
      handlerRuns: [
        { handler: edit.id, args: [{ 0: "After" }, row], ingress: 1 },
        { handler: remove.id, args: [{}, row], ingress: 2 },
      ],
    });
    expect(edited.fault).toBe(null);
    expect(edited.rows[0].fields).toEqual({
      [fields.title]: "After",
      [fields.note]: null,
    });
    expect(removed.fault).toBe(null);
    expect(removed.rows).toEqual([]);
  });

  it("stages local sends with row creation and discards both on refusal", async () => {
    const result = compile(
      imports + `
      interface Item { title: string }
      interface State { items: PerSpace<Default<Item[], []>> }
      const notify = handler<{title: string}, State>(() => {});
      const create = handler<{fail: boolean}, State>(({fail}, state) => {
        const send = notify(state);
        state.items.push({title: "one"}, {title: "two"}, {title: "three"});
        send({title: "Ready"});
        if (fail) throw new Error("no commit");
      });
      export const App = pattern((state: PatternState<State>) => ({ create: create(state) }));
    `,
    );
    const { id, definition } = handlerFor(result, "create");
    expect(definition.effects.sends.size).toBe(1);
    const [refused, committed] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      handlerRuns: [true, false].map((fail) => ({
        handler: id,
        args: [{ 0: fail }],
        ingress: 1,
      })),
    });
    expect(refused.fault).toBe("no commit");
    expect(refused.changes).toEqual([]);
    expect(refused.rows).toEqual([]);
    expect(committed.fault).toBe(null);
    expect(committed.rows.length).toBe(3);
    expect(committed.changes.filter((change) => "send" in change).length).toBe(
      1,
    );
  });

  it("creates a statement with the authenticated issuer", async () => {
    const text = imports + `
      import type { Statement } from "@commonfabric/pattern-language";
      interface Subject { title: string }
      interface Vote extends Statement { subject: Subject; approved: boolean }
      interface State {
        subjects: PerSpace<Default<Subject[], []>>;
        votes: PerSpace<Default<Vote[], []>>;
      }
      const vote = handler<{ subject: Subject }, State>(({subject}, state) => {
        state.votes.push({subject, approved: true});
      });
      const retract=handler<{vote:Vote},State>(({vote},state)=>{state.votes.remove(vote);});
      const revise=handler<{vote:Vote},State>(({vote})=>{vote.approved=false;});
      export const App = pattern((state: PatternState<State>) => ({ vote: vote(state),retract:retract(state),revise:revise(state) }));
    `;
    const result = compile(text);
    const { id } = handlerFor(result, "vote");
    const relation =
      Object.entries(result.lock.relations.active).find(([key]) =>
        key.endsWith(".subjects")
      )![1];
    const subject = { relation, id: 1 };
    const revise = handlerFor(result, "revise").id;
    const retract = handlerFor(result, "retract").id;
    const args = [{ 0: { created: "vote" } }];
    const [run, changed, removed, accepted, done] = await runNativePlan<
      NativeRun[]
    >({
      plan: result.planBytes.toHex(),
      handlerRuns: [
        {
          handler: id,
          args: [{ 0: subject }],
          issuer: "alice",
          ingress: 1,
          save: "vote",
        },
        { handler: revise, args, issuer: "bob", ingress: 2 },
        { handler: retract, args, issuer: "bob", ingress: 3 },
        { handler: revise, args, issuer: "alice", ingress: 4 },
        { handler: retract, args, issuer: "alice", ingress: 5 },
      ],
    });
    for (const denied of [changed, removed]) {
      expect(denied.fault).toContain("WriteRefused");
      expect(denied.changes).toEqual([]);
    }
    expect(accepted.fault).toBeNull();
    expect(done.fault).toBeNull();
    expect(done.rows).toEqual([]);
    expect(run.fault).toBe(null);
    expect(run.rows.length).toBe(1);
    const row = run.rows[0];
    expect(row.fields[result.lock.fields[row.relation].active.issuer]).toBe(
      "alice",
    );
  });

  it("verifies separate scalar payload and reference handle bindings", async () => {
    const result = compile(
      imports + `
      interface Item { title: string }
      interface State { items: PerSpace<Default<Item[], []>> }
      const open = handler<{ title: string; item: Item }, State>(() => {});
      export const App = pattern((state: PatternState<State>) => ({
        [UI]: <button onClick={open(state)}>Open</button>,
      }));
    `,
    );
    const root =
      result.plan.templates.get(result.plan.views.get(0)!.template!)!.root;
    if (root.variant !== "Element") throw new Error("Expected a button");
    const event = root.events.get("click")!;
    expect([...event.arguments.values()]).toEqual([
      { variant: "Handle", name: "item" },
      { variant: "Payload", name: "title" },
    ]);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
  });

  it("moves a stored row immediately after its live anchor", async () => {
    const text = imports + `
      interface Item { title: string }
      interface State { items: PerSpace<Default<Item[], []>>; first: Item; second: Item }
      const reorder = handler<void, State>((_, state) => {
        state.items.moveAfter(state.first, state.second);
      });
      export const App = pattern((state: PatternState<State>) => ({ items: state.items, reorder: reorder(state) }));
    `;
    const result = compile(text);
    const { id } = handlerFor(result, "reorder");
    const relation =
      Object.entries(result.lock.relations.active).find(([key]) =>
        key.endsWith(".items")
      )![1];
    const rows = [1, 2, 3].map((id) => ({
      relation,
      id,
      fields: { [result.lock.fields[relation].active.title]: String(id) },
    }));
    const [run] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      rows,
      handlerRuns: [{
        handler: id,
        args: [{}, rows[0], rows[1]],
        ingress: 1,
        bindings: {},
      }],
    });
    expect(run.fault).toBe(null);
    expect(run.changes[0]).toHaveProperty("move");
    const [items] = result.plan.interface.queries.values();
    expect(run.queries[items.query].map(({ id }) => id)).toEqual([2, 1, 3]);
  });

  it("retains the locked handler ID in a declared writer policy", async () => {
    const result = compile(
      imports + `
      const update = handler<void, { note: string }>((_, state) => { state.note = "new"; });
      const other = handler<void, { note: string }>((_, state) => { state.note = "other"; });
      interface State { note: WriteAuthorizedBy<string, typeof update> }
      export const App = pattern((state: PatternState<State>) => ({ update: update(state),other:other(state) }));
    `,
    );
    const { id } = handlerFor(result, "update");
    const atoms = [...result.plan.policies.values()].flatMap((policy) =>
      [...policy.authorizedWriters?.clauses ?? []].flatMap((
        { alternatives },
      ) => [...alternatives])
    );
    expect(atoms.length).toBe(1);
    expect(atoms[0]).toMatchObject({
      kind: 5,
      parameters: [{ variant: "Int", value: BigInt(id) }],
    });
    const relation = [...result.plan.relations.keys()][0];
    const field = result.lock.fields[relation].active.note;
    const row = { relation, id: 1, fields: { [field]: "old" } };
    const args = [{}, { relation, id: 1 }];
    const [denied, accepted] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      rows: [row],
      handlerRuns: [
        { handler: handlerFor(result, "other").id, ingress: 1, args },
        { handler: id, ingress: 2, args },
      ],
    });
    expect(denied.fault).toContain("WriteRefused");
    expect(denied.changes).toEqual([]);
    expect(accepted.fault).toBeNull();
    expect(accepted.rows[0].fields[field]).toBe("new");
  });

  it("keeps the same lock and hash after a rename or an unused parent import", () => {
    const first = compile(source, "/nested/app.tsx");
    const renamed = compile(source, "/other/renamed.tsx");
    expect(renamed.planHash).toEqual(first.planHash);
    expect(renamed.lock).toEqual(first.lock);
    expect(renamed.debugHash).not.toEqual(first.debugHash);
    const plain = imports +
      "export const App = pattern<{}>(() => ({ok: true}));";
    expect(compile(plain, "a.ts").planHash).toEqual(
      compile(plain, "b.tsx").planHash,
    );
    const imported = compilePatternSource(
      {
        "/nested/app.tsx": 'import type { Extra } from "../other.ts";' + source,
        "/other.ts": "export type Extra = string;",
      },
      "/nested/app.tsx",
      { lock: first.lock },
    );
    if (!imported.accepted) {
      throw new Error(JSON.stringify(imported.diagnostics));
    }
    expect(imported.lockChanged).toBe(false);
    expect(imported.planHash).toEqual(first.planHash);
    expect(imported.lock).toEqual(first.lock);
  });

  it("refuses a discarded fault even through an unused alias", () => {
    const value = "fail()";
    const text = imports + `
      function fail(): string { throw new Error("boom"); }
      export const App = pattern<{}>(() => {
        const lost = ${value};
        const alias = lost;
        return { ok: true };
      });`;
    const result = compilePatternSource({ [entry]: text }, entry);
    expect(result.accepted).toBe(false);
    const [problem] = result.diagnostics;
    expect(problem.message).toContain("unused pattern initializer");
    expect(text.slice(problem.start.offset, problem.end.offset)).toBe(value);
  });

  it("captures destructured helper scalars before writing through another alias", async () => {
    const result = compile(
      imports + `
      interface State { count: number; seen: number }
      function bump({count: old}: PatternState<State>, state: PatternState<State>): void {
        state.count = 9;
        state.seen = old;
      }
      const update = handler<void, State>((_, state) => { bump(state, state); });
      export const App = pattern((state: PatternState<State>) => ({update: update(state)}));`,
    );
    const [relation] = result.plan.relations.keys();
    const { count, seen } = result.lock.fields[relation].active;
    const ref = { relation, id: 1 };
    const [run] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      rows: [{ ...ref, fields: { [count]: 3, [seen]: 0 } }],
      handlerRuns: [{
        handler: handlerFor(result, "update").id,
        args: [{}, ref, ref],
        ingress: 1,
      }],
    });
    expect(run.fault).toBeNull();
    expect(run.rows[0].fields).toEqual({ [count]: 9, [seen]: 3 });
  });

  it("accounts for a direct scan and transitive point reads and writes on iterated rows", async () => {
    const result = compile(
      imports + `
      interface Thing { count: number }
      interface State { things: PerSpace<Default<Thing[], []>> }
      function edit(thing: Thing): void { thing.count = thing.count + 1; }
      function apply(thing: Thing): void { edit(thing); }
      const count = handler<void, State>((_, state) => {
        if (state.things.length === 0) throw new Error("empty");
      });
      const update = handler<void, State>((_, state) => {
        for (const thing of state.things) apply(thing);
      });
      function drop(state: PatternState<State>, thing: Thing): void {
        state.things.remove(thing);
      }
      const clear = handler<void, State>((_, state) => {
        for (const thing of state.things.slice()) drop(state, thing);
      });
      export const App = pattern((state: PatternState<State>) => ({
        update: update(state), count: count(state), clear: clear(state)
      }));`,
    );
    const [relation] = result.plan.relations.keys();
    const field = result.lock.fields[relation].active.count;
    for (const verb of result.plan.interface.verbs.values()) {
      expect([...verb.work.relationsScanned]).toEqual([relation]);
      if (verb.name.current === "update") {
        expect(verb.work.referenceHops).toBeGreaterThan(0);
        expect([...verb.effects.writes]).toEqual([{ relation, field }]);
        expect([...verb.effects.reads.fields]).toEqual([{ relation, field }]);
      } else if (verb.name.current === "clear") {
        expect([...verb.effects.removes]).toEqual([relation]);
      } else expect(verb.work.referenceHops).toBe(0);
    }
    const [run, cleared] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      rows: [1, 2].map((id) => ({ relation, id, fields: { [field]: id } })),
      handlerRuns: [{
        handler: handlerFor(result, "update").id,
        args: [{}],
        ingress: 1,
      }, {
        handler: handlerFor(result, "clear").id,
        args: [{}],
        ingress: 2,
      }],
    });
    expect(run.fault).toBeNull();
    expect(run.rows.map((row) => row.fields[field])).toEqual([2, 3]);
    expect(cleared.fault).toBeNull();
    expect(cleared.rows).toEqual([]);
  });

  it("verifies per-row availability guards only for their declared consumer and path", async () => {
    const result = compile(
      imports + `
      import { isPending } from "@commonfabric/pattern-language";
      interface Thing { count: number }
      interface State { things: PerSpace<Default<Thing[], []>>; status: string }
      export const App = pattern((state: PatternState<State>) => ({
        flags: state.things.filter(thing => isPending(state.status) || thing.count > 0)
      }));`,
    );
    const [query] = result.plan.queries.values();
    expect(query.nodes.some(({ operator }) => operator.variant === "Project"))
      .toBe(true);
    expect(query.guards.length).toBe(1);
    await runNativePlan({ plan: result.planBytes.toHex(), runs: [] });
    const plan = {
      ...result.plan,
      queries: new Map(
        [...result.plan.queries].map(([id, q]) => [id, { ...q, guards: [] }]),
      ),
    };
    await expect(
      runNativePlan({
        plan: encodeExecutablePlan(plan).bytes.toHex(),
        runs: [],
      }),
    ).rejects.toThrow("InvalidAvailability");
  });

  it("preserves event and output policies and checks ignored fields on entry", async () => {
    const result = compile(
      imports + `
      import type { Confidential, CurrentPrincipal, RequiresIntegrity } from "@commonfabric/pattern-language";
      type Proof<T> = RequiresIntegrity<T,readonly [{kind:"authored-by";subject:CurrentPrincipal}]>;
      type Secret = Confidential<string, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
      const field = handler<{text:Proof<string>},{}>(()=>{});
      const whole = handler<Proof<{text:string}>,{}>(()=>{});
      export const App = pattern((state:PatternState<{}>)=>({
        field:field(state),whole:whole(state),secret:"hidden" as Secret
      }));`,
    );
    const [output] = result.plan.interface.outputs.values();
    expect(output.label.variant).toBe("Declared");
    expect([...result.plan.views.values()][0].label).toEqual(output.label);
    const { definition } = handlerFor(result, "field");
    const event = result.plan.types[definition.argumentRowType];
    if (event.variant !== "Row") throw new Error("Expected an event row");
    expect(event.fields.get(0)?.requiresIntegrity).toBeDefined();
    expect(
      result.plan.interface.verbs.get(
        handlerFor(result, "whole").definition.exportedVerb!,
      )?.callerRequirements,
    ).toBeDefined();
    const runs = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      handlerRuns: ["field", "whole"].flatMap((name, index) =>
        [
          [],
          [{ authored_by: { sender: "bob" } }],
          [{ represents_principal: { subject: "alice" } }],
          [{ authored_by: { sender: "alice" } }],
        ].map((eventIntegrity, offset) => ({
          handler: handlerFor(result, name).id,
          args: [{ 0: "hello" }],
          issuer: "alice",
          eventIntegrity,
          ingress: index * 4 + offset + 1,
        }))
      ),
    });
    const expected = ["ReadRefused", "ReadRefused", "ReadRefused", null];
    expect(runs.map((run) => run.fault)).toEqual([...expected, ...expected]);
  });

  it("diagnoses unsupported event policies at their declaration", () => {
    const text = imports + `
      import type { Confidential, CurrentPrincipal } from "@commonfabric/pattern-language";
      type Secret = Confidential<string, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
      const submit = handler<{text:Secret},{}>(()=>{});
      export const App = pattern((state:PatternState<{}>)=>({submit:submit(state)}));`;
    const result = compilePatternSource({ [entry]: text }, entry);
    expect(result.accepted).toBe(false);
    expect(result.diagnostics[0].message).toContain(
      "Only integrity requirements",
    );
  });

  it("does not attest arbitrary computed text as a principal representation", async () => {
    const result = compile(
      imports + `
      import type { RepresentsCurrentUser } from "@commonfabric/pattern-language";
      interface Item { text: RepresentsCurrentUser<string> }
      interface State { things: PerSpace<Default<Item[], []>> }
      const append = handler<{text:string},State>(({text},state)=>{ state.things.push({text:text.trim()}); });
      export const App = pattern((state:PatternState<State>)=>({append:append(state)}));`,
    );
    const [run] = await runNativePlan<NativeRun[]>({
      plan: result.planBytes.toHex(),
      handlerRuns: [{
        handler: handlerFor(result, "append").id,
        args: [{ 0: " alice " }],
        issuer: "alice",
        ingress: 1,
      }],
    });
    expect(run.fault).toBe("PolicyUnavailable");
    expect(run.changes).toEqual([]);
  });

  it("reports a destructured write at the exact assignment target", () => {
    const text = imports + `
      interface State { note: string }
      const change = handler<void, State>((_, state) => {
        let { note } = state;
        note = "copy";
      });
      export const App = pattern((state: PatternState<State>) => ({ change: change(state) }));
    `;
    const result = compilePatternSource({ [entry]: text }, entry);
    expect(result.accepted).toBe(false);
    const diagnostic = result.diagnostics.find(({ message }) =>
      message.includes("destructured")
    )!;
    expect(text.slice(diagnostic.start.offset, diagnostic.end.offset)).toBe(
      "note",
    );
    expect("planBytes" in result).toBe(false);
  });
});
