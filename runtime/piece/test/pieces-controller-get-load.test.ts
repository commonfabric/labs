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
import { getMetaLink } from "../../runner/src/link-utils.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";
import { pieceId } from "../src/piece-id.ts";

const signer = await Identity.fromPassphrase("pieces controller get load");

const itemSchema = {
  type: "object",
  properties: {
    label: { type: "string" },
    detail: {
      type: "object",
      properties: { body: { type: "string" } },
      required: ["body"],
    },
  },
  required: ["label", "detail"],
} as const satisfies JSONSchema;

const argumentSchema = {
  type: "object",
  properties: {
    items: { type: "array", items: itemSchema },
    limit: { type: "number" },
  },
  required: ["items", "limit"],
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
  // A board a writer stored, whose result lists items that each link on to a
  // detail document, opened by a reader that holds none of it.

  let server: MemoryV2Server.Server;
  let writer: Runtime;
  let reader: Runtime;
  let readerPieces: PiecesController;
  let boardId: string;
  let detailIds: string[];
  let itemIds: string[];
  let argumentId: string;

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

    // Each item sits in a document of its own and links on to a detail
    // document, so the details are two links from the piece: a load of the
    // whole result reaches them, and nothing short of one does.
    const tx = writer.edit();
    const details = ["a", "b", "c"].map((label) => {
      const detail = writer.getCell(spaceDid, `detail ${label}`, undefined, tx);
      detail.setRaw({ body: `about ${label}` });
      return detail;
    });
    const items = ["a", "b", "c"].map((label, index) => {
      const item = writer.getCell(spaceDid, `item ${label}`, undefined, tx);
      item.setRaw({ label, detail: details[index].getAsLink() });
      return item;
    });
    expect((await tx.commit().settled).error).toBeUndefined();
    detailIds = details.map((detail) => detail.getAsNormalizedFullLink().id);
    itemIds = items.map((item) => item.getAsNormalizedFullLink().id);

    const { commonfabric } = createBuilder();
    const board = commonfabric.pattern(
      ({ items }: any) => ({ [NAME]: "Board", items }),
      argumentSchema,
      resultSchema,
    );
    const piece = await writerPieces.runPersistent(
      board,
      { items, limit: 3 },
      "get-load-board",
    );
    boardId = pieceId(piece)!;
    argumentId = getMetaLink(piece.asSchema(undefined), "argument")!.id;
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
    it("loads none of the documents the piece's result reaches through its items", async () => {
      await readerPieces.get(boardId, false);
      await reader.storageManager.synced();

      for (const id of detailIds) expect(arrived.has(id)).toBe(false);
    });

    it("loads the argument document and none of the documents it links to", async () => {
      await readerPieces.get(boardId, false);
      await reader.storageManager.synced();

      expect(arrived.has(argumentId)).toBe(true);
      for (const id of itemIds) expect(arrived.has(id)).toBe(false);
    });

    it("returns a controller whose read of one input loads no document behind the result", async () => {
      // The argument is found through a link in the piece's metadata, and a
      // read of metadata through a cell carrying the result schema starts a
      // load of the whole result.

      const controller = await readerPieces.get(boardId, false);
      expect(await controller.input.get(["limit"])).toBe(3);
      await reader.storageManager.synced();

      for (const id of itemIds) expect(arrived.has(id)).toBe(false);
      for (const id of detailIds) expect(arrived.has(id)).toBe(false);
    });

    it("returns a controller that reads the piece's name", async () => {
      const controller = await readerPieces.get(boardId, false);

      expect(controller.name()).toBe("Board");
    });

    it("returns a controller whose result read loads what it reads", async () => {
      const controller = await readerPieces.get(boardId, false);

      expect(await controller.result.get(["items"])).toEqual([
        { label: "a", detail: { body: "about a" } },
        { label: "b", detail: { body: "about b" } },
        { label: "c", detail: { body: "about c" } },
      ]);
    });
  });
});
