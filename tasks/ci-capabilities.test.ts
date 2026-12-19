import { expect } from "@std/expect";
import { openCapabilities } from "@commonfabric/ci/capabilities";
import { describe, it } from "@commonfabric/test-support/test";
import { CAPABILITIES } from "./ci-capabilities.ts";

describe("ci capabilities", () => {
  it("declares only capabilities that are built on declared ones", () => {
    const declared = new Set<string>(CAPABILITIES.keys());
    for (const capability of CAPABILITIES.values()) {
      for (const need of capability.needs ?? []) {
        expect(
          [capability.id, declared.has(need)],
        ).toEqual([capability.id, true]);
      }
    }
  });

  it("holds one capability for every name a suite may ask for", () => {
    expect([...CAPABILITIES.keys()].toSorted()).toEqual([
      "browser",
      "cf",
      "deno",
      "fuse",
      "git-history",
      "github-api",
      "jq",
      "linux",
    ]);
  });

  it("says what every capability would export without opening one", async () => {
    const opened = await openCapabilities([...CAPABILITIES.keys()], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, CAPABILITIES);
    expect(opened.timings.length).toBe(CAPABILITIES.size);
    const every = opened.envFor([...CAPABILITIES.keys()]);
    expect(every.CF_LABS_ROOT).toBe(Deno.cwd());
    expect(every.PATH?.startsWith(`${Deno.cwd()}/bin`)).toBe(true);
    await opened.close();
  });
});
