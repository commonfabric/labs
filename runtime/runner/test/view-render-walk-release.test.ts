/**
 * What a render walk leaves behind. A serving runtime walks the whole
 * rendered tree of every viewing session and keeps a memo of the walk, so
 * what the memo holds, and what holds the memo, is held once per session for
 * as long as the session views the space.
 */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

describe("view-render-walk-release", () => {
  // Collection needs `--expose-gc`, which this package's test task does not
  // give, and one case needs the first walk a process makes, so the helper
  // runs in a process of its own, once for every case.
  let report: Promise<Record<string, unknown>> | undefined;
  const helperReport = () => {
    report ??= (async () => {
      const helper = new URL(
        "./view-render-walk-release-gc-helper.ts",
        import.meta.url,
      );
      // The Deno running this test, under the checked-in lockfile and frozen
      // resolution ("Tests that start Deno" in `docs/development/TESTING.md`).
      const output = await runDenoCommandWithTemporaryLock({
        root: fromFileUrl(new URL("../../../", import.meta.url)),
        args: (lockPath) => [
          "run",
          `--lock=${lockPath}`,
          "--frozen=true",
          "-A",
          "--v8-flags=--expose-gc",
          fromFileUrl(helper),
        ],
      });
      const stdout = new TextDecoder().decode(output.stdout);
      expect(
        output.success,
        `helper failed:\n${new TextDecoder().decode(output.stderr)}\n${stdout}`,
      ).toBe(true);
      // Loggers may write above the report; the report is the last line.
      const lines = stdout.trim().split("\n");
      return JSON.parse(lines[lines.length - 1]);
    })();
    return report;
  };

  it("lets the memo of a process's first walk be collected once nothing holds it", async () => {
    expect((await helperReport()).firstWalkCollected).toBe(true);
  });

  it("lets a walk's transactions be collected while the memo of the walk lives", async () => {
    const { walked, transactions, transactionsCollected } =
      await helperReport();
    expect(walked).toBeGreaterThan(0);
    expect(transactions).toBeGreaterThan(0);
    expect(transactionsCollected).toBe(true);
  });
});
