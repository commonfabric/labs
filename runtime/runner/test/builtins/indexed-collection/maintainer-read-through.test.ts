/**
 * Drives an `IndexedCollectionMaintainer` in a runtime that reads its space
 * from the store, as a serving runtime does: a document the replica does not
 * hold is read from the memory server's engine on first access. One runtime
 * declares a collection and adds a member over a session; a second, with the
 * read-through installed, maintains the collection and reads the member.
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type { SqliteDbRef } from "@commonfabric/memory/v2";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { defineIndexedCollections } from "../../../src/builtins/indexed-collection/definition.ts";
import { type Cell, CellImpl } from "../../../src/cell.ts";
import { engineReadThrough } from "../../../src/executor/engine-read-through.ts";
import { Runtime } from "../../../src/runtime.ts";
import type {
  MemorySpace,
  StorageNotification,
} from "../../../src/storage/interface.ts";
import { EmulatedStorageManager } from "../../../src/storage/v2-emulate.ts";
import { newSharedServer } from "../../memory-v2-test-utils.ts";

type Topic = { title: string };

describe("IndexedCollectionMaintainer over a store read-through", () => {
  let server: MemoryV2Server.Server;
  let space: MemorySpace;
  let db: SqliteDbRef;
  let writerStorage: EmulatedStorageManager;
  let writer: Runtime;
  let readerStorage: EmulatedStorageManager;
  let reader: Runtime;

  beforeEach(async () => {
    const signer = await Identity.fromPassphrase(
      `indexed-collection-read-through-${crypto.randomUUID()}`,
    );
    space = signer.did();
    server = newSharedServer({ subscriptionRefreshDelayMs: 0 });
    writerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    writer = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: writerStorage,
      indexedCollectionMaintenance: "own",
    });

    // The collection, and one member the writer's own maintenance has
    // brought its rows up to.
    const { tables, index } = defineIndexedCollections({
      topics: { columns: { title: "text" } },
    });
    const declaring = writer.edit();
    const handle = writer.getCell(space, "collection", undefined, declaring);
    db = {
      id: handle.getAsNormalizedFullLink().id.replace(/^of:/, ""),
      tables,
    };
    handle.setRawUntyped({ ...db, index });
    expect((await declaring.commit().settled).error).toBeUndefined();
    const adding = writer.edit();
    const topic = writer.getCell<Topic>(space, "topic-a", undefined, adding);
    topic.set({ title: "a" });
    new CellImpl(
      writer,
      adding,
      handle.getAsNormalizedFullLink(),
      false,
      undefined,
      "sqlite",
    ).add("topics", topic);
    expect((await adding.commit().settled).error).toBeUndefined();
    await writer.settled();

    readerStorage = EmulatedStorageManager.connectTo(server, { as: signer });
    readerStorage.installStoreReadThrough(
      space,
      engineReadThrough(await server.engineForSpace(space)),
    );
    reader = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: readerStorage,
      indexedCollectionMaintenance: "own",
    });
    const held = reader.getCell(space, "collection");
    await held.sync();
    reader.indexedCollections.register(held.getAsNormalizedFullLink(), db.id);
    await reader.settled();
  });

  afterEach(async () => {
    await reader?.dispose({ closeStorage: false });
    await readerStorage?.close();
    await writer?.dispose({ closeStorage: false });
    await writerStorage?.close();
    await server?.close();
  });

  function readerTopic(): Cell<Topic> {
    return reader.getCell<Topic>(space, "topic-a");
  }

  /**
   * Reads the member's document as a transaction of a serving runtime reads
   * one the replica does not hold: straight off the replica, which asks the
   * store.
   */
  function loadTopic(): unknown {
    return readerStorage.open(space).replica.getDocument!(
      readerTopic().getAsNormalizedFullLink().id,
    )?.value;
  }

  it("reports the first read of a document the replica does not hold as a pull", () => {
    const types: string[] = [];
    readerStorage.subscribe({
      next: (notification: StorageNotification) => {
        if (notification.type !== "reset") types.push(notification.type);
        return { done: false };
      },
    });

    expect(loadTopic()).toEqual({ title: "a" });
    expect(types).toEqual(["pull"]);
  });

  it("does not ask which members were read from a document a read loaded", async () => {
    const provider = readerStorage.open(space);
    const query = provider.sqliteQuery!.bind(provider);
    const asked: string[] = [];
    provider.sqliteQuery = (ref, sql, ...rest) => {
      asked.push(sql);
      return query(ref, sql, ...rest);
    };

    expect(loadTopic()).toEqual({ title: "a" });
    await reader.settled();

    expect(asked).toEqual([]);
  });

  it("re-reads a member whose document a later commit writes", async () => {
    expect(loadTopic()).toEqual({ title: "a" });
    await reader.settled();
    const renaming = reader.edit();
    readerTopic().withTx(renaming).key("title").set("renamed");
    expect((await renaming.commit().settled).error).toBeUndefined();
    await reader.settled();
    await writer.settled();

    const { rows } = await readerStorage.open(space).sqliteQuery!(
      db,
      "SELECT title FROM topics",
    );
    expect(rows).toEqual([{ title: "renamed" }]);
  });
});
