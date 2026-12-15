import { expect } from "@std/expect";
import * as path from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

describe("test-records-compact", () => {
  describe("as a program", () => {
    it("sets the exit status of the script", async () => {
      const root = path.fromFileUrl(new URL("..", import.meta.url));
      const run = (args: string[]) =>
        runDenoCommandWithTemporaryLock({
          root,
          args: (lockPath) => [
            "run",
            "--config",
            path.join(root, "deno.jsonc"),
            "--lock",
            lockPath,
            "--allow-read",
            "--allow-env",
            "--unstable-lazy-dynamic-imports",
            path.join(root, "tasks/ci.ts"),
            "records-compact",
            ...args,
          ],
          env: { TEST_RECORDS_GCS_TOKEN: "" },
        });
      const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

      const malformed = await run(["--mystery"]);
      expect(malformed.code).toBe(2);
      expect(decode(malformed.stderr)).toContain("unknown flag --mystery");

      const tokenless = await run([]);
      expect(tokenless.code).toBe(2);
      expect(decode(tokenless.stderr)).toContain(
        "TEST_RECORDS_GCS_TOKEN is not set.",
      );
      expect(decode(tokenless.stderr)).not.toContain("unknown flag");
    });
  });
});
