import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { buildRetireIdentityCommand } from "../commands/piece.ts";
import type { retireIdentity } from "../lib/retire.ts";
import { withEnv } from "./utils.ts";

const ME = "did:key:z6MkrZ1r5XBFZjBU34qyD8fueMbMRkKw17BZaq2ivKFjnz2z";
const SPACE = "did:key:z6MkfsA32K8z7fPeCBRamrr3TYNT2sLJVr7TiMrJPxjY39PU";

/**
 * Runs `fn` with neither of the variables the command falls back to for its
 * required options set.
 */
function withoutOptionEnv(fn: () => Promise<void>): Promise<void> {
  return withEnv(
    "CF_IDENTITY",
    undefined,
    () => withEnv("CF_API_URL", undefined, fn),
  );
}

describe("buildRetireIdentityCommand()", () => {
  it("prints a line for each space it is told of, with the reason a space is kept", async () => {
    const calls: { identity: string; apiUrl: string; confirm: string }[] = [];
    const rendered: string[] = [];
    const retire: typeof retireIdentity = (config, confirm, report) => {
      calls.push({ identity: config.identity, apiUrl: config.apiUrl, confirm });
      report({ space: SPACE, outcome: "kept", reason: "it is shared" });
      report({ space: ME, outcome: "deleted" });
      return Promise.resolve();
    };

    await withoutOptionEnv(async () => {
      await buildRetireIdentityCommand({
        retireIdentity: retire,
        render: (value) => rendered.push(value),
      }).throwErrors().noExit().parse([
        "-i",
        "/keys/me.key",
        "-a",
        "http://toolshed.test",
        "--confirm",
        ME,
      ]);
    });

    expect(calls).toEqual([{
      identity: "/keys/me.key",
      apiUrl: "http://toolshed.test",
      confirm: ME,
    }]);
    expect(rendered).toEqual([
      `kept ${SPACE}: it is shared`,
      `deleted ${ME}`,
      "Only spaces nobody else can read were deleted. Every space anyone " +
      "else can read was kept, with what the identity wrote there, and so " +
      "was every space such a space records.",
    ]);
  });

  it("throws without `--confirm`, before it retires anything", async () => {
    let called = false;

    await withoutOptionEnv(async () => {
      await expect(
        buildRetireIdentityCommand({
          retireIdentity: () => {
            called = true;
            return Promise.resolve();
          },
          render: () => {},
        }).throwErrors().noExit().parse([
          "-i",
          "/keys/me.key",
          "-a",
          "http://toolshed.test",
        ]),
      ).rejects.toThrow(
        "Retiring an identity cannot be undone: --confirm <identity-DID> " +
          "has to name the identity's own DID.",
      );
    });

    expect(called).toBe(false);
  });
});
