import {
  assert,
  assertEquals,
  assertNotEquals,
  assertThrows,
} from "@std/assert";
import { describe, it } from "@commonfabric/test-support/test";
import { fromFileUrl } from "@std/path";
import { compilePattern } from "../src/compile.ts";
import {
  createFieldLock,
  evolveFieldLock,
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

describe("field lock", () => {
  it("preserves declaration IDs, records retirement, and never revives an old site", async () => {
    const lock = parseFieldLock(JSON.parse(await Deno.readTextFile(lockFile)));
    const baseline = compilePattern(fromFileUrl(chat), lock);
    assert(baseline.ok, JSON.stringify(baseline));
    const initial = await lockDeclarations(baseline.plan, lock);
    assertEquals(initial.declarations?.length, 5);
    const moved = {
      ...baseline.plan,
      events: {
        reply: baseline.plan.events.reply,
        send: baseline.plan.events.send,
      },
    };
    assertEquals(await lockDeclarations(moved, initial), initial);

    const reduced = { ...baseline.plan, events: { send: moved.events.send } };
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
      const old = lock.relations[0].fields.find((field) =>
        field.name === "sequence"
      );
      const next = renamed.relations[0].fields.find((field) =>
        field.name === "position"
      );
      assertEquals(next?.id, old?.id);
      assertEquals(next?.storage, "sequence");
      const state = {
        messages: {
          key: { issuer: "ada", replyTo: "", sequence: 2, text: "one" },
        },
      };
      assertEquals(migrateLockedRows(lock, renamed, state, {}).rows, state);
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
    const fresh = third.relations[0].fields.find((field) =>
      field.name === "replyTo" && !field.retired
    );
    const retired = third.relations[0].fields.find((field) =>
      field.name === "replyTo" && field.retired
    );
    const marked = third.relations[0].fields.find((field) =>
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
      messages: {
        key: { issuer: "ada", sequence: 2, text: "one", marked: false },
      },
    });
    assertEquals(migrated.retired, {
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
    changed.relations[0].fields.find(({ name }) => name === "sequence")!.type =
      "string";
    assertThrows(
      () => migrateLockedRows(first, changed, firstRows, {}),
      FieldLockError,
      "historical field identity",
    );
  });
});
