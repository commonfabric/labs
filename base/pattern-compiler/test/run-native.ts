/** Runs the fixed authored cases as JavaScript and as verified engine plans. */

import { minOf } from "@commonfabric/collections/math";
import { assert, assertEquals } from "@std/assert";
import { fromFileUrl } from "@std/path";
import ts from "typescript";
import { compilePattern } from "../src/compile.ts";
import { parseFieldLock } from "../src/field-lock.ts";
import type { Lowering, PublicReferenceLookup } from "../src/lower.ts";

const [executable, wasmPath] = Deno.args;
assert(
  executable && Deno.args.length <= 2,
  "Pass the native engine executable and optionally WebAssembly",
);

type CoreExports = {
  memory: WebAssembly.Memory;
  alloc(length: number): number;
  evaluate(pointer: number, length: number): bigint;
  dealloc(pointer: number, length: number): void;
};
const wasm = wasmPath
  ? (await WebAssembly.instantiate(await Deno.readFile(wasmPath))).instance
    .exports as unknown as CoreExports
  : undefined;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function wasmEvaluate(input: Uint8Array) {
  assert(wasm);
  const pointer = wasm.alloc(input.length);
  assert(pointer);
  new Uint8Array(wasm.memory.buffer, pointer, input.length).set(input);
  const packed = wasm.evaluate(pointer, input.length);
  assert(packed);
  const start = Number(BigInt.asUintN(32, packed >> 32n));
  const length = Number(BigInt.asUintN(32, packed));
  const result = decoder.decode(
    new Uint8Array(wasm.memory.buffer, start, length),
  );
  wasm.dealloc(start, length);
  return result;
}

type Scalar = string | number | boolean | null;
type EventValue = Scalar | EventValue[] | { [key: string]: EventValue };
type Event = Record<string, EventValue>;
type Row = Record<string, Scalar>;
type Snapshot = Record<string, Record<string, Row>>;
type Effect = { table: string; key: string; row: Row | null };
type Pattern = (
  state: Record<string, unknown>,
  context: { viewer: string; utcDay: number },
) => Record<string, unknown>;
const MILLIS_PER_DAY = 86_400_000;
const FIRST_DAY = Date.UTC(2026, 11, 10);
type Play = readonly [
  actor: string,
  verb: string,
  args: Event,
  id?: string,
  dayOffset?: number,
];
type Fixture = {
  source: URL;
  tables: Record<
    string,
    "public" | "public-statement" | "self" | "self-relation" | "own-statement"
  >;
  events: readonly Play[];
  rollover?: boolean;
  canonicalRowOrder?: boolean;
  clock?: boolean;
};
type Request = {
  op: "initialize" | "event" | "read";
  actor: { id: string; role: "owner" | "writer" };
  id?: string;
  event?: string;
  time?: number | string | null;
  args?: Event;
};

class Refused extends Error {}

function byText(left: string, right: string): number {
  const a = Array.from(left, (part) => part.codePointAt(0)!);
  const b = Array.from(right, (part) => part.codePointAt(0)!);
  for (let index = 0; index < Math.min(a.length, b.length); ++index) {
    if (a[index] !== b[index]) return a[index] - b[index];
  }
  return a.length - b.length;
}

/** Supplies authoring primitives to only the fixed, repository-owned test sources. */
async function plain(fixture: Fixture, sourceModules: Record<string, string>) {
  const transpile = (source: string, fileName: string) =>
    ts.transpileModule(source, {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        jsx: ts.JsxEmit.React,
        target: ts.ScriptTarget.ESNext,
      },
      fileName,
    }).outputText;
  const javascript = transpile(
    await Deno.readTextFile(fixture.source),
    fromFileUrl(fixture.source),
  );
  const keys = new WeakMap<object, string>();
  const rowKey = (row: Row) => {
    const value = keys.get(row);
    assert(value !== undefined, "Each visible row has a host-assigned key");
    return value;
  };
  let requestId: string | undefined;
  let referenceLookup: PublicReferenceLookup | undefined;
  let searchLookup: {
    window: string;
    position: string;
    title: string;
    body: string;
  } | undefined;
  let itemRoute: "key" | "number" | undefined;
  let activityWindow: {
    window: string;
    position: string;
    output: string;
    clock?: string;
    clockRelation?: string;
    clockFields?: string[];
  } | undefined;
  let proseReferences: Lowering["publicItemProseReferences"];
  let childWindow: Lowering["publicItemChildWindow"];
  let editedWindow: Lowering["publicItemEditedWindow"];
  let webLinkInput: Lowering["webLinkInput"];
  let itemArchive: Lowering["publicItemArchive"];
  let recordLookup: Lowering["publicRecordLookup"];
  let textIndex: { relation: string; referenceField: string } | undefined;
  let mixedLayout:
    | { relation: string; columns: Record<string, string> }
    | undefined;
  const prototype = {
    rowKey,
    template: (callback: unknown) => callback,
    forwardChildPattern: () => undefined,
    compareRowKeys: (left: Row, right: Row) =>
      byText(rowKey(left), rowKey(right)),
    compareText: byText,
    compositeKey: (...parts: Scalar[]) => JSON.stringify(parts),
    requestId: () => {
      assert(requestId !== undefined, "Request identity is handler-only");
      return requestId;
    },
    require: (condition: boolean) => {
      if (!condition) throw new Refused();
    },
    seedRows: (seed: Snapshot) => seed,
    rollupBy: (
      rows: Row[],
      key: string,
      totals: string[],
      descending: string[],
      tie: string,
      inputLimit: number,
      outputLimit: number,
    ) => {
      assert(rows.length <= inputLimit);
      const groups = Map.groupBy(rows, (row) => {
        const name = row[key];
        assert(typeof name === "string");
        return name;
      });
      const results = Array.from(groups, ([name, members]) => {
        const values: Record<string, number> = { count: members.length };
        for (const column of totals) {
          values[column] = members.reduce(
            (sum, row) => sum + Number(row[column]),
            0,
          );
          assert(Number.isSafeInteger(values[column]));
        }
        return {
          name,
          values,
          first: minOf(members.map((row) => Number(row[tie]))),
        };
      });
      results.sort((a, b) => {
        for (const column of descending) {
          if (a.values[column] !== b.values[column]) {
            return b.values[column] - a.values[column];
          }
        }
        return a.first - b.first || byText(a.name, b.name);
      });
      return results.slice(0, outputLimit).map(({ name, values }) => ({
        $key: name,
        ...values,
      }));
    },
    mixedIssuerStorage: (relation: string, columns: Record<string, string>) => {
      assert(mixedLayout === undefined);
      mixedLayout = { relation, columns };
    },
    publicTextIndex: (relation: string, referenceField: string) => {
      assert(textIndex === undefined);
      textIndex = { relation, referenceField };
    },
    publicSearchLookup: (
      window: string,
      position: string,
      title: string,
      body: string,
    ) => {
      assert(searchLookup === undefined);
      searchLookup = { window, position, title, body };
    },
    publicItemRoute: (format: "key" | "number") => {
      assert(itemRoute === undefined);
      itemRoute = format;
    },
    publicActivityWindow: (
      window: string,
      position: string,
      output: string,
      clock?: string,
      clockRelation?: string,
      clockFields?: string[],
    ) => {
      assert(activityWindow === undefined);
      activityWindow = {
        window,
        position,
        output,
        ...(clock === undefined ? {} : { clock }),
        ...(clockRelation === undefined ? {} : { clockRelation }),
        ...(clockFields === undefined ? {} : { clockFields }),
      };
    },
    publicItemProseReferences: (
      window: string,
      number: string,
      title: string,
      body: string,
    ) => {
      assert(proseReferences === undefined);
      proseReferences = { window, number, title, body };
    },
    publicItemChildWindow: (
      relation: string,
      parent: string,
      order: string,
      retiredAt: string,
      output: string,
      collection: string,
      fields: string[],
      limit: number,
    ) => {
      assert(childWindow === undefined);
      childWindow = {
        relation,
        parent,
        order,
        retiredAt,
        output,
        collection,
        fields,
        limit,
      };
    },
    publicItemEditedWindow: (
      binding: NonNullable<Lowering["publicItemEditedWindow"]>,
    ) => {
      assert(editedWindow === undefined);
      editedWindow = binding;
    },
    webLinkInput: (
      verb: string,
      url: string,
      label: string,
      kind: string,
      kinds: string[],
    ) => {
      assert(webLinkInput === undefined);
      webLinkInput = { verb, url, label, kind, kinds };
    },
    publicItemArchive: (
      output: string,
      fields: string[],
      window?: string,
      summaryFields?: string[],
      protection?: "immutable",
    ) => {
      assert(itemArchive === undefined);
      itemArchive = { output, fields };
      if (window !== undefined && summaryFields !== undefined) {
        itemArchive.summary = { window, fields: summaryFields };
        if (protection) itemArchive.protection = protection;
      } else if (window === "immutable") {
        itemArchive.protection = window;
      }
    },
    publicRecordLookup: (
      window: string,
      fields: string[],
      details?: { ownership?: "issuer"; activity?: string },
    ) => {
      assert(recordLookup === undefined);
      recordLookup = { window, fields, ...details };
    },
    publicReferenceLookup: (
      window: string,
      links: string,
      sourceKey: string,
      targetKey: string,
      output: string,
      fields: string[],
    ) => {
      assert(referenceLookup === undefined);
      referenceLookup = { window, links, sourceKey, targetKey, output, fields };
    },
    countBy: (rows: Row[], field: string) => {
      const counts = new Map<string, number>();
      for (const row of rows) {
        const value = row[field];
        assert(typeof value === "string");
        counts.set(value, (counts.get(value) ?? 0) + 1);
      }
      return [...counts].sort(([left], [right]) => byText(left, right))
        .map(([key, count]) => ({ key, count }));
    },
  };
  const authoring = {
    UI: Symbol("ui"),
    pattern: (body: Pattern) => body,
    handler: <State>(
      body: (event: Event, state: State, context: { issuer: string }) => void,
    ) =>
    (state: State) =>
    (event: Event, context: { issuer: string }) => body(event, state, context),
  };
  const exports: { default?: Pattern; initial?: Snapshot } = {};
  // The build never runs source code. This fixed test evaluates its trusted fixtures.
  const dependencies = new Map<string, Record<string, unknown>>();
  function requireModule(specifier: string): unknown {
    if (specifier === "@commonfabric/pattern-language") return authoring;
    if (specifier === "@commonfabric/pattern-language/prototype") {
      return prototype;
    }
    assert(
      specifier.startsWith("./") &&
        Object.hasOwn(sourceModules, specifier.slice(2)),
    );
    const module = specifier.slice(2);
    const existing = dependencies.get(module);
    if (existing) return existing;
    const exports = {};
    dependencies.set(module, exports);
    new Function(
      "require",
      "exports",
      transpile(sourceModules[module], module),
    )(
      requireModule,
      exports,
    );
    return exports;
  }
  new Function("require", "exports", "Error", javascript)(
    requireModule,
    exports,
    Refused,
  );
  const pattern = exports.default;
  assert(pattern);
  let committed = structuredClone(exports.initial ?? {});
  const canRead = (table: string, actor: string, key: string, row: Row) => {
    const access = fixture.tables[table];
    return access === "self" || access === "self-relation"
      ? key === actor
      : access !== "own-statement" || row.issuer === actor;
  };
  const readRows = (table: string, source: Snapshot, actor: string) =>
    Object.fromEntries(
      Object.entries(source[table] ?? {}).filter(([key, row]) =>
        canRead(table, actor, key, row)
      ),
    );

  const state = (source: Snapshot, actor: string) =>
    Object.fromEntries(
      Object.entries(fixture.tables).map(([table, access]) => {
        const entries = Object.entries(readRows(table, source, actor));
        if (fixture.canonicalRowOrder) {
          entries.sort(([left], [right]) => byText(left, right));
        }
        const current = Object.fromEntries(
          entries.map(([key, row]) => {
            const visible = { ...row };
            keys.set(visible, key);
            return [key, visible];
          }),
        );
        const visible = Object.values(current);
        const updateVisible = (key: string, row?: Row) => {
          const prior = current[key];
          const index = prior ? visible.indexOf(prior) : -1;
          if (row && canRead(table, actor, key, row)) {
            const value = { ...row };
            keys.set(value, key);
            current[key] = value;
            if (index === -1) {
              visible[visible.length] = value;
              if (fixture.canonicalRowOrder) {
                visible.sort(prototype.compareRowKeys);
              }
            } else visible[index] = value;
          } else {
            delete current[key];
            if (index !== -1) visible.splice(index, 1);
          }
        };
        const putKey = (key: string, row: Row, when = true) => {
          if (!when) return;
          if (access === "self-relation" && key !== actor) throw new Refused();
          const stamped =
            access === "own-statement" || access === "public-statement"
              ? { ...row, issuer: actor }
              : { ...row };
          (source[table] ??= {})[key] = stamped;
          updateVisible(key, stamped);
        };
        if (access === "self") {
          return [table, {
            get: () => current[actor] ?? null,
            set: (row: Row) => putKey(actor, row),
          }];
        }
        return [
          table,
          Object.assign(visible, {
            find(predicate: (row: Row) => boolean) {
              const found = Array.prototype.find.call(visible, predicate) as
                | Row
                | undefined;
              if (!found) return undefined;
              const key = keys.get(found)!;
              const reference = new Proxy(found, {
                set(_row, field, value: Scalar) {
                  assert(
                    typeof field === "string" && Object.hasOwn(current, key),
                  );
                  putKey(key, { ...current[key], [field]: value });
                  return true;
                },
                get(_row, field) {
                  return Reflect.get(current[key] ?? found, field);
                },
              });
              keys.set(reference, key);
              return reference;
            },
            remove(row: Row) {
              const key = keys.get(row);
              if (
                key === undefined || !Object.hasOwn(current, key)
              ) throw new Refused();
              if (current[key].issuer !== actor) throw new Refused();
              delete source[table][key];
              updateVisible(key);
            },
            hasKey: (key: string) => Object.hasOwn(current, key),
            field: (key: string, field: string) =>
              current[key]?.[field] ?? null,
            putKey,
            deleteKey: (key: string, when = true) => {
              if (!when) return;
              if (
                access === "self-relation" && key !== actor
              ) throw new Refused();
              delete source[table]?.[key];
              updateVisible(key);
            },
            push: (row: Row) => {
              const key = JSON.stringify([actor, prototype.requestId()]);
              putKey(key, row);
              return visible.length;
            },
          }),
        ];
      }),
    );

  return {
    referenceLookup,
    recordLookup,
    itemRoute,
    activityWindow,
    proseReferences,
    childWindow,
    editedWindow,
    itemArchive,
    webLinkInput,
    searchLookup,
    textIndex,
    mixedLayout,
    event(actor: string, verb: string, args: Event, id: string, time: number) {
      const stage = structuredClone(committed);
      const bound = pattern(state(stage, actor), {
        viewer: actor,
        utcDay: Math.floor(time / MILLIS_PER_DAY),
      })[verb];
      assert(typeof bound === "function");
      requestId = id;
      try {
        bound(args, {
          issuer: actor,
          time,
          utcDay: Math.floor(time / MILLIS_PER_DAY),
        });
        committed = stage;
        return true;
      } catch (error) {
        if (!(error instanceof Refused)) throw error;
        return false;
      } finally {
        requestId = undefined;
      }
    },
    view(actor: string, time: number) {
      return Object.fromEntries(
        Object.entries(
          pattern(state(committed, actor), {
            viewer: actor,
            utcDay: Math.floor(time / MILLIS_PER_DAY),
          }),
        )
          .filter(([, part]) => typeof part !== "function"),
      );
    },
    rows(actor?: string) {
      return Object.fromEntries(
        Object.keys(fixture.tables).map((
          table,
        ) => [
          table,
          actor ? readRows(table, committed, actor) : committed[table] ?? {},
        ]),
      );
    },
  };
}

async function check(fixture: Fixture) {
  const lock = fixture.source.pathname.includes("/row-patterns/playable/")
    ? parseFieldLock(JSON.parse(
      await Deno.readTextFile(
        new URL(fixture.source.href.replace(/\.tsx?$/, ".lock.json")),
      ),
    ))
    : undefined;
  const compiled = compilePattern(fromFileUrl(fixture.source), lock);
  assert(compiled.ok, JSON.stringify(compiled));
  const plan = compiled.plan;
  assertEquals(
    Object.keys(fixture.tables).sort(),
    Object.keys(plan.tables).sort(),
  );
  const reference = await plain(fixture, compiled.sourceModules ?? {});
  assertEquals(reference.referenceLookup, compiled.publicReferenceLookup);
  assertEquals(reference.textIndex, compiled.publicTextIndex);
  assertEquals(reference.recordLookup, compiled.publicRecordLookup);
  assertEquals(reference.itemRoute, compiled.publicItemRoute);
  assertEquals(reference.activityWindow, compiled.publicActivityWindow);
  assertEquals(reference.proseReferences, compiled.publicItemProseReferences);
  assertEquals(reference.childWindow, compiled.publicItemChildWindow);
  assertEquals(reference.editedWindow, compiled.publicItemEditedWindow);
  assertEquals(reference.itemArchive, compiled.publicItemArchive);
  assertEquals(reference.webLinkInput, compiled.webLinkInput);
  assertEquals(reference.searchLookup, compiled.publicSearchLookup);
  assertEquals(reference.mixedLayout, compiled.mixedIssuerStorage);
  const snapshot: Snapshot = {};

  async function native(request: Request) {
    const child = new Deno.Command(executable, {
      stdin: "piped",
      stdout: "piped",
    }).spawn();
    const finished = child.output();
    const stdin = child.stdin.getWriter();
    const payload = JSON.stringify({ plan, snapshot, ...request });
    try {
      await stdin.write(encoder.encode(payload + "\n"));
    } finally {
      await stdin.close();
    }
    const output = await finished;
    assertEquals(output.code, 0);
    const serialized = decoder.decode(output.stdout).trimEnd();
    if (wasm) assertEquals(wasmEvaluate(encoder.encode(payload)), serialized);
    const reply = JSON.parse(serialized) as
      | {
        ok: true;
        patches: Effect[];
        snapshot: Snapshot;
        view: Record<string, unknown>;
      }
      | { ok: false; error: { code: string; message: string } };
    if (reply.ok) {
      for (const { table, key, row } of reply.patches) {
        const rows = snapshot[table] ??= {};
        if (row === null) delete rows[key];
        else rows[key] = row;
      }
    }
    return reply;
  }

  const tables = Object.keys(fixture.tables);
  const engineRows = (source: Snapshot) =>
    Object.fromEntries(tables.map((table) => [table, source[table] ?? {}]));
  if (fixture.clock) {
    const reader = { id: "ada", role: "writer" } as const;
    const before = await native({ op: "read", actor: reader });
    assert(!before.ok && before.error.code === "invalid_value");
    for (const time of [null, -1, Number.MAX_SAFE_INTEGER + 1]) {
      const reply = await native({ op: "read", actor: reader, time });
      assert(!reply.ok && reply.error.code === "invalid_value");
    }
    for (const time of ["0", 0.5]) {
      const reply = await native({ op: "read", actor: reader, time });
      assert(!reply.ok && reply.error.code === "invalid_request");
    }
    const unstamped = await native({
      op: "initialize",
      actor: { id: "fixture-owner", role: "owner" },
    });
    assert(!unstamped.ok && unstamped.error.code === "invalid_value");
    for (const time of [0, MILLIS_PER_DAY - 1, MILLIS_PER_DAY]) {
      const reply = await native({ op: "read", actor: reader, time });
      assert(reply.ok);
      assertEquals(reply.view, reference.view("ada", time));
    }
  }
  const initialized = await native({
    op: "initialize",
    actor: { id: "fixture-owner", role: "owner" },
    time: FIRST_DAY,
  });
  assert(initialized.ok, JSON.stringify(initialized));
  assertEquals(engineRows(snapshot), reference.rows());
  for (
    const [index, [actor, verb, args, givenId, dayOffset = 0]] of fixture.events
      .entries()
  ) {
    const id = givenId ?? `request-${index}`;
    const time = FIRST_DAY + dayOffset * MILLIS_PER_DAY + index;
    const expected = reference.event(actor, verb, args, id, time);
    const reply = await native({
      op: "event",
      actor: { id: actor, role: "writer" },
      id,
      event: verb,
      time,
      args,
    });
    assertEquals(
      reply.ok,
      expected,
      `${fixture.source.pathname} ${verb}: ${JSON.stringify(reply)}`,
    );
    if (!reply.ok) assertEquals(reply.error.code, "refused");
    assertEquals(engineRows(snapshot), reference.rows());
    for (const viewer of ["ada", "bea", "cy"]) {
      const read = await native({
        op: "read",
        actor: { id: viewer, role: "writer" },
        time,
      });
      assert(read.ok, JSON.stringify(read));
      assertEquals(
        read.view,
        reference.view(viewer, time),
        `${fixture.source.pathname} ${viewer}`,
      );
      assertEquals(engineRows(read.snapshot), reference.rows(viewer));
    }
  }
  if (fixture.rollover) {
    const time = FIRST_DAY + 2 * MILLIS_PER_DAY;
    const before = structuredClone(snapshot);
    const nextDay = await native({
      op: "read",
      actor: { id: "ada", role: "writer" },
      time,
    });
    assert(nextDay.ok, JSON.stringify(nextDay));
    assertEquals(nextDay.view, reference.view("ada", time));
    assertEquals(nextDay.view.ownVotes, []);
    assertEquals(nextDay.view.tallies, { red: [], green: [], yellow: [] });
    assertEquals(snapshot, before);
  }
  console.log(
    `${
      fixture.source.pathname.split("/").at(-1)
    }: native and plain agree for three viewers`,
  );
}

const catalog = JSON.parse(
  await Deno.readTextFile(
    new URL("../../../row-patterns/playable/catalog.json", import.meta.url),
  ),
) as { id: string; source?: string }[];
const playback = (name: string) => {
  const entry = catalog.find(({ id }) => id === name);
  assert(entry, `Missing authored source for ${name}`);
  return new URL(
    `../../../${entry.source ?? `row-patterns/playable/${name}.ts`}`,
    import.meta.url,
  );
};
const firstMessage = JSON.stringify(["ada", "open"]);
const firstComment = JSON.stringify(["ada", "comment"]);
const firstReply = JSON.stringify(["bea", "reply"]);
const firstRoom = "00000000-0000-4000-8000-000000000001";
const topics: Fixture = {
  source: playback("topics"),
  tables: {
    activityClocks: "public",
    numbers: "public",
    topics: "public-statement",
    references: "public-statement",
    comments: "public-statement",
    commentChanges: "public-statement",
    topicLinks: "public-statement",
  },
  events: [
    ["ada", "file", { title: "  ", body: "" }],
    ["ada", "file", { title: " First ", body: "  Text preserved  " }],
    ["bea", "file", { title: "Second", body: "" }],
    ["bea", "addReference", { sourceId: "[1]", targetId: "[2]" }],
    ["ada", "addReference", { sourceId: "[1]", targetId: "[3]" }],
    ["ada", "addReference", { sourceId: "[1]", targetId: "[2]" }],
    ["ada", "addReference", { sourceId: "[1]", targetId: "[2]" }],
    ["ada", "renameTopic", { topicId: "[1]", title: "Updated" }],
    ["ada", "renameTopic", { topicId: "[1]", title: "Updated" }],
    ["bea", "editTopicBody", { topicId: "[1]", body: "Other writer" }],
    ["ada", "editTopicBody", { topicId: "[1]", body: "Updated body" }],
    ["ada", "addComment", { topicId: "[1]", body: "Lunch?" }, "comment"],
    ["bea", "editComment", {
      topicId: "[1]",
      commentId: firstComment,
      body: "Peer",
    }],
    ["ada", "editComment", {
      topicId: "[1]",
      commentId: firstComment,
      body: "Later",
    }],
    ["ada", "retractComment", { topicId: "[1]", commentId: firstComment }],
    ["ada", "addLink", {
      topicId: "[1]",
      kind: "pr",
      url: "https://example.test/pr/1",
      label: "",
    }, "link"],
    ["bea", "retractLink", { topicId: "[1]", linkId: '["ada","link"]' }],
    ["ada", "retractLink", { topicId: "[2]", linkId: '["ada","link"]' }],
    ["ada", "retractLink", { topicId: "[1]", linkId: '["ada","link"]' }],
  ],
};

const fixtures: Fixture[] = [
  {
    source: new URL("./fixtures/route-labels.tsx", import.meta.url),
    tables: { rows: "public" },
    events: [
      ["alice", "label", {
        key: "north",
        text: " Dock A, , Dock B ",
        separator: ",",
        limit: 128,
      }],
      ["bob", "label", {
        key: "south",
        text: "　A🛶 🛶 B　",
        separator: "🛶",
        limit: -1,
      }],
      ["alice", "label", {
        key: "zero",
        text: ",A,",
        separator: ",",
        limit: 0,
      }],
      ["alice", "label", { key: "empty", text: "", separator: "", limit: 5 }],
      ["bob", "label", {
        key: "first",
        text: " A , B, C",
        separator: ",",
        limit: 1,
      }],
      ["carol", "label", {
        key: "北岸",
        text: "A B C",
        separator: "",
        limit: 5,
      }],
      ["alice", "label", {
        key: "wrapped",
        text: "A,B",
        separator: ",",
        limit: 4294967297,
      }],
    ],
  },
  {
    source: new URL("./fixtures/utf16-labels.tsx", import.meta.url),
    tables: { rows: "public" },
    events: [
      ["alice", "label", {
        key: "north",
        text: " Dock A, , Dock B ",
        separator: ",",
        limit: 128,
      }],
      ["bob", "label", {
        key: "south",
        text: "　A🛶 🛶 B　",
        separator: "🛶",
        limit: -1,
      }],
      ["alice", "label", {
        key: "zero",
        text: ",A,",
        separator: ",",
        limit: 0,
      }],
      ["alice", "label", { key: "empty", text: "", separator: "", limit: 5 }],
      ["bob", "label", {
        key: "first",
        text: " A , B, C",
        separator: ",",
        limit: 1,
      }],
      ["carol", "label", {
        key: "北岸",
        text: "A B C",
        separator: "",
        limit: 5,
      }],
      ["alice", "label", {
        key: "wrapped",
        text: "A,B",
        separator: ",",
        limit: 4294967297,
      }],
      ["alice", "label", {
        key: "astral",
        text: " A 🛶 B 𐐷 ",
        separator: "",
        limit: 128,
      }],
      ["alice", "label", { key: "pair", text: "🛶", separator: "", limit: 2 }],
    ],
  },
  {
    source: new URL("./fixtures/route-planning.tsx", import.meta.url),
    tables: { routes: "public" },
    events: [
      ["ada", "plan", {
        key: "north",
        minutes: 155,
        interval: 60,
        capacity: 4,
      }],
      ["bea", "plan", { key: "full", minutes: 30, interval: 0, capacity: 5 }],
      ["ada", "plan", {
        key: "negative",
        minutes: -20,
        interval: 50,
        capacity: 7,
      }],
      ["bea", "plan", { key: "empty", minutes: 0, interval: 0, capacity: 3 }],
    ],
  },
  {
    source: new URL("./fixtures/dispatch-transforms.tsx", import.meta.url),
    tables: { decisions: "public" },
    events: [
      ["ada", "dispatch", {
        id: "nothing",
        loads: [{ code: "A", units: 1 }],
        reserve: 2,
      }],
      ["bea", "dispatch", {
        id: "loads",
        loads: [
          { code: "   ", units: 0 },
          { code: " North ", units: 3 },
          { code: "East", units: 5 },
        ],
        reserve: 2,
      }],
      ["ada", "dispatch", {
        id: "empty-label",
        loads: [{ code: " ", units: 1 }],
        reserve: 0,
      }],
    ],
  },
  {
    source: new URL("./fixtures/dispatch-choices.ts", import.meta.url),
    tables: { parcels: "public", decisions: "public" },
    events: [
      ["ada", "dispatch", {
        key: "p1",
        id: "old",
        requested: "ready",
        next: "queued",
        alternate: "waiting",
        position: 0,
      }],
      ["bea", "dispatch", {
        key: "p1",
        id: "null",
        requested: "waiting",
        next: "ready",
        alternate: "waiting",
        position: 2,
      }],
      ["ada", "dispatch", {
        key: "p1",
        id: "negative",
        requested: "ready",
        next: "queued",
        alternate: "cancelled",
        position: -1,
      }],
      ["bea", "dispatch", {
        key: "p1",
        id: "blocked",
        requested: "missing",
        next: "cancelled",
        alternate: "ready",
        position: 1,
      }],
    ],
  },
  {
    source: new URL("./fixtures/dispatch-with-policy.ts", import.meta.url),
    tables: { parcels: "public" },
    events: [
      ["ada", "dispatch", { id: "cold", enabled: false, units: 10 }],
      ["bea", "dispatch", { id: "small", enabled: true, units: 1 }],
      ["bea", "dispatch", { id: "ready", enabled: true, units: 5 }],
    ],
  },
  {
    source: new URL("./fixtures/dispatch-membership.ts", import.meta.url),
    tables: { parcels: "public" },
    events: [
      ["ada", "queue", {
        key: "p1",
        filter: { states: ["queued"] },
      }],
      ["bea", "queue", {
        key: "p1",
        filter: { states: ["queued", "ready"], from: -1 },
      }],
      ["ada", "queue", {
        key: "p1",
        filter: { states: ["ready", "queued"], from: 1 },
      }],
      ["bea", "queue", {
        key: "p1",
        filter: { states: ["ready"], from: -99 },
      }],
      ["ada", "queue", {
        key: "p1",
        filter: { states: ["ready"], from: 99 },
      }],
      ["ada", "dispatch", {
        key: "p1",
        routes: [],
        embargoes: [],
      }],
      ["bea", "dispatch", {
        key: "p1",
        routes: [{ open: true, state: "ready", loads: [] }],
        embargoes: ["ready"],
      }],
      ["bea", "dispatch", {
        key: "p1",
        routes: [
          { open: false, state: "ready", loads: [] },
          {
            open: true,
            state: "ready",
            loads: [{ state: "queued", cleared: true }],
          },
          {
            open: true,
            state: "ready",
            loads: [{ state: "ready", cleared: true }],
          },
        ],
        embargoes: ["queued"],
      }],
      ["ada", "report", { key: "missing", filter: { states: [null] } }],
      ["bea", "report", {
        key: "present",
        filter: { states: [null], expected: null },
      }],
      ["ada", "report", {
        key: "empty",
        filter: { states: [], expected: "ready" },
      }],
    ],
  },
  {
    source: new URL("./fixtures/keyed-write-pair.ts", import.meta.url),
    tables: { rows: "public" },
    events: [
      ["ada", "record", {
        leftKey: "port",
        rightKey: "starboard",
        text: "Two distinct rows",
      }],
      ["bea", "record", {
        leftKey: "port",
        rightKey: "port",
        text: "One addressed row",
      }],
    ],
  },
  {
    source: new URL("./fixtures/stock-receipts.ts", import.meta.url),
    tables: { stock: "public", filings: "public" },
    events: [
      ["ada", "open", { sku: "pump", units: 4 }],
      ["ada", "receive", { id: "a", sku: "pump", units: -1, tentative: true }],
      ["ada", "receive", {
        id: "b",
        sku: "missing",
        units: 5,
        tentative: false,
      }],
      ["bea", "receive", { id: "c", sku: "pump", units: 2, tentative: false }],
      ["ada", "receive", {
        id: "bad",
        sku: "pump",
        units: -1,
        tentative: false,
      }],
    ],
  },
  {
    source: new URL("./fixtures/label-glyph.ts", import.meta.url),
    tables: { entries: "public" },
    events: [
      ["ada", "mark", {
        key: "leading",
        label: "\uFEFFA🙂B\u2029",
        position: 1,
      }],
      ["bea", "mark", { key: "trailing", label: " A🙂B ", position: 2 }],
      ["ada", "mark", { key: "space", label: " A\u0085", position: 1 }],
      ["bea", "mark", { key: "missing", label: " A ", position: 5 }],
    ],
  },
  {
    source: new URL("./fixtures/label-ranges.ts", import.meta.url),
    tables: { entries: "public" },
    events: [
      ["ada", "update", {
        key: "label",
        text: "A🙂B🙂C",
        marker: "🙂",
        start: 2,
        end: 2,
      }],
      ["bea", "update", {
        key: "label",
        text: "A🙂B🙂C",
        marker: "🙂",
        start: -3,
        end: -1,
      }],
      ["bea", "update", {
        key: "absent",
        text: "plain",
        marker: "x",
        start: 4,
        end: 2,
      }],
      ["ada", "update", {
        key: "trim",
        text: "\uFEFFa\u0085",
        marker: "",
        start: 1,
        end: 99,
      }],
    ],
  },
  {
    source: new URL("./fixtures/catalog-commands.ts", import.meta.url),
    tables: { stock: "public" },
    events: [
      ["ada", "file", { sku: "N", units: 2, memo: "keep" }],
      ["bea", "apply", { change: { kind: "recount", sku: "N", units: 8 } }],
      ["ada", "apply", { change: { kind: "label", sku: "N", memo: "new" } }],
      ["bea", "apply", { change: { kind: "recount", sku: "N", units: -1 } }],
    ],
  },
  {
    source: new URL("./fixtures/catalog-notes.ts", import.meta.url),
    tables: { stock: "public" },
    events: [
      ["ada", "file", { sku: "N", memo: "retain", limit: 5, checked: true }],
      ["bea", "annotate", { batch: { notes: [{ sku: "N" }] } }],
      ["bea", "annotate", {
        batch: {
          notes: [{ sku: "N", memo: null, limit: null, checked: null }],
        },
      }],
      ["ada", "annotate", {
        batch: { notes: [{ sku: "N", memo: "", limit: 0, checked: false }] },
      }],
    ],
  },
  {
    source: new URL("./fixtures/catalog-adjustments.ts", import.meta.url),
    tables: { stock: "public" },
    events: [
      ["ada", "file", { sku: "N", units: 2, memo: "keep" }],
      ["bea", "file", { sku: "P", units: 7, memo: "retain" }],
      ["bea", "apply", {
        batch: {
          changes: [
            { sku: "N", delta: -5 },
            { sku: "N", delta: 3 },
          ],
        },
      }],
      ["ada", "apply", {
        batch: {
          changes: [
            { sku: "P", delta: 1 },
            { sku: "missing", delta: 0 },
          ],
        },
      }],
      ["bea", "apply", {
        batch: {
          changes: [
            { sku: "N", delta: 3 },
            { sku: "N", delta: -5, memo: "" },
            { sku: "P", delta: 0 },
          ],
        },
      }],
    ],
  },
  {
    source: new URL("./fixtures/inventory-helpers.ts", import.meta.url),
    tables: { stock: "public", history: "public" },
    events: [
      ["ada", "seed", { key: "notebook", units: 4 }],
      ["bea", "restock", { key: "missing", movement: "absent", units: 10 }],
      ["ada", "ship", { key: "missing", movement: "absent-ship", units: 1 }],
      ["bea", "restock", { key: "notebook", movement: "add", units: 10 }],
      ["ada", "ship", { key: "notebook", movement: "refused", units: 11 }],
      ["ada", "ship", { key: "notebook", movement: "send", units: 3 }],
    ],
  },
  {
    source: new URL("./fixtures/parcel-queue.ts", import.meta.url),
    tables: { parcels: "public" },
    events: [
      ["ada", "file", { key: "parcel-1", destination: " " }],
      ["ada", "file", { key: "parcel-1", destination: "cancel" }],
      ["ada", "file", { key: "parcel-1", destination: "Oakland" }],
      ["bea", "retry", { key: "missing", additional: 9 }],
      ["bea", "retry", { key: "parcel-1", additional: 2 }],
      ["ada", "reroute", { key: "parcel-1", destination: "Berkeley" }],
      ["ada", "retry", { key: "parcel-1", additional: 1 }],
    ],
  },
  {
    source: new URL("./fixtures/warehouse-reset.ts", import.meta.url),
    tables: { bins: "public" },
    events: [
      ["ada", "putBin", { key: "a", aisle: "north", held: 14 }],
      ["bea", "putBin", { key: "b", aisle: "south", held: 20 }],
      ["ada", "putBin", { key: "z", aisle: "north", held: -1 }],
      ["bea", "clearHolds", { aisle: "north" }],
      ["bea", "putBin", { key: "z", aisle: "north", held: 5 }],
      ["ada", "clearHolds", { aisle: "north" }],
    ],
  },
  {
    source: new URL("./fixtures/stock-adjustment.ts", import.meta.url),
    tables: { stock: "public", history: "public" },
    events: [
      ["ada", "restock", { movement: "inbound-1", units: 10 }],
      ["bea", "restock", { movement: "refused", units: -1 }],
      ["bea", "restock", { movement: "inbound-2", units: 12 }],
    ],
  },
  {
    source: new URL("./fixtures/catalog-labels.ts", import.meta.url),
    tables: { labels: "public" },
    events: [
      ["ada", "put", { sku: "A", text: "SKU:😀✨", marker: "✨", end: 7 }],
      ["ada", "put", { sku: "B", text: "🚲shift", marker: "shift", end: 7 }],
      ["bea", "put", { sku: "C", text: "", marker: "", end: -2 }],
      ["bea", "put", { sku: "D", text: "Box 12", marker: "13", end: 100 }],
      ["ada", "put", { sku: "A", text: "SKU:ent", marker: "SKU:", end: 4 }],
      ["ada", "put", { sku: "E", text: "a🪴b", marker: "🪴", end: 2 }],
    ],
  },
  {
    source: new URL("./fixtures/shipment-status.ts", import.meta.url),
    tables: { shipments: "public" },
    events: [
      ["ada", "scan", { tracking: "package-d", marker: "loaded" }],
      ["bea", "scan", { tracking: "package-e", marker: " sorted " }],
      ["ada", "scan", { tracking: "package-d", marker: "delivered" }],
      ["bea", "scan", { tracking: "package-e", marker: "invalid" }],
      ["bea", "scan", { tracking: "package-e", marker: "remove" }],
      ["ada", "update", {
        tracking: "package-a",
        cancelled: false,
        delivered: false,
      }],
      ["bea", "update", {
        tracking: "package-b",
        cancelled: false,
        delivered: true,
      }],
      ["ada", "update", {
        tracking: "package-a",
        cancelled: true,
        delivered: false,
      }],
      ["bea", "update", {
        tracking: "package-c",
        cancelled: true,
        delivered: true,
      }],
    ],
  },
  {
    source: new URL(
      "../../../row-patterns/samples/line-prices.ts",
      import.meta.url,
    ),
    tables: { lines: "public" },
    events: [
      ["ada", "quote", {
        sku: "notebook",
        units: 3,
        unitCents: 175,
        discountCents: 20,
      }],
      ["bea", "quote", {
        sku: "credit",
        units: -2,
        unitCents: 75,
        discountCents: 5,
      }],
    ],
  },
  {
    source: new URL("./fixtures/clock-check.ts", import.meta.url),
    tables: { witnesses: "public" },
    events: [["ada", "sample", { day: 0, millis: 0 }]],
    clock: true,
  },
  {
    source: new URL("./fixtures/availability-notes.ts", import.meta.url),
    tables: { notes: "public-statement" },
    events: [
      ["ada", "post", { text: "Morning" }, "first"],
      ["ada", "post", { text: "Morning" }, "second"],
      ["bea", "retract", { key: JSON.stringify(["ada", "first"]) }],
      ["ada", "retract", { key: JSON.stringify(["ada", "first"]) }],
      ["ada", "retract", { key: JSON.stringify(["ada", "first"]) }],
    ],
  },
  {
    source: new URL("./fixtures/public-message-count.ts", import.meta.url),
    tables: { messages: "public-statement" },
    events: [["ada", "send", { text: "A" }], ["bea", "send", { text: "B" }]],
  },
  {
    source: new URL("./fixtures/private-drafts.ts", import.meta.url),
    tables: { drafts: "own-statement" },
    events: [["ada", "save", { text: "A" }], ["bea", "save", { text: "" }], [
      "bea",
      "save",
      { text: "B" },
    ]],
  },
  {
    source: playback("fabrichat"),
    tables: {
      composerDraft: "self",
      messages: "public-statement",
      reactions: "public-statement",
      messageEdits: "public-statement",
      mainReplies: "public-statement",
      replyPlacement: "self-relation",
    },
    events: [
      ["ada", "send", { text: "  " }],
      ["ada", "send", { text: "  Open thread  " }, "open"],
      ["bea", "reply", { rootId: "missing", text: "Lost" }],
      ["bea", "reply", { rootId: firstMessage, text: "Welcome" }, "reply"],
      ["ada", "reply", { rootId: firstReply, text: "Nested" }],
      ["bea", "setReplyPlacement", { alsoToMain: true }],
      ["bea", "postReply", {
        rootId: firstMessage,
        text: "Main conversation too",
        alsoToMain: true,
      }],
      ["ada", "postReply", {
        rootId: firstMessage,
        text: "Thread only",
        alsoToMain: false,
      }],
      ["ada", "setReaction", {
        messageId: firstMessage,
        emoji: "👍",
        present: true,
      }],
      ["bea", "setReaction", {
        messageId: firstMessage,
        emoji: "👍",
        present: false,
      }],
      ["bea", "setReaction", {
        messageId: firstReply,
        emoji: "🎉",
        present: true,
      }],
      ["ada", "setReaction", {
        messageId: firstMessage,
        emoji: "👍",
        present: false,
      }],
      ["bea", "setReaction", {
        messageId: firstReply,
        emoji: "text",
        present: true,
      }],
      ["bea", "editMessage", {
        messageId: firstMessage,
        text: "Another author's message",
      }],
      ["ada", "editMessage", {
        messageId: firstMessage,
        text: "  Updated thread  ",
      }],
      ["bea", "editMessage", { messageId: firstReply, text: "Updated reply" }],
      ["ada", "keepComposer", { text: "Same draft" }, "draft-one"],
      ["ada", "keepComposer", { text: "Same draft" }, "draft-two"],
      ["bea", "keepComposer", { text: "Other member" }, "draft-other"],
      ["ada", "sendComposer", { text: "Same draft", revision: "draft-one" }],
      ["ada", "sendComposer", { text: "Same draft", revision: "draft-two" }],
    ],
  },
  {
    source: playback("home"),
    tables: {
      rooms: "public",
      profiles: "self",
      namedProfiles: "own-statement",
      selectedProfiles: "self",
      activations: "self",
      privateRooms: "own-statement",
      favorites: "own-statement",
    },
    events: [
      ["ada", "editProfile", { name: " Ada ", bio: "Hello" }],
      ["bea", "editProfile", { name: "Bea", bio: "" }],
      ["ada", "addRoom", { title: "Design" }, firstRoom],
      ["ada", "addFavorite", { roomId: firstRoom }],
      ["ada", "addFavorite", { roomId: firstRoom }],
      ["bea", "addFavorite", { roomId: firstRoom }],
      ["bea", "addFavorite", { roomId: "general" }],
      ["ada", "removeFavorite", { roomId: firstRoom }],
      ["bea", "activateRoom", { roomId: firstRoom }],
      ["ada", "activateRoom", { roomId: firstRoom }],
      ["bea", "activateRoom", { roomId: "general" }],
    ],
  },
  topics,
  {
    source: playback("lunch_poll"),
    rollover: true,
    tables: {
      options: "public",
      roster: "public",
      hosts: "public",
      votes: "public-statement",
      periodVotes: "public-statement",
      periodRound: "public",
      visits: "public",
    },
    events: [
      ["ada", "cast", { optionId: "noodles", color: "red" }],
      ["ada", "join", { name: " Ada " }],
      ["bea", "join", { name: "Bea" }],
      ["ada", "cast", { optionId: "noodles", color: "red" }],
      ["bea", "cast", { optionId: "noodles", color: "yellow" }],
      ["ada", "cast", { optionId: "noodles", color: "green" }],
      ["ada", "cast", { optionId: "salad", color: "green" }],
      ["bea", "logVisit", { optionId: "noodles" }],
      ["ada", "logVisit", { optionId: "unknown" }],
      ["ada", "logVisit", { optionId: "noodles" }, "noodle-visit"],
      ["ada", "cast", { optionId: "noodles", color: "green" }],
      ["bea", "removeOption", { optionId: "noodles" }],
      ["ada", "removeOption", { optionId: "noodles" }],
      ["bea", "cast", { optionId: "noodles", color: "green" }],
      ["bea", "resetVotes", {}],
      ["ada", "resetVotes", {}],
      ["ada", "cast", { optionId: "salad", color: "green" }],
      ["ada", "logVisit", { optionId: "salad" }, "next-day-visit", 1],
      ["ada", "cast", { optionId: "salad", color: "green" }, undefined, 1],
      ["bea", "cast", { optionId: "salad", color: "yellow" }, undefined, 1],
      ["bea", "removeVisit", { visitId: "noodle-visit" }, undefined, 1],
      ["ada", "removeVisit", { visitId: "noodle-visit" }, undefined, 1],
    ],
  },
  {
    source: new URL(
      "../../../row-patterns/samples/route-board-captured.ts",
      import.meta.url,
    ),
    tables: {
      departures: "public",
      reminders: "own-statement",
      preferences: "self-relation",
    },
    events: [
      ["ada", "addDeparture", { route: "A", caption: "Default route" }],
      ["bea", "addDeparture", { route: "B", caption: "Alternate route" }],
      ["ada", "addReminder", { line: "A", caption: "Ada's default reminder" }],
      ["bea", "addReminder", { line: "A", caption: "Bea's default reminder" }],
      ["ada", "addReminder", {
        line: "B",
        caption: "Ada's alternate reminder",
      }],
      ["ada", "selectRoute", { route: "B" }],
      ["bea", "selectRoute", { route: "" }],
    ],
  },
  {
    source: new URL(
      "../../../row-patterns/samples/route-board-composite.ts",
      import.meta.url,
    ),
    tables: {
      departures: "public",
      reminders: "own-statement",
      preferences: "self-relation",
    },
    events: [
      ["ada", "addDeparture", {
        route: "A",
        service: 1,
        caption: "First train",
        expected: 1,
      }],
      ["ada", "addDeparture", {
        route: "A",
        service: 2,
        caption: "Different service",
        expected: 1,
      }],
      ["ada", "addDeparture", {
        route: "A",
        service: 1,
        caption: "Refused after staging",
        expected: 1,
      }],
      ["bea", "addDeparture", {
        route: "B",
        service: 2,
        caption: "Harbor",
        expected: 1,
      }],
      ["ada", "addReminder", { line: "A", service: 1, caption: "Ada's note" }],
      ["bea", "addReminder", { line: "A", service: 1, caption: "Bea's note" }],
      ["bea", "addReminder", {
        line: "B",
        service: 2,
        caption: "Bea at the harbor",
      }],
      ["bea", "selectRoute", { route: "B", service: 2 }],
      ["ada", "selectRoute", { route: "A", service: 0 }],
    ],
  },
  {
    source: new URL(
      "../../../row-patterns/samples/route-headline.ts",
      import.meta.url,
    ),
    canonicalRowOrder: true,
    tables: {
      departures: "public",
      reminders: "own-statement",
      preferences: "self-relation",
    },
    events: [
      ["ada", "recordDeparture", {
        key: "z",
        route: "A",
        caption: "Later by row key",
      }],
      ["bea", "recordDeparture", {
        key: "a",
        route: "A",
        caption: "First by row key",
      }],
      ["bea", "recordDeparture", {
        key: "b",
        route: "B",
        caption: "Alternate departure",
      }],
      ["ada", "recordReminder", {
        key: "z",
        route: "A",
        caption: "Ada's later reminder",
      }],
      ["ada", "recordReminder", {
        key: "a",
        route: "A",
        caption: "Ada's first reminder",
      }],
      ["bea", "recordReminder", {
        key: "a",
        route: "B",
        caption: "Bea's reminder",
      }],
      ["ada", "chooseRoute", { route: "A" }],
      ["bea", "chooseRoute", { route: "B" }],
      ["ada", "chooseRoute", { route: "missing" }],
    ],
  },
  {
    source: new URL(
      "../../../row-patterns/samples/thread-window.ts",
      import.meta.url,
    ),
    canonicalRowOrder: true,
    tables: {
      comments: "public",
      drafts: "own-statement",
      preferences: "self-relation",
    },
    events: [
      ["ada", "recordComment", {
        key: "z",
        topic: "A",
        body: "Second tie",
        postedAt: 1,
        removed: false,
      }],
      ["bea", "recordComment", {
        key: "a",
        topic: "A",
        body: "First tie",
        postedAt: 1,
        removed: false,
      }],
      ["ada", "recordComment", {
        key: "b",
        topic: "A",
        body: "Removed",
        postedAt: 0,
        removed: true,
      }],
      ["ada", "recordComment", {
        key: "c",
        topic: "B",
        body: "Unrelated topic",
        postedAt: 0,
        removed: false,
      }],
      ["ada", "recordDraft", {
        key: "a",
        topic: "A",
        body: "Early",
        postedAt: 1,
        removed: false,
      }],
      ["ada", "recordDraft", {
        key: "b",
        topic: "A",
        body: "Late",
        postedAt: 5,
        removed: false,
      }],
      ["bea", "recordDraft", {
        key: "a",
        topic: "A",
        body: "Private",
        postedAt: 6,
        removed: false,
      }],
      ["ada", "chooseTopic", { topic: "A" }],
      ["bea", "chooseTopic", { topic: "A" }],
      ["ada", "chooseTopic", { topic: "B" }],
      ["ada", "chooseTopic", { topic: "Missing" }],
    ],
  },
];

for (const fixture of fixtures) await check(fixture);
