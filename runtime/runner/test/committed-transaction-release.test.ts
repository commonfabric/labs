import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

describe("committed-transaction-release", () => {
  // Collection needs `--expose-gc` and the real clock, which this package's
  // test task does not give, so the helper runs in a process of its own,
  // once for every case.
  let report: Promise<Record<string, Record<string, unknown>>> | undefined;
  const helperReport = () => {
    report ??= (async () => {
      const helper = new URL(
        "./committed-transaction-release-gc-helper.ts",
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

  it("lets a cell's transaction be collected once it commits, while the cell lives", async () => {
    expect((await helperReport()).made).toEqual({ collected: true, value: 1 });
  });

  it("lets the transaction of the frame a cell was made under be collected once it commits, while the cell lives", async () => {
    expect((await helperReport()).underFrame).toEqual({
      collected: true,
      value: 2,
    });
  });

  it("lets a cell's transaction be collected once it commits, while a query result taken from the cell before the commit lives", async () => {
    expect((await helperReport()).queried).toEqual({
      collected: true,
      value: 3,
    });
  });

  it("lets a cell's transaction be collected once it commits, while the cell and a query result taken through the transaction itself live", async () => {
    expect((await helperReport()).queriedRaw).toEqual({
      collected: true,
      value: 6,
      cellValue: 6,
    });
  });

  it("lets a handler's transaction be collected once it commits, while a cell the handler made lives", async () => {
    expect((await helperReport()).handled).toEqual({
      collected: true,
      value: 5,
    });
  });

  it("lets the transaction a serving runtime started a piece with a session-scoped argument in be collected once it commits, while the piece runs", async () => {
    expect((await helperReport()).scopedInput).toEqual({
      collected: true,
      running: true,
      value: { doubled: 6 },
    });
  });

  it("lets the transaction a piece and its result cell were made in be collected once it commits, while the piece runs", async () => {
    expect((await helperReport()).started).toEqual({
      collected: true,
      running: true,
      value: 4,
    });
  });
});
