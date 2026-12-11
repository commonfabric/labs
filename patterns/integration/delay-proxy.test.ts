/** Verifies network delay across processes and ACL enforcement after a restart. */

import { expect } from "@std/expect";
import { join, toFileUrl } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { DelayProxy, type TransportChunk } from "./delay-proxy.ts";
import {
  MultiRuntimeHarness,
  openSpaceFiles,
} from "./multi-runtime-harness.ts";

const ECHO = `
  const listener = Deno.listen({hostname: "127.0.0.1", port: 0});
  console.log(listener.addr.port);
  using peer = await listener.accept();
  listener.close();
  peer.setNoDelay(true);
  const data = new Uint8Array(1);
  if (await peer.read(data) !== 1) throw new Error("Missing ping");
  await peer.write(data);
  await peer.read(data);
`;

async function stopEcho(echo: Deno.ChildProcess): Promise<void> {
  try {
    echo.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  await echo.status;
}

describe("delay-proxy", () => {
  it("adds a 50 ms empty round trip across processes", async () => {
    const echo = new Deno.Command(Deno.execPath(), {
      args: ["eval", ECHO],
      stdout: "piped",
    }).spawn();
    try {
      const { value: port } = await echo.stdout
        .pipeThrough(new TextDecoderStream()).getReader().read();
      const chunks: TransportChunk[] = [];
      const observed = Promise.withResolvers<void>();
      await using proxy = DelayProxy.start(
        new URL(`tcp://127.0.0.1:${port!.trim()}`),
        {
          observe: (chunk) => {
            chunks.push(chunk);
            if (chunk.direction === "toClient") observed.resolve();
          },
        },
      );
      const start = performance.now();
      using socket = await Deno.connect({
        hostname: proxy.url.hostname,
        port: Number(proxy.url.port),
      });
      await socket.write(Uint8Array.of(42));
      const reply = new Uint8Array(1);
      expect(await socket.read(reply)).toBe(1);
      const elapsed = performance.now() - start;
      expect(reply[0]).toBe(42);
      // Local scheduling overhead can add up to 50 ms to the 50 ms RTT.
      expect(elapsed).toBeGreaterThanOrEqual(50);
      expect(elapsed).toBeLessThan(100);
      await observed.promise;
      expect(chunks.map(({ direction, bytes }) => [direction, bytes]))
        .toEqual([["toServer", 1], ["toClient", 1]]);
      for (const chunk of chunks) {
        expect(chunk.forwardedAt - chunk.receivedAt).toBeGreaterThanOrEqual(25);
      }
    } finally {
      await stopEcho(echo);
    }
  });

  it("opens a parked, file-backed space via the delayed ACL-enforced server", async () => {
    const directory = await Deno.makeTempDir();
    let harness: MultiRuntimeHarness | undefined;
    const rootPath = join(import.meta.dirname!, "..");
    const chunks: TransportChunk[] = [];
    let parkedPath: string | undefined;
    try {
      harness = await MultiRuntimeHarness.create({
        programPath: join(
          rootPath,
          "integration/fixtures/space-access-multi-runtime/main.tsx",
        ),
        rootPath,
        sessions: ["owner", "guest"].map((label) => ({
          label,
          cfc: { experimental: { serverExecution: false } },
        })),
        aclMode: "enforce",
        fileStore: toFileUrl(directory + "/"),
        parkedStart: {
          verified: (path) => {
            parkedPath = path;
            chunks.length = 0;
          },
        },
        socketDelay: { observe: (chunk) => chunks.push(chunk) },
      });
      const [owner, guest] = harness.sessions;
      expect(parkedPath).toBeDefined();
      expect(await openSpaceFiles(parkedPath!, Deno.pid)).toContain(parkedPath);
      expect(chunks.some((chunk) =>
        chunk.direction === "toServer" &&
        chunk.forwardedAt - chunk.receivedAt >= 25
      )).toBe(true);

      // Replay the existing space-access scenario's non-member refusal.
      await owner.send("create", { title: "Refused" });
      await harness.settle();
      const room = await owner.link(["rooms", 0]);
      expect(room.space).not.toBe(harness.spaceDid);
      expect(await owner.read(["title"], { piece: room })).toBe("Refused");
      await expect(guest.read(["title"], { piece: room })).rejects.toThrow(
        `lacks READ on space ${room.space}`,
      );
    } finally {
      try {
        await harness?.dispose();
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    }
  });
});
