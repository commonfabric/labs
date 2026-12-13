import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { compilePatternSource, decodeExecutablePlan } from "../src/mod.ts";
import { installBundle } from "./harness/native.ts";

const imports = `
  import { handler, pattern, UI, type InstanceRef, type Members,
    type PatternState, type PerUser, type Verb } from "@commonfabric/pattern-language";
`;

function compile(source: string, modules: Record<string, string> = {}) {
  return compilePatternSource(
    { "/main.tsx": imports + source, ...modules },
    "/main.tsx",
  );
}

/** Installs the actual encoded artifact before inspecting its contents. */
async function verified(source: string, modules?: Record<string, string>) {
  const result = compile(source, modules);
  if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
  expect(await installBundle([result])).toBe(1);
  return decodeExecutablePlan(result.planBytes);
}

describe("authoring-surface", () => {
  it("admits senders through outer event aliases and keeps local names writer-only", async () => {
    const plan = await verified(`
      import type { AdmitsSender as Open } from "@commonfabric/pattern-language";
      type AdmitsSender<T> = T;
      type Public<T> = Open<T>;
      type Event = (Public<{ amount: number }>);
      interface State { count: number }
      const add = handler<Event, State>(({ amount }, s) => {
        s.count = s.count + amount;
      });
      const reset = handler<AdmitsSender<void>, State>((_, s) => {
        s.count = 0;
      });
      export const App = pattern((s: PatternState<State>) => ({
        add: add(s), reset: reset(s)
      }));
    `);
    const verbs = [...plan.interface.verbs.values()];
    expect(verbs).toHaveLength(2);
    const add = verbs.find((verb) => verb.name.current === "add")!;
    expect(plan.interface.senderHandlers).toEqual(new Set([add.handler]));
  });

  it("reports `SHARE-22` for nested events, state, and verb payloads", () => {
    const source = imports + `
      import type { AdmitsSender } from "@commonfabric/pattern-language";
      type Open<T> = AdmitsSender<T>;
      type Event = Open<{ value: number }>;
      interface Row extends Event {}
      type Output = { send: Verb<Event> };
      handler<void, Open<{}>>(() => {});
      handler<AdmitsSender<Event>, {}>(() => {});
      handler<{ nested: Event }, {}>(() => {});
      handler<Event[], {}>(() => {});
      handler<Event | undefined, {}>(() => {});
    `;
    const result = compilePatternSource({ "/main.tsx": source }, "/main.tsx");
    expect(result.accepted).toBe(false);
    expect(
      result.diagnostics.filter((d) => d.rule === "SHARE-22").map(
        (d) => source.slice(d.start.offset, d.end.offset),
      ),
    ).toEqual([
      "Event",
      "Event",
      "Open<{}>",
      "Event",
      "Event",
      "Event",
      "Event",
    ]);
  });

  it("mounts an instance and dispatches an event through its declared verb", async () => {
    const plan = await verified(`
      interface Item { list: () => string[]; clear: Verb<void>; update: Verb<{count: number; selected: boolean}> }
      interface State { item: InstanceRef<Item> }
      const change = handler<void, State>((_, s) => {
        s.item.update({selected: true, count: 2});
      });
      export const App = pattern((s: PatternState<State>) => ({
        change: change(s), [UI]: <article>{s.item}</article>
      }));
    `);
    const [[id, contract]] = plan.interface.requires;
    const [template] = plan.templates.values();
    expect(template.root).toMatchObject({
      variant: "Element",
      children: [
        { variant: "MemberView", interface: id, view: 0, member: 0 },
      ],
    });
    expect(contract.queries.get(0)?.name.current).toBe("UI");
    expect(contract.queries.get(1)?.name.current).toBe("list");
    expect(contract.verbs.get(1)?.name.current).toBe("update");
    const [handler] = plan.handlers.values();
    expect([...handler.effects.sends]).toEqual([{
      variant: "Member",
      interface: id,
      verb: 1,
    }]);
    const send = plan.functions[handler.function].body.instructions.flatMap((
      { operation },
    ) => operation.variant === "Block" ? operation.arm.body.instructions : [])
      .find(
        ({ operation }) => operation.variant === "SendMember",
      );
    expect(send?.operation).toMatchObject({ interface: id, verb: 1 });
    expect(plan.subPlans.size).toBe(0);
  });

  it("keeps the collection handle with its fields, checks membership and mounts the selection", async () => {
    const plan = await verified(`
      interface Item { label: string; select: Verb<void> }
      interface State { items: Members<Item>; active?: PerUser<InstanceRef<Item>> }
      const choose = handler<{item: InstanceRef<Item>}, State>(({item}, s) => {
        if (!s.items.includes(item)) throw new Error("Missing item");
        s.active = item;
      });
      const activate = handler<void, State>((_, s) => {
        const item = s.active;
        if (item === undefined || !s.items.includes(item)) throw new Error("Missing item");
        item.select();
      });
      export const App = pattern((s: PatternState<State>) => {
        const pick = choose(s);
        return { pick, activate: activate(s), [UI]: <section>
          {s.items.map(item => <button onClick={() => pick({item})}>{item.label}{item}</button>)}
          {s.active !== undefined && <aside>{s.active}</aside>}
        </section> };
      });
    `);
    const [contract] = plan.interface.requires.values();
    expect(contract.outputs.get(0)?.name.current).toBe("label");
    expect(
      [...plan.queries.values()].some(({ nodes }) =>
        nodes.some(({ operator }) => operator.variant === "Members")
      ),
    ).toBe(true);
    expect(
      [...plan.handlers.values()].every((h) =>
        h.effects.reads.queries.size === 1
      ),
    ).toBe(true);
    expect([...plan.handlers.values()].flatMap((h) => [...h.effects.sends]))
      .toEqual([
        { variant: "Member", interface: 0, verb: 0 },
      ]);
    expect(
      [...plan.templates.values()].filter(({ root }) =>
        root.variant === "Element" &&
        root.children.some((child) => child.variant === "MemberView")
      ),
    ).toHaveLength(2);
  });

  it("rejects an event incompatible with the minimum interface", () => {
    const result = compile(`
      interface State { item: InstanceRef<{ update: Verb<{count: number}> }> }
      const change = handler<void, State>((_, s) => s.item.update({count: "two"}));
      export const App = pattern((s: PatternState<State>) => ({ change: change(s) }));
    `);
    expect(result.accepted).toBe(false);
    expect(result.diagnostics.some((d) => d.rule === "TS2322")).toBe(true);
  });

  it("publishes only the bound verb of an imported handler", async () => {
    const plan = await verified(
      `
      import { change as edit } from "./actions.ts";
      export const App = pattern((s: PatternState<{count: number}>) => ({ update: edit(s) }));
    `,
      {
        "/actions.ts": imports + `
        export const change = handler<void, {count: number}>((_, s) => { s.count++; });
      `,
      },
    );
    expect([...plan.interface.verbs.values()].map((v) => v.name.current))
      .toEqual(["update"]);
  });

  it("rejects a raw handler re-exported from the entry", () => {
    const result = compile(
      `
      export {change as update} from "./actions.ts";
      export const App = pattern((s: PatternState<{count: number}>) => ({count: s.count}));
    `,
      {
        "/actions.ts": imports + `
        export const change = handler<void, {count: number}>((_, s) => { s.count++; });
      `,
      },
    );
    expect(result.diagnostics.some((d) => d.rule === "LANG-42")).toBe(true);
  });

  it("retains input identity through pure const bindings in a JSX map", async () => {
    const plan = await verified(`
      function twice(n: number) { return n * 2; }
      export const App = pattern((s: PatternState<{items: {count: number}[]}>) => ({
        [UI]: <ul>{s.items.map(item => {
          const total = twice(item.count) + 1;
          const used = total > 1;
          return <li>{used && <strong>{total}</strong>}</li>;
        })}</ul>
      }));
    `);
    const view = plan.views.get(0)!;
    expect(plan.templates.get(view.template!)?.root).toMatchObject({
      variant: "Element",
      children: [{ variant: "List", key: { variant: "Input" } }],
    });
  });

  it("keeps a filtered array local to the projected item", async () => {
    await verified(`
      export const App = pattern((s: PatternState<{items: {scores: number[]}[]}>) => ({
        [UI]: <ul>{s.items.map(({scores}) => {
          const positive = scores.filter(score => score > 0);
          return <li>{positive.length}</li>;
        })}</ul>
      }));
    `);
  });

  it("preserves identity when a projected list captures rows before sorting and slicing", async () => {
    const plan = await verified(`
      import type { Default, PerSpace } from "@commonfabric/pattern-language";
      interface Item { label: string; count: number }
      interface State { items: PerSpace<Default<Item[], []>> }
      export const App = pattern((s: PatternState<State>) => {
        const sorted = s.items.map(item => {
          const peers = s.items.filter(other => other.label === item.label);
          const total = peers.map(peer => peer.count).length;
          return {label: item.label, total};
        }).toSorted((a,b) => b.total - a.total).slice(0, 4);
        return { [UI]: <ul>{sorted.map(item => <li>{item.label}</li>)}</ul> };
      });
    `);
    const [query] = [...plan.queries.values()].filter((q) =>
      q.nodes.some((n) => n.operator.variant === "Window")
    );
    expect(query.identity.variant).toBe("Input");
    expect(query.nodes.filter((n) => n.operator.variant === "Project"))
      .toHaveLength(2);
  });

  it("rejects mutable JSX map locals and assignment expressions", () => {
    for (
      const local of ["let count = item.count;", "const count = item.count++;"]
    ) {
      const result = compile(`
        export const App = pattern((s: PatternState<{items: {count: number}[]}>) => ({
          [UI]: <ul>{s.items.map(item => { ${local} return <li>{count}</li>; })}</ul>
        }));
      `);
      expect(result.accepted).toBe(false);
    }
  });

  it("checks display elements and preserves SVG case and link attributes", async () => {
    const plan = await verified(`
      export const App = pattern((s: PatternState<{}>) => ({ [UI]: <cf-theme><cf-screen><cf-card>
        <cf-avatar name="A"/><cf-profile-badge/><cf-badge/><cf-markdown content="Text"/>
        <cf-code-editor/><cf-cell-link/><cf-submit-input/>
        <a href="/more" target="_blank" rel="noopener"><time dateTime="2026-01-01"/></a>
        <progress max={3} value={2}/>
        <svg viewBox="0 0 16 16"><g><circle r={4}/><line/><rect/><path d="M0 0" strokeWidth={1}/></g></svg>
      </cf-card></cf-screen></cf-theme> }));
    `);
    const [template] = plan.templates.values();
    const theme = template.root;
    if (theme.variant !== "Component") throw new Error("Missing theme");
    expect(theme.component).toBe("cf-theme");
    const [screen] = theme.children;
    if (screen.variant !== "Component") throw new Error("Missing screen");
    const [card] = screen.children;
    if (card.variant !== "Component") throw new Error("Missing card");
    const [anchor, , svg] = card.children.filter((child) =>
      child.variant === "Element"
    );
    expect([...anchor.attributes.keys()].sort()).toEqual([
      "href",
      "rel",
      "target",
    ]);
    expect(svg.attributes.has("viewBox")).toBe(true);
  });

  it("rejects external paint sources on SVG shapes", () => {
    const result = compile(`
      export const App = pattern((s: PatternState<{}>) => ({
        [UI]: <svg><path fill="url(https://example.org/paint)"/></svg>
      }));
    `);
    expect(result.diagnostics.some((d) => d.rule === "PLAN-65")).toBe(true);
  });

  it("canonicalizes flat declarations and validates nested CSS functions", async () => {
    const plan = await verified(`
      export const App = pattern((s: PatternState<{}>) => ({ [UI]: <div style={{
        fontFamily: "'Iowan Old Style', Georgia, serif", flex: 1, flexWrap: "wrap",
        border: "1px solid var(--edge)", boxShadow: "0 1px 2px rgba(0,0,0,0.2)",
        cursor: "pointer", textOverflow: "ellipsis", whiteSpace: "nowrap", opacity: 0.5,
        transition: "opacity 100ms ease", objectFit: "cover", width: "calc(100% - var(--gap, 4px))"
      }}><cf-card style={{ borderLeft: "2px solid red" }} />
        <p style="font-family: Georgia, serif; flex:1; border:0"/>
      </div> }));
    `);
    const [template] = plan.templates.values();
    const attr = template.root.variant === "Element" &&
      template.root.attributes.get("style");
    if (!attr || attr.variant !== "Constant") throw new Error("Missing style");
    expect(plan.constants[attr.value]).toMatchObject({
      value: {
        variant: "String",
        value:
          "font-family:'Iowan Old Style', Georgia, serif;flex:1;flex-wrap:wrap;border:1px solid var(--edge);box-shadow:0 1px 2px rgba(0,0,0,0.2);cursor:pointer;text-overflow:ellipsis;white-space:nowrap;opacity:0.5;transition:opacity 100ms ease;object-fit:cover;width:calc(100% - var(--gap, 4px))",
      },
    });
    expect([...template.holes.values()].map((h) => h.sink.variant)).toEqual([
      "Style",
    ]);
  });

  it("rejects unapproved properties, embedded declarations and active functions", () => {
    for (
      const style of [
        '{backgroundImage:"none"}',
        '{color:"red;opacity:0"}',
        '"cursor:url(https://example.org),pointer"',
        '"width:calc(var(--x, url(x)))"',
        '"width:expression(foo)"',
        '"color:var(--unfinished"',
        '"cursor:u/**/rl(x)"',
      ]
    ) {
      const result = compile(
        `export const App = pattern((s: PatternState<{}>) => ({[UI]: <div style={${style}}/>}));`,
      );
      expect(result.diagnostics.some((d) => d.rule === "PLAN-65")).toBe(true);
    }
  });
});
