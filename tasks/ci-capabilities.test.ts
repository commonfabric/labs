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
      "binaryen",
      "browser",
      "cargo",
      "cf",
      "deno",
      "fuse",
      "git-history",
      "github-api",
      "jq",
      "linux",
      "wasm-tools",
      "webkit",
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
    // Each capability adds its own directories to the path.
    const paths = every.PATH?.split(":") ?? [];
    expect(paths).toContain(`${Deno.cwd()}/bin`);
    expect(paths).toContain(
      `${Deno.cwd()}/.github/row-binaryen/node_modules/.bin`,
    );
    await opened.close();
  });

  /** A machine whose commands succeed unless `fails` says otherwise. */
  const machine = (fails: boolean, dryRun = false) => {
    const ran: string[][] = [];
    const where: (string | undefined)[] = [];
    const exec = (
      command: string,
      args: readonly string[],
      options?: { cwd?: string },
    ) => {
      ran.push([command, ...args]);
      where.push(options?.cwd);
      return fails
        ? Promise.reject(new Error(`${command} failed`))
        : Promise.resolve("");
    };
    return {
      ran,
      where,
      context: { root: Deno.cwd(), dryRun, workDir: "/none", exec },
    };
  };

  describe("cargo", () => {
    it("fetches the runtime's dependencies and points every build at one target directory", async () => {
      const { context, ran, where } = machine(false);
      const opened = await CAPABILITIES.get("cargo")!.open(context);
      expect(ran.at(-1)).toEqual(["cargo", "fetch", "--locked"]);
      expect(where.at(-1)).toBe(`${Deno.cwd()}/runtime/core`);
      expect(opened.env).toEqual(expect.objectContaining({
        CARGO_TARGET_DIR: `${Deno.cwd()}/runtime/core/target`,
        CARGO_PROFILE_DEV_DEBUG: "0",
        CARGO_INCREMENTAL: "0",
      }));
    });

    it("fetches nothing in a dry run", async () => {
      const { context, ran } = machine(false, true);
      await CAPABILITIES.get("cargo")!.open(context);
      expect(ran).toEqual([]);
    });
  });

  describe("wasm-tools", () => {
    const wasmTools = CAPABILITIES.get("wasm-tools")!;

    it("returns what is missing where the pinned wasm-tools is not on the path", async () => {
      expect(await wasmTools.missing?.(machine(true).context)).toContain(
        "cargo install --locked wasm-tools@",
      );
      expect(await wasmTools.missing?.(machine(false).context))
        .toBeUndefined();
    });

    it("installs the pinned wasm-tools for the lane and puts it on the path", async () => {
      const { context, ran } = machine(false);
      const opened = await wasmTools.open(context);
      expect(ran).toEqual([[
        "cargo",
        "install",
        "--locked",
        "--root",
        "/none/wasm-tools",
        expect.stringMatching(/^wasm-tools@[0-9.]+$/),
      ]]);
      expect(opened.env.PATH?.startsWith("/none/wasm-tools/bin:")).toBe(true);
    });
  });

  describe("binaryen", () => {
    const binaryen = CAPABILITIES.get("binaryen")!;

    it("returns what is missing where the pinned binaryen is not installed", async () => {
      expect(await binaryen.missing?.(machine(true).context)).toContain(
        "npm ci --prefix .github/row-binaryen",
      );
      expect(await binaryen.missing?.(machine(false).context)).toBeUndefined();
    });

    it("installs the pinned binaryen and puts its tools on the path", async () => {
      const { context, ran } = machine(false);
      const opened = await binaryen.open(context);
      expect(ran).toEqual([[
        "npm",
        "ci",
        "--ignore-scripts",
        "--prefix",
        `${Deno.cwd()}/.github/row-binaryen`,
      ]]);
      expect(
        opened.env.PATH?.startsWith(
          `${Deno.cwd()}/.github/row-binaryen/node_modules/.bin:`,
        ),
      ).toBe(true);
    });
  });

  describe("webkit", () => {
    const webkit = CAPABILITIES.get("webkit")!;

    it("returns what is missing where Playwright holds no WebKit", async () => {
      expect(await webkit.missing?.(machine(true).context, "linux")).toBe(
        "Playwright's WebKit is not installed",
      );
      const { context, ran } = machine(false);
      expect(await webkit.missing?.(context, "darwin")).toBeUndefined();
      expect(ran[0]?.at(-1)).toContain("$HOME/Library/Caches/ms-playwright");
    });

    it("installs the WebKit of the Playwright the client pins", async () => {
      const { context, ran } = machine(false);
      const opened = await webkit.open(context);
      expect(opened.env).toEqual({});
      expect(ran).toEqual([[
        "npx",
        "-y",
        expect.stringMatching(/^playwright-core@[0-9.]+$/),
        "install",
        "--with-deps",
        "webkit",
      ]]);
    });
  });
});
