/**
 * The multi-runtime harness under an enforced access list, driving a piece
 * that lives in a space of its own.
 *
 * A manager piece in the harness's space creates each room in a new space,
 * which only the room's creator may reach. The guest session is granted the
 * harness's space and nothing else, so reading a room is a read of a space it
 * was never granted until the room's owner grants it. Under either
 * server-execution posture the storage server runs in `enforce` mode; with the
 * harness's default of `off`, the guest would read every room from the start.
 *
 * The harness starts from a closed SQLite database. Each Deno worker reaches
 * a fresh server process through a 50 ms round-trip socket proxy.
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import {
  MultiRuntimeHarness,
  type MultiRuntimeSession,
  type PieceAddress,
} from "./multi-runtime-harness.ts";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

const PROGRAM_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "space-access-multi-runtime",
  "main.tsx",
);
const ROOT_PATH = join(import.meta.dirname!, "..");

/** The gesture a room's `grant` stream requires, as a members surface gives. */
const CHANGE_ACCESS = { surface: "MembersSurface", action: "ChangeAccess" };

describe("space access across runtimes", () => {
  let harness: MultiRuntimeHarness;
  let owner: MultiRuntimeSession;
  let guest: MultiRuntimeSession;
  let ownedDatabasePath: string | undefined;

  beforeAll(async () => {
    let observedColdStart = false;
    harness = await MultiRuntimeHarness.create({
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
      sessions: ["space-access-owner", "space-access-guest"],
      coldFileServer: {
        onColdStart({
          databasePath,
          databaseBytes,
          openSpaces,
          openDatabaseFiles,
          seedServerPid,
          serverPid,
        }) {
          expect(seedServerPid).not.toBe(Deno.pid);
          expect(serverPid).not.toBe(Deno.pid);
          expect(serverPid).not.toBe(seedServerPid);
          expect(databasePath.endsWith(".sqlite")).toBe(true);
          expect(databaseBytes).toBeGreaterThan(0);
          expect(openSpaces).toEqual([]);
          if (Deno.build.os === "darwin" || Deno.build.os === "linux") {
            expect(openDatabaseFiles).toEqual([]);
          }
          observedColdStart = true;
          ownedDatabasePath = databasePath;
        },
      },
    });
    expect(observedColdStart).toBe(true);
    [owner, guest] = harness.sessions;
    await harness.settle();
  });

  afterAll(async () => {
    if (!harness) return;
    try {
      expect(() => harness.terminate()).toThrow(
        "Await dispose() for a harness with coldFileServer",
      );
    } finally {
      await harness.dispose();
    }
    if (ownedDatabasePath) {
      await expect(Deno.stat(ownedDatabasePath)).rejects.toThrow(
        Deno.errors.NotFound,
      );
    }
  });

  /**
   * Has the owner create a room titled `title`, and returns the address of
   * the room's piece, which lives in the room's own space.
   */
  async function createRoom(title: string): Promise<PieceAddress> {
    await owner.send("create", { title });
    await harness.settle();
    const rooms = await owner.read(["rooms"]) as { title: string }[];
    const index = rooms.findIndex((room) => room.title === title);
    expect(index).not.toBe(-1);
    return await owner.link(["rooms", index]);
  }

  /**
   * Has the owner grant the guest access to `room`, after checking that the
   * guest is refused before the grant. The guest's runtime retains that
   * refusal; with one connection per space the refused open closed the
   * connection the server's `session/admissible` hint would ride, so it
   * retries the space as its shell's Retry would.
   */
  async function grantGuest(room: PieceAddress): Promise<void> {
    await expect(guest.read(["title"], { piece: room })).rejects.toThrow(
      `lacks READ on space ${room.space}`,
    );
    await owner.send(
      "grant",
      { principal: guest.identity.did() },
      CHANGE_ACCESS,
      { piece: room },
    );
    await harness.settle();
    await guest.retrySpaceAccess(room.space);
  }

  it("throws on a non-member's read of a room in its own space", async () => {
    const room = await createRoom("Refused");

    expect(room.space).not.toBe(harness.spaceDid);
    expect(await owner.read(["title"], { piece: room })).toBe("Refused");
    await expect(guest.read(["title"], { piece: room })).rejects.toThrow(
      `lacks READ on space ${room.space}`,
    );
    // Opening it again asks admission once more, and the unchanged ACL still
    // refuses the guest.
    await expect(guest.read(["title"], { piece: room })).rejects.toThrow(
      `lacks READ on space ${room.space}`,
    );
  });

  it("returns a room to a member its owner granted", async () => {
    const room = await createRoom("Granted");
    await grantGuest(room);

    expect(await owner.read(["members"], { piece: room })).toEqual([
      guest.identity.did(),
    ]);
    expect(await guest.read(["title"], { piece: room })).toBe("Granted");
    expect(await guest.read(["members"], { piece: room })).toEqual([
      guest.identity.did(),
    ]);
  });

  it("clears a refused reader's refusal once its owner grants it, without the reader opening the room again", async () => {
    const room = await createRoom("Healed");
    await expect(guest.read(["title"], { piece: room })).rejects.toThrow(
      `lacks READ on space ${room.space}`,
    );
    expect(await guest.spaceRefused(room.space)).toBe(true);

    await owner.send(
      "grant",
      { principal: guest.identity.did() },
      CHANGE_ACCESS,
      { piece: room },
    );
    await harness.settle();
    expect(await guest.spaceRefused(room.space)).toBe(false);
  });

  it("throws on a read of a room after its owner revokes the reader", async () => {
    // The guest's runtime already holds the room when the revoke lands, so
    // the read that follows has data to return and nothing of its own that
    // fails.

    const room = await createRoom("Revoked");
    await grantGuest(room);
    expect(await guest.read(["title"], { piece: room })).toBe("Revoked");

    await owner.send(
      "revoke",
      { principal: guest.identity.did() },
      CHANGE_ACCESS,
      { piece: room },
    );
    await harness.settle();

    expect(await owner.read(["members"], { piece: room })).toEqual([]);
    await expect(guest.read(["title"], { piece: room })).rejects.toThrow(
      "memory session revoked: unauthorized",
    );
  });
});
