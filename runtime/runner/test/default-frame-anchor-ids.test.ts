/**
 * A list of plain objects written outside any handler, lift or builtin, by
 * runtimes that each live for one write (a CLI, a daemon's startup sweep).
 * Each element becomes a document of its own, and the second runtime's new
 * element must not take the id the first runtime gave its element: under a
 * counter that restarts with every runtime, both mint the same id, so the
 * second write either overwrites the first element's document (when it holds
 * that document) or is refused for reading it as absent (when it does not).
 */

import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import type { JSONSchema } from "../src/builder/types.ts";
import { Runtime } from "../src/runtime.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const schema = {
  type: "array",
  items: {
    type: "object",
    properties: { name: { type: "string" } },
    required: ["name"],
  },
  default: [],
} as const satisfies JSONSchema;

type Row = { name: string };

describe("list elements a runtime's own frame writes", () => {
  let server: MemoryV2Server.Server | undefined;
  afterEach(async () => {
    await server?.close();
    server = undefined;
  });

  /** A fresh server, and a writer that opens one runtime per write, as a
   *  one-shot writer does. */
  const bench = async (name: string) => {
    const owner = await Identity.fromPassphrase(name);
    const shared = newSharedServer();
    server = shared;
    return async (
      update: (rows: readonly Row[]) => Row[],
      how: "set" | "push" = "set",
    ) => {
      const storageManager = EmulatedStorageManager.connectTo(shared, {
        as: owner,
      });
      const runtime = new Runtime({
        apiUrl: new URL(import.meta.url),
        storageManager,
      });
      try {
        const list = runtime.getCell(owner.did(), "list", schema);
        await list.sync();
        const result = await runtime.editWithRetry((tx) => {
          const rows = list.withTx(tx);
          if (how === "push") rows.push(...update([]));
          else rows.set(update(rows.get() ?? []));
        });
        await storageManager.synced();
        return {
          error: result.error?.message,
          names: (list.get() ?? []).map((row) => row.name),
        };
      } finally {
        await runtime.dispose();
        await storageManager.close();
      }
    };
  };
  const named = (...names: string[]) => names.map((name) => ({ name }));

  it("does not overwrite an element the list holds", async () => {
    const write = await bench("default-frame-anchor-ids-held");
    await write(() => named("a", "b", "c"));
    await write(() => named("only"));

    expect(await write((rows) => [...rows, ...named("x", "y")])).toEqual({
      error: undefined,
      names: ["only", "x", "y"],
    });
  });

  it("does not overwrite an element the list kept from an earlier write", async () => {
    const write = await bench("default-frame-anchor-ids-dropped");
    await write(() => named("a", "b", "c"));
    await write(() => named("p", "q"));
    await write((rows) => [rows[1]]);

    expect(await write((rows) => [...rows, ...named("x")])).toEqual({
      error: undefined,
      names: ["q", "x"],
    });
  });

  it("does not overwrite an element when a later runtime pushes", async () => {
    const write = await bench("default-frame-anchor-ids-push");
    await write(() => named("a", "b", "c"));
    await write(() => named("only"));

    expect(await write(() => named("x"), "push")).toEqual({
      error: undefined,
      names: ["only", "x"],
    });
  });
});
