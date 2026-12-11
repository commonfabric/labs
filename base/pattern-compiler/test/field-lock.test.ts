import {
  assert,
  assertEquals,
  assertNotEquals,
  assertRejects,
  assertThrows,
} from "@std/assert";
import { describe, it } from "@commonfabric/test-support/test";
import { fromFileUrl } from "@std/path";
import type { Plan } from "../src/lower.ts";
import { compileForDeclarationLock, compilePattern } from "../src/compile.ts";
import {
  addRelationLock,
  bindFieldLock,
  createFieldLock,
  evolveFieldLock,
  type FieldLock,
  FieldLockError,
  lockDeclarations,
  migrateLockedRows,
  parseFieldLock,
} from "../src/field-lock.ts";

const chat = new URL(
  "../../../row-patterns/playable/fabrichat.tsx",
  import.meta.url,
);
const lockFile = new URL(
  "../../../row-patterns/playable/fabrichat.lock.json",
  import.meta.url,
);

function messageFields(lock: FieldLock) {
  const messages = lock.relations.find(({ name }) => name === "messages");
  assert(messages);
  return messages.fields;
}

describe("field lock", () => {
  it("keeps inferred keyed write roles through reordering and sibling retirement", async () => {
    const original = new URL("./fixtures/keyed-write-pair.ts", import.meta.url);
    const source = await Deno.readTextFile(original);
    const left = "rows.putKey(event.leftKey, { text: event.text });";
    const right = "rows.putKey(event.rightKey, { text: event.text });";
    const fresh = compilePattern(fromFileUrl(original));
    assert(fresh.ok, JSON.stringify(fresh));
    const lock = await createFieldLock(fresh.plan, "keyed-pair");
    const [first, second] = fresh.plan.events.record;
    assert(first.op === "put" && second.op === "put");
    assert(first.caseSite && second.caseSite);
    assertNotEquals(first.caseSite, second.caseSite);
    const file = await Deno.makeTempFile({ suffix: ".ts" });
    try {
      await Deno.writeTextFile(
        file,
        source.replace(left + "\n  " + right, right + "\n  " + left),
      );
      const reordered = compilePattern(file, lock);
      assert(reordered.ok, JSON.stringify(reordered));
      assertEquals(reordered.plan.events.record, [second, first]);

      await Deno.writeTextFile(file, source.replace(right, ""));
      const retired = compileForDeclarationLock(file, lock);
      assert(retired.ok, JSON.stringify(retired));
      const trimmed = await lockDeclarations(retired.plan, lock);
      assertEquals(retired.plan.events.record, [first]);
      const active = trimmed.declarations?.find(({ path, retired }) =>
        path[0] === "write" && !retired
      );
      assertEquals(
        active,
        lock.declarations?.find(({ path }) => path[3] === first.caseSite),
      );
      const recompiled = compilePattern(file, trimmed);
      assert(recompiled.ok, JSON.stringify(recompiled));
      assertEquals(recompiled.plan.events.record, [first]);

      const legacyPlan = compilePattern(file);
      assert(legacyPlan.ok, JSON.stringify(legacyPlan));
      const legacy = await createFieldLock(
        legacyPlan.plan,
        "existing-keyed-site",
      );
      await Deno.writeTextFile(file, source);
      const ambiguous = compileForDeclarationLock(file, legacy);
      assert(!ambiguous.ok);
      assert(
        ambiguous.diagnostics[0].message.includes(
          "Keep the existing rows write unlabelled",
        ),
      );

      await Deno.writeTextFile(file, source.replace(right, "second: " + right));
      const extended = compileForDeclarationLock(file, legacy);
      assert(extended.ok, JSON.stringify(extended));
      const next = await lockDeclarations(extended.plan, legacy);
      assert(
        legacy.declarations?.every((site) =>
          next.declarations?.some((entry) =>
            entry.id === site.id && !entry.retired
          )
        ),
      );
      assertEquals(
        extended.plan.events.record[0],
        legacyPlan.plan.events.record[0],
      );

      await Deno.writeTextFile(file, source.replace(right, left));
      const indistinguishable = compilePattern(file);
      assert(!indistinguishable.ok);
      assert(
        indistinguishable.diagnostics[0].message.includes(
          "Label indistinguishable",
        ),
      );
    } finally {
      await Deno.remove(file);
    }
  });

  it("adds physical relation identities without changing declaration identities", async () => {
    const initial: Plan = {
      initial: {},
      tables: {
        topics: { fields: { title: "string" }, read: "all", write: "writer" },
      },
      events: {
        file: [{
          op: "put",
          table: "topics",
          key: "key",
          fields: { title: "Draft" },
        }],
      },
      view: { topics: { $: "rows", table: "topics" } },
    };
    const before = await createFieldLock(initial, "relation-addition");
    const next: Plan = {
      ...initial,
      tables: {
        ...initial.tables,
        comments: { fields: { body: "string" }, read: "all", write: "writer" },
        activity: {
          fields: { count: "integer" },
          read: "all",
          write: "writer",
        },
      },
      events: {
        ...initial.events,
        comment: [{
          op: "put",
          table: "comments",
          key: "comment",
          fields: { body: "Hello" },
        }],
      },
    };
    const added = await addRelationLock(next, before, "comments", "activity");
    assertEquals(added.revision, before.revision + 1);
    assertEquals(added.declarations, before.declarations);
    assertEquals(added.relations[0], before.relations[0]);
    const [, comments, activity] = added.relations;
    const expected = await createFieldLock(next, before.lineage);
    assertEquals(comments, expected.relations[1]);
    assertEquals(activity, expected.relations[2]);
    assertNotEquals(comments.fields[0].id, activity.fields[0].id);
    assertThrows(
      () => bindFieldLock(next, added),
      FieldLockError,
      "Explicitly update the lock",
    );
    const completed = await lockDeclarations(next, added);
    assertEquals(
      completed.declarations?.find((site) => site.path[1] === "file"),
      before.declarations?.find((site) => site.path[1] === "file"),
    );
    assertEquals(bindFieldLock(next, completed), next);
    for (
      const name of [
        "topics",
        "missing",
        "constructor",
        "toString",
        "__proto__",
      ]
    ) {
      await assertRejects(
        () => addRelationLock(next, before, name),
        FieldLockError,
        "Choose a newly declared relation",
      );
    }
  });

  it("preserves declaration IDs, records retirement, and never revives an old site", async () => {
    const lock = parseFieldLock(JSON.parse(await Deno.readTextFile(lockFile)));
    const baseline = compilePattern(fromFileUrl(chat), lock);
    assert(baseline.ok, JSON.stringify(baseline));
    const initial = await lockDeclarations(baseline.plan, lock);
    assertEquals(initial.declarations, lock.declarations);
    const moved = {
      ...baseline.plan,
      events: Object.fromEntries(
        Object.entries(baseline.plan.events).reverse(),
      ),
    };
    assertEquals(await lockDeclarations(moved, initial), initial);

    const retained = { ...moved.events };
    delete retained.reply;
    const reduced = { ...baseline.plan, events: retained };
    const retirement = await lockDeclarations(reduced, initial);
    const oldReply = initial.declarations?.find(({ path }) =>
      path[0] === "write" && path[1] === "reply"
    );
    assert(oldReply);
    assertEquals(
      retirement.declarations?.find(({ id }) => id === oldReply.id),
      {
        ...oldReply,
        retired: true,
      },
    );
    const restored = await lockDeclarations(baseline.plan, retirement);
    const newReply = restored.declarations?.find(({ path, retired }) =>
      !retired && path[0] === "write" && path[1] === "reply"
    );
    assert(newReply);
    assert(newReply.id !== oldReply.id);
  });

  it("keeps handler write identities when switch arms and grouped labels move", async () => {
    const fixture = new URL("./fixtures/shipment-status.ts", import.meta.url);
    const lock = parseFieldLock(
      JSON.parse(
        await Deno.readTextFile(
          new URL("./fixtures/shipment-status.lock.json", import.meta.url),
        ),
      ),
    );
    const original = await Deno.readTextFile(fixture);
    const grouped = original.indexOf('    case "loaded":');
    const delivered = original.indexOf('    case "delivered":', grouped);
    const remove = original.indexOf('    case "remove":', delivered);
    assert(grouped >= 0 && grouped < delivered && delivered < remove);
    const reordered = original.slice(0, grouped) +
      original.slice(delivered, remove) +
      original.slice(grouped, delivered).replace(
        'case "loaded":\n    case "sorted":',
        'case "sorted":\n    case "loaded":',
      ) +
      original.slice(remove);
    const file = await Deno.makeTempFile({ suffix: ".ts" });
    try {
      await Deno.writeTextFile(file, reordered);
      const moved = compilePattern(file, lock);
      assert(moved.ok, JSON.stringify(moved));
      assertEquals(await lockDeclarations(moved.plan, lock), lock);
      const writes = lock.declarations?.filter(({ path }) =>
        path[0] === "write"
      );
      assertEquals(writes?.map(({ path }) => path), [
        ["write", "update", "shipments"],
        ["write", "scan", "shipments", '[["delivered"]]'],
        ["write", "scan", "shipments", '[["loaded","sorted"]]'],
      ]);
    } finally {
      await Deno.remove(file);
    }
  });

  it("requires an explicit rename and preserves a populated column's physical name", async () => {
    const lock = parseFieldLock(JSON.parse(await Deno.readTextFile(lockFile)));
    const baseline = compilePattern(fromFileUrl(chat), lock);
    assert(baseline.ok, JSON.stringify(baseline));
    const source = await Deno.readTextFile(chat);
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await Deno.writeTextFile(file, source.replaceAll("sequence", "position"));
      const unlocked = compilePattern(file, lock);
      assert(!unlocked.ok);
      assertEquals(unlocked.diagnostics[0].code, "FieldLock");
      const renamed = await evolveFieldLock(lock, [
        {
          kind: "rename",
          relation: "messages",
          from: "sequence",
          to: "position",
        },
      ]);
      const result = compilePattern(file, renamed);
      assert(result.ok, JSON.stringify(result));
      assertEquals(result.plan, baseline.plan);
      assertEquals(result.collections, baseline.collections);
      const old = messageFields(lock).find((field) =>
        field.name === "sequence"
      );
      const next = messageFields(renamed).find((field) =>
        field.name === "position"
      );
      assert(old && next);
      assertEquals(next.id, old.id);
      assertEquals(next.storage, "sequence");
      const state = {
        ...Object.fromEntries(
          Object.keys(baseline.plan.tables).map((relation) => [relation, {}]),
        ),
        messages: {
          key: { issuer: "ada", replyTo: "", sequence: 2, text: "one" },
        },
      };
      assertEquals(migrateLockedRows(lock, renamed, state, {}).rows, state);
    } finally {
      await Deno.remove(file);
    }
  });

  it("keeps both sides of a grouped summary bound to stored field names", async () => {
    const source = new URL(
      "../../../row-patterns/samples/room-utilization.tsx",
      import.meta.url,
    );
    const baseline = compilePattern(fromFileUrl(source));
    assert(baseline.ok, JSON.stringify(baseline));
    const lock = await createFieldLock(baseline.plan, "grouped-summary");
    const renames = [
      { relation: "rooms", from: "code", to: "identifier" },
      { relation: "rooms", from: "name", to: "caption" },
      { relation: "reservations", from: "roomCode", to: "roomId" },
      { relation: "reservations", from: "seats", to: "places" },
    ] as const;
    const evolved = await evolveFieldLock(
      lock,
      renames.map((rename) => ({ kind: "rename", ...rename })),
    );
    let text = await Deno.readTextFile(source);
    for (const { from, to } of renames) {
      text = text.replaceAll(new RegExp(`\\b${from}\\b`, "g"), to);
    }
    // JSX names are part of the form contract, separate from the renamed row fields.
    text = text.replaceAll("caption=", "name=");
    const file = await Deno.makeTempFile({ suffix: ".tsx" });
    try {
      await Deno.writeTextFile(file, text);
      const result = compilePattern(file, evolved);
      assert(result.ok, JSON.stringify(result));
      assertEquals(result.plan.view, baseline.plan.view);
    } finally {
      await Deno.remove(file);
    }
  });

  it("adds a typed default, retires values, and never reissues a retired identity", async () => {
    const base = compilePattern(fromFileUrl(chat));
    assert(base.ok, JSON.stringify(base));
    const first = await createFieldLock(base.plan, "synthetic migration");
    const second = await evolveFieldLock(first, [
      { kind: "add", relation: "messages", field: "marked", type: "boolean" },
      { kind: "retire", relation: "messages", field: "replyTo" },
    ]);
    const third = await evolveFieldLock(second, [
      { kind: "add", relation: "messages", field: "replyTo", type: "string" },
    ]);
    const fresh = messageFields(third).find((field) =>
      field.name === "replyTo" && !field.retired
    );
    const retired = messageFields(third).find((field) =>
      field.name === "replyTo" && field.retired
    );
    const marked = messageFields(third).find((field) =>
      field.name === "marked"
    );
    assert(fresh && retired && marked);
    assertNotEquals(fresh.id, retired.id);
    assertNotEquals(fresh.storage, retired.storage);
    const firstRows = {
      messages: {
        key: { issuer: "ada", replyTo: "old-thread", sequence: 2, text: "one" },
      },
    };
    const migrated = migrateLockedRows(first, second, firstRows, {
      [marked.id]: false,
    });
    assertEquals(migrated.rows, {
      ...Object.fromEntries(
        Object.keys(base.plan.tables).map((relation) => [relation, {}]),
      ),
      messages: {
        key: { issuer: "ada", sequence: 2, text: "one", marked: false },
      },
    });
    assertEquals(migrated.retired, {
      ...Object.fromEntries(
        Object.keys(base.plan.tables).map((relation) => [relation, {}]),
      ),
      messages: { key: { replyTo: "old-thread" } },
    });
    const addedAgain = migrateLockedRows(second, third, migrated.rows, {
      [fresh.id]: "",
    });
    assertEquals(addedAgain.rows.messages.key[fresh.storage], "");
    assertEquals(firstRows.messages.key.replyTo, "old-thread");
    assertThrows(
      () => migrateLockedRows(first, second, firstRows, {}),
      FieldLockError,
      "Missing typed default",
    );
    assertThrows(
      () =>
        migrateLockedRows(
          first,
          { ...second, lineage: "other" },
          firstRows,
          {},
        ),
      FieldLockError,
      "does not extend",
    );
    const changed = structuredClone(second);
    messageFields(changed).find(({ name }) => name === "sequence")!.type =
      "string";
    assertThrows(
      () => migrateLockedRows(first, changed, firstRows, {}),
      FieldLockError,
      "historical field identity",
    );
  });
});
