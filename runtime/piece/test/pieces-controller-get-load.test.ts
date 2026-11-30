import { expect } from "@std/expect";

import { createSession, Identity } from "@commonfabric/identity";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { type JSONSchema, NAME, Runtime } from "@commonfabric/runner";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { createBuilder } from "../../runner/src/builder/factory.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";
import { pieceId } from "../src/piece-id.ts";

const signer = await Identity.fromPassphrase("pieces controller get load");

const itemSchema = {
  type: "object",
  properties: { label: { type: "string" } },
  required: ["label"],
} as const satisfies JSONSchema;

const argumentSchema = {
  type: "object",
  properties: { items: { type: "array", items: itemSchema } },
  required: ["items"],
} as const satisfies JSONSchema;

const resultSchema = {
  type: "object",
  properties: {
    [NAME]: { type: "string" },
    items: { type: "array", items: itemSchema },
  },
  required: [NAME, "items"],
} as const satisfies JSONSchema;

describe("pieces-controller-get-load", () => {
  // A board a writer stored, whose result lists items that each sit in a
  // document of their own, opened by a reader that holds none of it.

  let server: MemoryV2Server.Server;
  let writer: Runtime;
  let reader: Runtime;
  let readerPieces: PiecesController;
  let boardId: string;
  let itemIds: string[];

  /** The ids of the documents the reader has received. */
  const arrived = new Set<string>();

  const newRuntime = (): Runtime =>
    new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: EmulatedStorageManager.connectTo(server, { as: signer }),
    });

  beforeEach(async () => {
    server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    writer = newRuntime();
    const spaceDid = await writer.createSpace();
    const writerPieces = new PiecesController(
      createSession({ identity: signer, spaceDid }),
      writer,
    );
    await writerPieces.synced();

    const tx = writer.edit();
    const items = ["a", "b", "c"].map((label) => {
      const item = writer.getCell(spaceDid, `item ${label}`, itemSchema, tx);
      item.set({ label });
      return item;
    });
    expect((await tx.commit().settled).error).toBeUndefined();
    itemIds = items.map((item) => item.getAsNormalizedFullLink().id);

    const { commonfabric } = createBuilder();
    const board = commonfabric.pattern(
      ({ items }: any) => ({ [NAME]: "Board", items }),
      argumentSchema,
      resultSchema,
    );
    const piece = await writerPieces.runPersistent(
      board,
      { items },
      "get-load-board",
    );
    boardId = pieceId(piece)!;
    await writer.idle();
    await writerPieces.synced();

    reader = newRuntime();
    arrived.clear();
    reader.storageManager.subscribe({
      next(notification) {
        if (notification.type !== "reset" && "changes" in notification) {
          for (const change of notification.changes) {
            arrived.add(change.address.id);
          }
        }
        return undefined;
      },
    });
    readerPieces = new PiecesController(
      createSession({ identity: signer, spaceDid }),
      reader,
    );
    await readerPieces.synced();
  });

  afterEach(async () => {
    await reader.dispose();
    await writer.dispose();
    await server.close();
  });

  describe("get()", () => {
    it("loads none of the documents the piece's result lists", async () => {
      await readerPieces.get(boardId, false);
      await reader.storageManager.synced();

      for (const id of itemIds) expect(arrived.has(id)).toBe(false);
    });

    it("returns a controller that reads the piece's name", async () => {
      const controller = await readerPieces.get(boardId, false);

      expect(controller.name()).toBe("Board");
    });

    it("returns a controller whose result read loads what it reads", async () => {
      const controller = await readerPieces.get(boardId, false);

      expect(await controller.result.get(["items"])).toEqual([
        { label: "a" },
        { label: "b" },
        { label: "c" },
      ]);
    });
  });
});
