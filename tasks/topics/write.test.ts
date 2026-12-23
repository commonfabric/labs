import { expect } from "@std/expect";
import { join } from "@std/path";

import { z } from "zod";

import { describe, it } from "@commonfabric/test-support/test";

import { messageOf } from "./board.ts";
import { CfFailure } from "./session.ts";
import { detailPage, space, topic } from "./test/pages.ts";
import { write, WriteFailure } from "./write.ts";

const call = z.object({
  op: z.string(),
  event: z.string(),
  address: z.string().optional(),
});
type Call = z.infer<typeof call>;
type Answer = (call: Call) => Promise<{ status: string }>;

/**
 * Runs `run` with a function that comments on top/7 on one board, answering
 * the request with `answer`, and returns the invocation it reported and the
 * error it ended with.
 */
async function withBoard(
  run: (
    comment: (answer: Answer, invocation?: string) => Promise<{
      id: string;
      message: string;
      /** The invocation and outcome of a `WriteFailure`. */
      failure?: string[];
    }>,
  ) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  const board = {
    address: topic,
    env: {},
    scope: "Alice",
    path: join(dir, "board"),
  };
  try {
    await run(async (answer, invocation) => {
      let id = "";
      const posting = write(
        {
          board,
          read: () => Promise.resolve(detailPage()),
          request: (sent) => answer(call.parse(sent)),
        },
        { command: "comment", args: ["7", "Hello"], agent: "Ben", invocation },
        (reported) => {
          id = reported;
        },
      );
      await expect(posting).rejects.toThrow();
      const error = await posting.then(() => undefined, (error) => error);
      return {
        id,
        message: messageOf(error),
        failure: error instanceof WriteFailure
          ? [error.invocation, error.outcome]
          : undefined,
      };
    });
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

const reset = () =>
  Promise.reject(
    new CfFailure({ status: "unreachable", message: "Connection reset" }),
  );

describe("write", () => {
  it("names the invocation to check when the connection fails after dispatch", async () => {
    await withBoard(async (comment) => {
      const { id, message, failure } = await comment(reset);
      expect(failure).toEqual([id, "unknown"]);
      expect(message).toBe(
        "Cannot reach the board's server (Connection reset). The outcome of" +
          " invocation " + id + " is unknown. Run the same command with" +
          " --invocation " + id + " to check it.",
      );
    });
  });
  it("names the invocation to check when the receipt is not a committed event", async () => {
    await withBoard(async (comment) => {
      const { id, message } = await comment(() =>
        Promise.resolve({ status: "committed" })
      );
      expect(message).toContain(
        "cf returned an unexpected receipt. The outcome of invocation " + id +
          " is unknown.",
      );
    });
  });
  it("says a write the board refused did not commit", async () => {
    await withBoard(async (comment) => {
      const { id, message, failure } = await comment(() =>
        Promise.reject(
          new CfFailure({ status: "refused", class: "policy", detail: null }),
        )
      );
      expect(failure).toEqual([id, "not committed"]);
      expect(message).toContain(" Invocation " + id + " did not commit.");
      expect(message).not.toContain("--invocation");
    });
  });
  it("leaves the outcome open when the server refuses the session checking it", async () => {
    await withBoard(async (comment) => {
      const { id } = await comment(reset);
      const calls: Call[] = [];
      const { message } = await comment((sent) => {
        calls.push(sent);
        return Promise.reject(
          new CfFailure({ status: "refused", reason: "unavailable" }),
        );
      }, id);
      expect(calls).toEqual([{ op: "outcome", event: id }]);
      expect(message).toContain(
        " The outcome of invocation " + id + " is unknown. Run the same" +
          " command with --invocation " + id + " again later to check it.",
      );
    });
  });
  it("says a committed write whose read-back differs is not to be repeated", async () => {
    await withBoard(async (comment) => {
      const { id, message, failure } = await comment((sent) =>
        Promise.resolve({
          status: "committed",
          address: sent.address,
          client_event_id: sent.event,
          minted: [space + "b".repeat(64)],
        })
      );
      expect(failure).toEqual([id, "committed"]);
      expect(message).toBe(
        "Invocation " + id + " committed, but reading it back failed" +
          " (Expected change is absent.). Read the Topic with show instead of" +
          " writing again.",
      );
    });
  });
});
