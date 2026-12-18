import { expect } from "@std/expect";

import type { CommandExecutionResult, DriverEvent } from "../../src/types.ts";
import { startFakeCodexDriver } from "./fake-codex-app-server.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("CodexAppServerDriver", () => {
  describe("instance members", () => {
    describe("source", () => {
      it("reports that input can reach a running turn", async () => {
        const f = await startFakeCodexDriver();
        try {
          expect(f.driver.source.capabilities.midTurnInput).toBe(true);
        } finally {
          await f.stop();
        }
      });
    });

    describe("sendInput()", () => {
      it("steers the running turn with the input, naming that turn, and the prompt resolves when the steered turn completes", async () => {
        const f = await startFakeCodexDriver();
        try {
          const events: DriverEvent[] = [];
          const sent: Array<Promise<unknown>> = [];
          const result = await f.driver.prompt("thread-1", {
            text: "steer me",
          }, {
            onEvent: (event) => {
              events.push(event);
            },
            onCancellationReady: () => {
              sent.push(f.driver.sendInput("thread-1", { text: "go left" }));
            },
          });
          expect(await Promise.all(sent)).toEqual([{
            status: "succeeded",
            providerOperationId: "turn-1",
          }]);
          expect(result.status).toBe("succeeded");
          const steered = events.find((event) =>
            event.message?.id === "item-steer"
          );
          expect(
            (steered?.native as { params: { item: { content: unknown } } })
              .params.item.content,
          ).toEqual([{ type: "text", text: "go left", text_elements: [] }]);
        } finally {
          await f.stop();
        }
      });

      it("returns `unsupported` without asking Codex when the session has no running turn", async () => {
        const f = await startFakeCodexDriver();
        try {
          const sent = await f.driver.sendInput("thread-1", { text: "hello" });
          expect(sent.status).toBe("unsupported");
        } finally {
          await f.stop();
        }
      });

      it("returns a `steer-refused` failure carrying Codex's error when Codex refuses the steer, and leaves the turn running", async () => {
        const f = await startFakeCodexDriver();
        try {
          const sent: Array<Promise<unknown>> = [];
          const result = await f.driver.prompt("thread-1", {
            text: "refuse steer",
          }, {
            onCancellationReady: () => {
              sent.push(
                f.driver.sendInput("thread-1", { text: "go left" }).finally(
                  () => f.driver.cancel("thread-1"),
                ),
              );
            },
          });
          const [refused] = await Promise.all(sent) as Array<
            { status: string; error?: { code: string; message: string } }
          >;
          expect(refused.status).toBe("failed");
          expect(refused.error?.code).toBe("steer-refused");
          expect(refused.error?.message).toContain("no active turn to steer");
          expect(result.status).toBe("failed");
        } finally {
          await f.stop();
        }
      });

      it("returns a `steer-outcome-unknown` unknown outcome when Codex exits without answering the steer", async () => {
        const f = await startFakeCodexDriver();
        try {
          const sent: Array<Promise<CommandExecutionResult>> = [];
          const result = await f.driver.prompt("thread-1", {
            text: "die on steer",
          }, {
            onCancellationReady: () => {
              sent.push(f.driver.sendInput("thread-1", { text: "go left" }));
            },
          });
          const [steered] = await Promise.all(sent);
          expect(steered.status).toBe("unknown");
          expect(steered.error?.code).toBe("steer-outcome-unknown");
          expect(result.status).toBe("unknown");
        } finally {
          await f.stop();
        }
      });
    });
  });
});
