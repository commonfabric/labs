/** Compares the same authored module in the plain evaluator and the Rust core. */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { createPatternProgram } from "../src/lower/source.ts";
import {
  compilePatternSource,
  decodeExecutablePlan,
  deriveSiteId,
  encodeExecutablePlan,
} from "../src/mod.ts";
import type { ExecutablePlan, TemplateNode } from "../src/plan/schema.ts";
import { runNativePlan } from "./harness/native.ts";
import { fixtureView, runPlainProbe } from "./harness/plain-module.ts";

const entry = "/survey/lunch-poll/main.tsx";
const files = {
  [entry]: Deno.readTextFileSync(
    new URL("../../pattern-language" + entry, import.meta.url),
  ),
};
const colors = ["green", "red", "yellow"];
type Ref = { relation: number; id: string | number };
type Fields = Record<number, unknown>;
type Row = Ref & { fields: Fields; integrity?: Fields };
type Run = {
  fault: string | null;
  rows: Row[];
  queries: Record<number, Fields[]>;
  changes: Record<string, unknown>[];
};

/** Renders all active template arms from the reference interpreter's view rows. */
function render(
  plan: ExecutablePlan,
  run: Run,
  cast: number,
  options: number,
  tallies: Fields[],
  joined: boolean,
) {
  let article = -1;
  const buttons = tallies.map(() => 0);
  const rows = (view: number) => run.queries[plan.views.get(view)!.query];
  function template(id: number, row: Fields): unknown[] {
    const { holes, root } = plan.templates.get(id)!;
    const hole = (id: number) => {
      const { field, ty } = holes.get(id)!;
      const type = plan.types[ty];
      const payload = type.variant === "Optional"
        ? plan.types[type.value]
        : type;
      return payload.variant === "Enum"
        ? payload.cases.get(Number(row[field]))
        : row[field];
    };
    function visit(node: TemplateNode): unknown[] {
      switch (node.variant) {
        case "Fragment":
          return node.children.flatMap(visit);
        case "Region":
          return template(node.arms.get(Number(hole(node.selector)))!, row);
        case "List":
          return rows(node.view).flatMap((item) => template(node.item, item));
        case "Text":
          return [node.value];
        case "Hole":
          return [hole(node.hole)];
        case "Element":
        case "Component": {
          if (node.variant === "Element" && node.tag === "article") article++;
          const attrs = node.variant === "Element"
            ? node.attributes
            : node.properties;
          const props: Record<string, unknown> = {};
          for (const [name, attribute] of attrs) {
            if (attribute.variant === "Hole") {
              props[name] = hole(attribute.hole);
            } else {
              const c = plan.constants[attribute.value];
              if (c.variant !== "Value" || c.value.variant !== "String") {
                throw new Error("Expected a string attribute");
              }
              props[name] = c.value.value;
            }
          }
          const visitChildren = () => node.children.flatMap(visit);
          for (const [name, event] of node.events) {
            expect(event.target.variant).toBe("Handler");
            if (
              event.target.variant === "Handler" &&
              event.target.handler === cast
            ) {
              const captured = [...event.arguments.values()].map((arg) => {
                if (arg.variant !== "Column") {
                  throw new Error("Expected a projected cast argument");
                }
                return row[arg.field];
              });
              const [color, option] = captured as [number, Ref];
              expect(visitChildren()).toEqual([colors[color]]);
              expect(option.relation).toBe(options);
              expect(option).toEqual(tallies[article][2]);
              buttons[article]++;
              expect(
                run.rows.some((item) =>
                  item.relation === options && item.id === rowId(option.id)
                ),
              ).toBe(true);
            }
            props["on" + name] = true;
          }
          return [{
            tag: node.variant === "Element" ? node.tag : node.component,
            props,
            children: node.children.flatMap(visit),
          }];
        }
        default:
          throw new Error("Unexpected application");
      }
    }
    return visit(root);
  }
  const rendered = template(plan.views.get(0)!.template!, rows(0)[0]);
  expect(article + 1).toBe(tallies.length);
  expect(buttons).toEqual(tallies.map(() => joined ? colors.length : 0));
  return rendered;
}

/** Flattens JSX fragments and normalizes browser event names. */
function jsx(value: unknown): unknown[] {
  if (Array.isArray(value)) return value.flatMap(jsx);
  if (typeof value === "boolean" || value == null) return [];
  if (typeof value !== "object") return [value];
  const { tag, props: { children, ...attributes } } = value as {
    tag: string;
    props: Record<string, unknown>;
  };
  const props = Object.fromEntries(
    Object.entries(attributes).map(([key, item]) =>
      typeof item === "function" ? [key.toLowerCase(), true] : [key, item]
    ),
  );
  return [{ tag, props, children: jsx(children) }];
}

function collection<T>() {
  const rows: T[] = [];
  const remove = (item: T) => {
    const index = rows.indexOf(item);
    if (index < 0) throw new Error("Missing row");
    rows.splice(index, 1);
  };
  return Object.assign(rows, {
    remove,
    moveAfter(item: T, anchor: T) {
      remove(item);
      rows.splice(rows.indexOf(anchor) + 1, 0, item);
    },
  });
}

const scenario = [
  ["join", "alice"],
  ["join", "bob"],
  ["join", "bob"],
  ["addOption", "alice", " Pizza "],
  ["addOption", "alice", "Soup"],
  ["addOption", "bob", "Unauthorized"],
  ["cast", "alice", "Pizza", "green"],
  ["cast", "bob", "Pizza", "red"],
  ["cast", "bob", "Soup", "green"],
  ["cast", "bob", "Pizza", "yellow"],
  ["cast", "alice", "Pizza", "green"],
  ["clear", "bob", "Pizza"],
  ["cast", "alice", "Soup", "yellow"],
  ["logVisit", "alice", "Soup"],
  ["reset", "bob"],
  ["reset", "alice"],
  ["claimHost", "bob"],
  ["saveImage", "bob", "Pizza", "invalid"],
  ["saveImage", "bob", "Pizza", " https://food.test/a.png "],
  ["cast", "alice", "Soup", "red"],
  ["removeOption", "bob", "Soup"],
  ["removeVisit", "bob", "Soup"],
  ["logVisit", "bob", "Pizza"],
  ["clearVisits", "bob"],
] as const;

function rowId(id: string | number) {
  return typeof id === "string"
    ? id
    : "cfrow1:" + id.toString(16).padStart(64, "0");
}

function survey() {
  const result = compilePatternSource(files, entry);
  expect(result.diagnostics).toEqual([]);
  if (!result.accepted) throw new Error("Expected an executable plan");
  const { plan, lock } = result;
  const relation = (suffix: string) =>
    Object.entries(lock.relations.active).find(([name]) =>
      name.endsWith(suffix)
    )![1];
  const fields = (id: number) => lock.fields[id].active;
  const profile = relation(".profile/row"),
    user = relation("/PerUser"),
    session = relation("/PerSession"),
    space = relation("/PerSpace");
  const people = relation(".people"),
    options = relation(".options"),
    votes = relation(".votes"),
    visits = relation(".visits");
  const users = ["alice", "bob"];
  const rows: Row[] = [{
    relation: space,
    id: 1,
    fields: { [fields(space).question]: "Where should we eat?" },
  }];
  for (const [i, principal] of users.entries()) {
    const id = i + 1;
    rows.push({
      relation: profile,
      id,
      fields: {
        [fields(profile).name]: principal,
        [fields(profile).principal]: principal,
      },
    }, {
      relation: session,
      id,
      fields: {
        [fields(session).optionDraft]: "",
        [fields(session).confirmReset]: false,
      },
    });
    const selected = fields(user).profile;
    const binding = {
      relation: user,
      id,
      fields: { [selected]: { relation: profile, id } },
      integrity: {
        [selected]: [{ represents_principal: { subject: principal } }],
      },
    };
    rows.push(binding);
  }
  function step(
    name: string,
    issuer: string,
    index: number,
    event: unknown = {},
    save?: string,
  ) {
    const handler = lock.handlers.active["entry#" + name];
    const def = plan.handlers.get(handler)!;
    const bindings: Record<number, Ref & { field: number }> = {};
    for (const relation of [user, session, space]) {
      for (const [name, field] of Object.entries(fields(relation))) {
        const target = {
          relation,
          field,
          id: relation === space ? 1 : users.indexOf(issuer) + 1,
        };
        for (const prefix of ["input", "state"]) {
          bindings[
            lock.exports.active[prefix + ":entry#LunchPoll." + name]
          ] = target;
        }
      }
    }
    const args = [
      event,
      ...[...def.state].sort(([a], [b]) => a - b).map(([, input]) =>
        bindings[input]
      ),
    ];
    return {
      handler,
      args,
      issuer,
      ingress: index + 1,
      time: 86400 + index,
      bindings,
      save,
    };
  }
  return {
    plan,
    lock,
    planBytes: result.planBytes,
    rows,
    step,
    fields,
    people,
    options,
    votes,
    visits,
    profile,
    user,
    session,
    space,
  };
}

describe("Lunch Poll", () => {
  it("verifies the complete survey and agrees with the authored ballot and view after every event", async () => {
    const {
      plan,
      lock,
      planBytes,
      step,
      rows,
      fields,
      people,
      options: relationOptions,
      votes,
    } = survey();
    expect(encodeExecutablePlan(decodeExecutablePlan(planBytes)).bytes).toEqual(
      planBytes,
    );
    expect(Object.keys(lock.handlers.active).sort()).toEqual(
      [
        "join",
        "claimHost",
        "cast",
        "clear",
        "addOption",
        "setOptionDraft",
        "saveImage",
        "chooseRemoval",
        "removeOption",
        "reset",
        "logVisit",
        "removeVisit",
        "clearVisits",
        "confirmReset",
      ].map((name) => "entry#" + name).sort(),
    );
    expect(plan.handlers.size).toBe(14);
    const policies = [...plan.policies.values()];
    expect(policies.some((p) => p.authorship?.kind === 6)).toBe(true);
    expect(
      policies.some((p) =>
        p.integrity.variant === "Atom" && p.integrity.atom.kind === 7
      ),
    ).toBe(true);
    expect(policies.some((p) => p.representedPrincipal?.kind === 7)).toBe(true);
    expect(
      policies.some((p) =>
        [...p.authorizedWriters?.clauses ?? []].some((c) =>
          [...c.alternatives].some((a) => a.kind === 5)
        )
      ),
    ).toBe(true);
    const join = plan.handlers.get(lock.handlers.active["entry#join"])!;
    const site = Object.keys(lock.derivedSites.active).find((path) =>
      path.startsWith("entry#join/row-create:")
    )!;
    const create =
      plan.functions[join.function].body.instructions.find((i) =>
        i.operation.variant === "RowCreate"
      )!.operation;
    if (create.variant !== "RowCreate") {
      throw new Error("Expected a row creation.");
    }
    expect(create.relation).toBe(people);
    expect(create.site.length).toBe(32);
    expect(create.site).toEqual(deriveSiteId(lock, site));
    expect(plan.relations.size).toBe(8);
    expect(plan.relations.get(people)!.kind.variant).toBe("Statement");
    const exported = Object.fromEntries(
      [...plan.interface.queries.values()].map(
        (q) => [q.name.current, q.query],
      ),
    );
    expect(Object.keys(exported).sort()).toEqual([
      "options",
      "people",
      "ranked",
      "tallies",
      "today",
      "visits",
      "votes",
    ]);
    expect(
      [...plan.interface.outputs.values()].map((output) => output.name.current)
        .sort(),
    ).toEqual(["isHost", "joined", "winner"]);
    const ops = plan.queries.get(exported.tallies)!.nodes.map((n) =>
      n.operator
    );
    expect(ops.some((op) => op.variant === "Group")).toBe(true);
    expect(
      ops.some((op) => op.variant === "Join" && op.kind.variant === "Left"),
    ).toBe(true);
    const handlerRuns = scenario.map(([name, issuer, title, color], index) => {
      const item = { created: title };
      const event = name === "addOption"
        ? { 0: { 0: title } }
        : name === "cast"
        ? { 0: colors.indexOf(color), 1: item }
        : name === "saveImage"
        ? { 0: item, 1: color }
        : name === "removeVisit"
        ? { 0: { created: "visit" } }
        : title
        ? { 0: item }
        : {};
      return step(
        name,
        issuer,
        index,
        event,
        name === "addOption" && issuer === "alice"
          ? title.trim()
          : name === "logVisit"
          ? "visit"
          : undefined,
      );
    });
    const actual = await runNativePlan<Run[]>({
      plan: planBytes.toHex(),
      rows,
      handlerRuns,
    });
    expect(actual.length).toBe(scenario.length);
    const firstMember = actual[0].rows.find((row) => row.relation === people)!;
    expect(firstMember.integrity?.[fields(people).profile]).toEqual([{
      represents_principal: { subject: "alice" },
    }]);
    const firstVote = actual[scenario.findIndex(([name]) => name === "cast")]
      .rows.find((row) => row.relation === votes)!;
    expect(firstVote.integrity?.[fields(votes).mark]).toEqual([{
      authored_by: { sender: "alice" },
    }]);
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "LunchPoll",
      observe(exports) {
        type Item = { title: string };
        const state = {
          question: "Where should we eat?",
          profile: { name: "", principal: "" },
          people: collection<object>(),
          options: collection<Item>(),
          votes: collection<object>(),
          visits: collection<Item>(),
          optionDraft: "",
          confirmReset: false,
        };
        const profiles = ["alice", "bob"].map((principal) => ({
          name: principal,
          principal,
        }));
        const poll = exports.LunchPoll as (
          s: typeof state,
          ctx: { viewer: string; utcDay: number },
        ) => Record<string, unknown>;
        for (
          const [index, [name, issuer, title, color]] of scenario.entries()
        ) {
          const run = actual[index];
          const ctx = {
            viewer: issuer,
            utcDay: 1,
            issuer,
            time: handlerRuns[index].time,
          };
          state.profile = profiles.find((p) => p.principal === issuer)!;
          const option = state.options.find((o) => o.title === title);
          const invoke = poll(state, ctx)[name] as (
            event: unknown,
            context: unknown,
          ) => void;
          let fault: string | null = null;
          try {
            invoke({
              option,
              color,
              detail: { value: title },
              url: color,
              visit: state.visits[0],
            }, ctx);
          } catch (error) {
            if (!(error instanceof Error)) throw error;
            fault = error.message;
          }
          expect([index, name, run.fault]).toEqual([index, name, fault]);
          if (fault) expect(run.changes).toEqual([]);
          const plain = poll(state, ctx);
          const resolve = (value: unknown): unknown => {
            const { relation, id } = value as Ref;
            const key = rowId(id);
            const row = run.rows.find((r) =>
              r.relation === relation && r.id === key
            )!;
            const data: Record<string, unknown> = {};
            for (const [name, field] of Object.entries(fields(relation))) {
              const val = row.fields[field];
              if (val == null) continue;
              if (
                name === "profile" || name === "voter" || name === "option"
              ) data[name] = resolve(val);
              else if (name === "mark") {
                const mark = val as [number, number, number];
                data.mark = {
                  at: mark[0],
                  color: colors[mark[1]],
                  day: mark[2],
                };
              } else if (name === "votes") {
                data.votes = (val as [number, string, string, Ref][]).map(
                  (v) => ({
                    color: colors[v[0]],
                    name: v[1],
                    option: v[2],
                    voter: resolve(v[3]),
                  }),
                );
              } else data[name] = val;
            }
            return data;
          };
          const tally = (row: Fields) => ({
            green: row[0],
            marks: (row[1] as Ref[]).map(resolve),
            option: resolve(row[2]),
            red: row[3],
            yellow: row[4],
          });
          for (const [key, query] of Object.entries(exported)) {
            const values = run.queries[query];
            const projected = values.map(
              key === "ranked" || key === "tallies" ? tally : resolve,
            );
            const expected = Array.from(
              plain[key] as object[],
              (person) =>
                key === "people"
                  ? {
                    ...person,
                    issuer:
                      (person as { profile: { principal: string } }).profile
                        .principal,
                  }
                  : person,
            );
            expect({ index, key, projected }).toEqual({
              index,
              key,
              projected: expected,
            });
          }
          for (const [id, output] of plan.interface.outputs) {
            const key = output.name.current;
            const value = run.queries[plan.views.get(id)!.query][0][0];
            expect(
              value == null
                ? undefined
                : key === "winner"
                ? tally(value as Fields)
                : value,
            ).toEqual(plain[key]);
          }
          expect(
            render(
              plan,
              run,
              lock.handlers.active["entry#cast"],
              relationOptions,
              run.queries[exported.tallies],
              plain.joined === true,
            ),
          ).toEqual(jsx(fixtureView(plain)));
        }
      },
    });
  });

  it("withholds an unproven or mismatched profile before creating a statement", async () => {
    const { planBytes, step, rows, fields, user } = survey();
    const field = fields(user).profile;
    for (
      const evidence of [[], [{ represents_principal: { subject: "bob" } }], [{
        authored_by: { sender: "alice", message_id: null },
      }]]
    ) {
      const [run] = await runNativePlan<Run[]>({
        plan: planBytes.toHex(),
        rows: rows.map((row) =>
          row.relation === user
            ? { ...row, integrity: { [field]: evidence } }
            : row
        ),
        handlerRuns: [{ ...step("join", "alice", 0), bindings: undefined }],
      });
      expect(run.changes).toEqual([]);
      expect(run.fault).toBe("ReadRefused");
    }
  });
  it("matches the draft, submit, removal and reset controls in the plain view", async () => {
    const { planBytes, step, rows, fields, session, options } = survey();
    const detail = { detail: { value: "Soup" } };
    const runs = await runNativePlan<Run[]>({
      plan: planBytes.toHex(),
      rows,
      handlerRuns: [
        step("join", "alice", 0),
        step("setOptionDraft", "alice", 1, { 0: { 0: "Soup" } }),
        step("addOption", "alice", 2, { 0: { 0: "Soup" } }, "Soup"),
        step("chooseRemoval", "alice", 3, { 0: { created: "Soup" } }),
        step("confirmReset", "alice", 4),
        step("confirmReset", "alice", 5),
      ],
    });
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "LunchPoll",
      inputs: () => ({ args: [], eventContext: { issuer: "alice" } }),
      observe(exports) {
        type Item = { title: string };
        const state = {
          question: "Where should we eat?",
          profile: { name: "alice", principal: "alice" },
          people: collection<object>(),
          options: collection<Item>(),
          votes: collection<object>(),
          visits: collection<Item>(),
          optionDraft: "",
          confirmReset: false,
          removeTarget: undefined as Item | undefined,
        };
        const poll = exports.LunchPoll as (
          s: typeof state,
          ctx: { viewer: string; utcDay: number },
        ) => Record<string, unknown>;
        const view = () => poll(state, { viewer: "alice", utcDay: 1 });
        const find = (
          node: unknown,
          label: string,
        ): Record<string, unknown> | undefined => {
          if (Array.isArray(node)) {
            for (const child of node) {
              const found = find(child, label);
              if (found) return found;
            }
          } else if (node && typeof node === "object" && "props" in node) {
            const props = node.props as Record<string, unknown>;
            if (props["aria-label"] === label || props.children === label) {
              return props;
            }
            return find(props.children, label);
          }
        };
        const controls = [
          ["Join poll", "onClick"],
          ["Option title", "oncf-input"],
          ["Option title", "oncf-submit"],
          ["Remove option", "onClick"],
          ["Reset votes", "onClick"],
          ["Cancel reset", "onClick"],
        ] as const;
        for (const [index, [label, event]] of controls.entries()) {
          const invoke = find(fixtureView(view()), label)?.[event];
          if (typeof invoke !== "function") {
            throw new Error("Missing control " + label);
          }
          invoke(detail);
          const run = runs[index];
          expect(run.fault).toBeNull();
          const own = run.rows.find((r) =>
            r.relation === session && r.id === rowId(1)
          )!.fields;
          expect(own[fields(session).optionDraft]).toBe(state.optionDraft);
          expect(own[fields(session).confirmReset]).toBe(state.confirmReset);
          expect(own[fields(session).removeTarget] ?? undefined).toEqual(
            state.removeTarget
              ? { relation: options, id: runs[2].changes[0].create }
              : undefined,
          );
          expect(
            run.rows.filter((r) => r.relation === options).map((r) =>
              r.fields[fields(options).title]
            ),
          ).toEqual(state.options.map((o) => o.title));
        }
      },
    });
  });

  it("updates only the acting session's draft, removal target and confirmation", async () => {
    const { planBytes, step, rows, fields, session, options } = survey();
    const actual = await runNativePlan<Run[]>({
      plan: planBytes.toHex(),
      rows,
      handlerRuns: [
        step("join", "alice", 0),
        step("addOption", "alice", 1, { 0: { 0: "Soup" } }, "Soup"),
        step("setOptionDraft", "alice", 2, { 0: { 0: "Draft" } }),
        step("chooseRemoval", "alice", 3, { 0: { created: "Soup" } }),
        step("confirmReset", "alice", 4),
        step("chooseRemoval", "alice", 5),
        step("confirmReset", "alice", 6),
      ],
    });
    for (const run of actual) expect(run.fault).toBeNull();
    const { optionDraft, removeTarget, confirmReset } = fields(session);
    const sessions = (index: number) =>
      actual[index].rows.filter((r) => r.relation === session).map((r) =>
        r.fields
      );
    expect(sessions(4)[0][optionDraft]).toBe("Draft");
    expect(sessions(4)[0][removeTarget]).toEqual({
      relation: options,
      id: actual[1].changes[0].create,
    });
    expect(sessions(4)[0][confirmReset]).toBe(true);
    expect(sessions(6)[0][confirmReset]).toBe(false);
    expect(sessions(6)[0][removeTarget] ?? null).toBeNull();
    expect(sessions(6)[1]).toEqual(sessions(0)[1]);
  });
  it("trims visit 201 and orders all survivors by descending time in the committed query", async () => {
    const { plan, planBytes, step, rows, fields, visits } = survey();
    const { loggedBy, loggedAt, title, votes } = fields(visits);
    for (let id = 1; id <= 200; id++) {
      rows.push({
        relation: visits,
        id,
        fields: {
          [loggedBy]: "alice",
          [loggedAt]: id,
          [title]: String(id),
          [votes]: [],
        },
      });
    }
    const [, run] = await runNativePlan<Run[]>({
      plan: planBytes.toHex(),
      rows,
      handlerRuns: [
        step("join", "alice", 0),
        step("logVisit", "alice", 1, { 1: "Newest" }),
      ],
    });
    expect(run.fault).toBeNull();
    expect(run.changes.filter((c) => c.remove).length).toBe(1);
    expect(run.changes.filter((c) => c.move).length).toBe(199);
    const query =
      [...plan.interface.queries.values()].find((q) =>
        q.name.current === "visits"
      )!.query;
    const times = run.queries[query].map((value) =>
      run.rows.find((r) =>
        r.relation === visits && r.id === rowId((value as Ref).id)
      )!.fields[loggedAt]
    );
    runPlainProbe(createPatternProgram(files, entry), entry, {
      name: "LunchPoll",
      observe(exports) {
        const profile = { name: "alice", principal: "alice" };
        const visits = collection<
          {
            title: string;
            loggedAt: number;
            loggedBy: string;
            votes: unknown[];
          }
        >();
        for (let id = 1; id <= 200; id++) {
          visits.push({
            title: String(id),
            loggedAt: id,
            loggedBy: "alice",
            votes: [],
          });
        }
        const state = {
          profile,
          host: profile,
          people: [],
          options: [],
          votes: [],
          visits,
        };
        const ctx = {
          viewer: "alice",
          issuer: "alice",
          time: 86401,
          utcDay: 1,
        };
        const poll = exports.LunchPoll as (
          state: object,
          context: object,
        ) => { logVisit: (event: object, context: object) => void };
        poll(state, ctx).logVisit({ title: "Newest" }, ctx);
        expect(times).toEqual(visits.map((visit) => visit.loggedAt));
      },
    });
  });
});
