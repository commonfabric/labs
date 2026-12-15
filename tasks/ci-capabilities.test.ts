import { expect } from "@std/expect";
import { openCapabilities } from "@commonfabric/ci/capabilities";
import { describe, it } from "@commonfabric/test-support/test";
import {
  CACHE_DIR,
  CAPABILITIES,
  COMPILE_CACHE_FILE,
} from "./ci-capabilities.ts";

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
      "compile-cache",
      "deno",
      "fuse",
      "git-history",
      "github-api",
      "jq",
      "linux",
    ]);
  });

  it("keeps what it caches where the workflow's cache step looks", () => {
    expect(CACHE_DIR).toBe(".ci-cache");
    expect(COMPILE_CACHE_FILE.startsWith(`${CACHE_DIR}/`)).toBe(true);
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
    expect(every.CF_COMPILE_CACHE_FILE).toBe(
      `${Deno.cwd()}/${COMPILE_CACHE_FILE}`,
    );
    await opened.close();
  });
});

describe("the compile cache a lane hands the pattern suites", () => {
  it("makes the directory the workflow's cache step restores into", async () => {
    const root = await Deno.makeTempDir({ prefix: "compile-cache-" });
    try {
      const opened = await openCapabilities(["compile-cache"], {
        root,
        dryRun: false,
        workDir: root,
      }, CAPABILITIES);
      expect(opened.envFor(["compile-cache"]).CF_COMPILE_CACHE_FILE).toBe(
        `${root}/${COMPILE_CACHE_FILE}`,
      );
      expect((await Deno.stat(`${root}/${CACHE_DIR}/compile`)).isDirectory)
        .toBe(true);
      await opened.close();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("calls the coverage under it incomparable where the cache was not restored, and only there", async () => {
    const root = await Deno.makeTempDir({ prefix: "compile-cache-" });
    try {
      const cold = await openCapabilities(["compile-cache"], {
        root,
        dryRun: false,
        workDir: root,
      }, CAPABILITIES);
      await cold.close();
      expect(cold.incomparable).toEqual([
        { capability: "compile-cache", why: "cold" },
      ]);

      await Deno.writeTextFile(`${root}/${COMPILE_CACHE_FILE}`, "{}");
      const warm = await openCapabilities(["compile-cache"], {
        root,
        dryRun: false,
        workDir: root,
      }, CAPABILITIES);
      await warm.close();
      expect(warm.incomparable).toEqual([]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});
