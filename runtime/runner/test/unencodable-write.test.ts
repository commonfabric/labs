/**
 * A write holding a value the boundary codec cannot encode, committed with
 * server execution off, through the memory client and its in-process server.
 * The client refuses the commit as it encodes it, and each case checks that
 * the writer is refused once and told once, never run again for the same
 * refusal.
 */

import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { Cell } from "../src/cell.ts";
import { Runtime } from "../src/runtime.ts";
import { EventCommitRefusedError } from "../src/scheduler/backpressure.ts";
import { EmulatedStorageManager } from "../src/storage/v2-emulate.ts";
import { newSharedServer } from "./memory-v2-test-utils.ts";

const signer = await Identity.fromPassphrase("unencodable write");
const space = signer.did();

/** A record key one code point past the boundary codec's limit. */
const overlongKey = "k".repeat(1025);

/**
 * How many times a case lets a writer run before it stops writing. A writer
 * run again for the same refusal would run this many times, and the case
 * would end rather than run on.
 */
const RUN_BOUND = 20;

describe("unencodable-write", () => {
  let server: MemoryV2Server.Server;
  let storage: EmulatedStorageManager;
  let runtime: Runtime;
  let errors: Error[];

  beforeEach(() => {
    server = newSharedServer();
    storage = EmulatedStorageManager.connectTo(server, { as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
    });
    errors = [];
    runtime.scheduler.onError((error) => errors.push(error));
  });

  afterEach(async () => {
    await runtime.dispose({ closeStorage: false });
    await storage.close();
    await server.close();
  });

  /** Returns a cell named `name`, committed empty. */
  async function emptyCell<T>(name: string): Promise<Cell<T>> {
    const tx = runtime.edit();
    const cell = runtime.getCell<T>(space, name, undefined, tx);
    cell.set({} as T);
    const { error } = await tx.commit().settled;
    expect(error).toBeUndefined();
    return cell;
  }

  describe("a transaction", () => {
    const refused = {
      "a record key past the limit": {
        value: () => ({ [overlongKey]: 1 }),
        kind: "record-key-too-long",
      },
      "a registered symbol whose key is past the limit": {
        value: () => ({ s: Symbol.for("s".repeat(1025)) }),
        kind: "no-codec",
      },
    };

    for (const [what, { value, kind }] of Object.entries(refused)) {
      it(`settles with an \`UnencodableValueError\` whose \`code\` is the refusal's kind for a write holding ${what}`, async () => {
        const tx = runtime.edit();
        runtime.getCell<unknown>(space, "refused", undefined, tx).set(value());

        const { error } = await tx.commit().settled;

        expect(error?.name).toBe("UnencodableValueError");
        expect((error as { code?: unknown } | undefined)?.code).toBe(kind);
      });
    }

    it("commits a write holding a record key at the limit", async () => {
      const key = "k".repeat(1024);
      const tx = runtime.edit();
      const cell = runtime.getCell<Record<string, number>>(
        space,
        "at-limit",
        undefined,
        tx,
      );
      cell.set({ [key]: 1 });

      const { error } = await tx.commit().settled;

      expect(error).toBeUndefined();
      expect(cell.get()).toEqual({ [key]: 1 });
    });
  });

  describe("an event handler", () => {
    it("runs once for a write the codec refuses, and reports one `EventCommitRefusedError`", async () => {
      const target = await emptyCell<Record<string, number>>("handled");
      const stream = await emptyCell<number>("stream");
      let runs = 0;
      runtime.scheduler.addEventHandler((tx) => {
        runs++;
        if (runs <= RUN_BOUND) target.withTx(tx).set({ [overlongKey]: runs });
      }, stream.getAsNormalizedFullLink());

      runtime.scheduler.queueEvent(stream.getAsNormalizedFullLink(), 1);
      await runtime.scheduler.idleWithPendingCommits();
      await runtime.idle();

      expect(runs).toBe(1);
      expect(errors.length).toBe(1);
      expect(errors[0]).toBeInstanceOf(EventCommitRefusedError);
      const refused = errors[0] as EventCommitRefusedError;
      expect(refused.rejection).toBe("terminal");
      expect((refused.cause as { name?: string }).name).toBe(
        "UnencodableValueError",
      );
      expect(target.get()).toEqual({});
    });
  });

  describe("a reactive action", () => {
    it("runs once for a write the codec refuses to a target it reads, and reports one `UnencodableValueError`", async () => {
      // `set()` reads the target it writes, so the revert of the refused
      // write changes a value the action read.

      const target = await emptyCell<Record<string, number>>("read-derived");
      let runs = 0;
      runtime.scheduler.subscribe(
        (tx) => {
          runs++;
          if (runs > RUN_BOUND) return;
          target.withTx(tx).set({ [overlongKey]: runs });
        },
        { reads: [], shallowReads: [], writes: [] },
        { isEffect: true },
      );

      await runtime.scheduler.idleWithPendingCommits();
      await runtime.idle();

      expect(runs).toBe(1);
      expect(errors.map(({ name }) => name)).toEqual([
        "UnencodableValueError",
      ]);
      expect(target.get()).toEqual({});
    });

    it("runs once for a write the codec refuses, and reports one `UnencodableValueError`", async () => {
      // The action writes without reading what it writes, so the revert of
      // its refused write is no input change to it.

      const target = await emptyCell<Record<string, number>>("derived");
      let runs = 0;
      runtime.scheduler.subscribe(
        (tx) => {
          runs++;
          if (runs > RUN_BOUND) return;
          tx.writeValueOrThrow(target.getAsNormalizedFullLink(), {
            [overlongKey]: runs,
          });
        },
        { reads: [], shallowReads: [], writes: [] },
        { isEffect: true },
      );

      await runtime.scheduler.idleWithPendingCommits();
      await runtime.idle();

      expect(runs).toBe(1);
      expect(errors.map(({ name }) => name)).toEqual([
        "UnencodableValueError",
      ]);
      expect(target.get()).toEqual({});
    });
  });
});
