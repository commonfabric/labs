import { expect } from "@std/expect";
import { join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { type Board, load, save } from "./board.ts";
import { follow, reconnection, record } from "./follow.ts";
import { detailPage, topic } from "./test/pages.ts";
import { CfFailure } from "./session.ts";
import { discussion } from "./views.ts";

/** A board revision subscription that delivers once, then fails with `end`. */
function revisions(end?: Error) {
  let delivered = false;
  return new ReadableStream({
    pull(controller) {
      if (!delivered) controller.enqueue({ status: "first", edits: [] });
      else if (end) controller.error(end);
      delivered = true;
    },
  });
}

async function withBoard(run: (board: Board, seen: string) => Promise<void>) {
  const dir = await Deno.makeTempDir();
  try {
    await run(
      {
        address: topic,
        viewer: "did:key:alice",
        env: {},
        scope: "Alice",
        path: join(dir, "board"),
      },
      join(dir, "seen"),
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Opens, in turn, sessions whose subscriptions end with each of `ends`. */
function sessions(
  board: Board,
  ends: (Error | undefined)[],
  comments: string[][] = [],
) {
  let opened = 0;
  return {
    get opened() {
      return opened;
    },
    open: () => {
      const n = opened++;
      return {
        board,
        read: () => Promise.resolve(detailPage(comments[n] ?? [])),
        follow: () => revisions(ends[n]),
        [Symbol.asyncDispose]: () => Promise.resolve(),
      };
    },
  };
}

function closing(reason: string, retry_after_ms?: number) {
  return new CfFailure({ status: "closing", reason, retry_after_ms });
}

const unreachable = new CfFailure({
  status: "unreachable",
  message: "Connection refused",
});

describe("follow", () => {
  it("reports a comment made while the server restarted, on a new connection", async () => {
    await withBoard(async (board, seen) => {
      const connections = sessions(board, [closing("restart", 0)], [[], [
        "Hello",
      ]]);
      expect(await follow(connections.open, seen, ["7"])).toBe(
        "top/7 comment by Ben\nHello",
      );
      expect(connections.opened).toBe(2);
    });
  });
  it("stops at a closed connection that a new connection cannot fix", async () => {
    await withBoard(async (board, seen) => {
      const refused = closing("authority");
      const connections = sessions(board, [refused]);
      await expect(follow(connections.open, seen, ["7"])).rejects.toBe(refused);
      expect(connections.opened).toBe(1);
    });
  });
  it("waits at least as long as the server asks, and longer after each failed connection", () => {
    expect(reconnection(closing("restart", 1000), false, 0)).toBe(1000);
    expect(reconnection(closing("restart"), true, 0)).toBe(0);
    expect(reconnection(closing("restart"), true, 1)).toBe(1000);
    expect(reconnection(closing("expired"), true, 3)).toBe(4000);
    expect(reconnection(closing("restart", 1000), true, 20)).toBe(60_000);
    expect(
      reconnection(
        new CfFailure({
          status: "refused",
          reason: "unavailable",
          retry_after_ms: 1000,
        }),
        false,
        0,
      ),
    ).toBe(1000);
  });
  it("retries an unreachable server only once following has started", () => {
    expect(reconnection(unreachable, true, 0)).toBe(0);
    expect(reconnection(unreachable, true, 2)).toBe(2000);
    expect(reconnection(unreachable, false, 0)).toBeUndefined();
  });
  it("does not retry a failure that a new connection cannot fix", () => {
    for (
      const error of [
        closing("features"),
        closing("authority"),
        new CfFailure({ status: "refused", reason: "authentication" }),
        new CfFailure({ status: "usage", message: "Expected a string field" }),
        new Error("Missing Topic."),
      ]
    ) expect(reconnection(error, true, 1)).toBeUndefined();
  });
  it("replaces a seen file from an earlier version with the current baseline", async () => {
    await withBoard(async (board, seen) => {
      await save(seen, {
        board: topic,
        topics: { [topic]: { number: "7", comments: [{ body: "Old" }] } },
      });
      const current = await discussion({
        read: () => Promise.resolve(detailPage(["Hello"])),
      }, "7");
      await record(board, seen, [current], (was) => !was);
      expect(await load(seen)).toEqual({
        scope: "Alice",
        topics: { [topic]: current },
      });
    });
  });
  it("refuses an earlier version's seen file recorded for another signer", async () => {
    await withBoard(async (board, seen) => {
      const stored = { scope: "Bob", topics: { [topic]: { number: "7" } } };
      await save(seen, stored);
      const current = await discussion({
        read: () => Promise.resolve(detailPage()),
      }, "7");
      await expect(record(board, seen, [current], () => true)).rejects
        .toThrow("records Topics for another signer");
      expect(await load(seen)).toEqual(stored);
    });
  });
  it("leaves a file that is not a seen file unchanged and names it", async () => {
    await withBoard(async (board, seen) => {
      await Deno.writeTextFile(seen, "# Notes\n");
      const current = await discussion({
        read: () => Promise.resolve(detailPage()),
      }, "7");
      await expect(record(board, seen, [current], () => true)).rejects
        .toThrow(seen + " is not a seen file.");
      expect(await Deno.readTextFile(seen)).toBe("# Notes\n");
    });
  });
});
