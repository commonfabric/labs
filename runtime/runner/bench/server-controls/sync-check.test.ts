import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { syncCheck } from "./sync-check.ts";

describe("sync-check", () => {
  it("flushes and verifies fresh records on the selected filesystem", async () => {
    if (Deno.build.os !== "darwin" && Deno.build.os !== "linux") return;
    const directory = await Deno.makeTempDir();
    try {
      const result = await syncCheck(directory, 3);
      expect(result.call).toBe(
        Deno.build.os === "darwin" ? "fcntl(F_FULLFSYNC)" : "fdatasync",
      );
      expect(result.syncCalls).toBe(3);
      expect(result.times).toHaveLength(3);
      expect(result.times.every((time) => Number.isFinite(time) && time >= 0))
        .toBe(true);
      expect(result.powerLossVerified).toBe(false);
      for await (const entry of Deno.readDir(directory)) {
        throw new Error(`Probe left ${entry.name} behind`);
      }
    } finally {
      await Deno.remove(directory);
    }
  });
});
