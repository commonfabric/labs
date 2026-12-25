import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { openCapabilities } from "@commonfabric/ci/capabilities";
import { describe, it } from "@commonfabric/test-support/test";
import { playwrightInstalled } from "../runtime/client/integration/playwright.ts";
import { CAPABILITIES } from "./ci-capabilities.ts";

/** The root of this checkout, wherever the tests run from. */
const ROOT = fromFileUrl(new URL("../", import.meta.url)).replace(/\/$/, "");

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
      root: ROOT,
      dryRun: true,
      workDir: "/nonexistent",
    }, CAPABILITIES);
    expect(opened.timings.length).toBe(CAPABILITIES.size);
    const every = opened.envFor([...CAPABILITIES.keys()]);
    expect(every.CF_LABS_ROOT).toBe(ROOT);
    // Each capability adds its own directories to the path.
    const paths = every.PATH?.split(":") ?? [];
    expect(paths).toContain(`${ROOT}/bin`);
    expect(paths).toContain(
      `${ROOT}/.github/row-binaryen/node_modules/.bin`,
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
      context: { root: ROOT, dryRun, workDir: "/none", exec },
    };
  };

  describe("cargo", () => {
    it("fetches the runtime's dependencies and points every build at one target directory and toolchain", async () => {
      const ran: [string, string | undefined][] = [];
      const exec = (
        command: string,
        args: readonly string[],
        options?: { cwd?: string },
      ) => {
        ran.push([[command, ...args].join(" "), options?.cwd]);
        return Promise.resolve(
          args[0] === "show"
            ? "1.93.0-x86_64-unknown-linux-gnu (overridden by rust-toolchain.toml)\n"
            : "",
        );
      };
      const opened = await CAPABILITIES.get("cargo")!.open({
        root: ROOT,
        dryRun: false,
        workDir: "/none",
        exec,
      });
      const core = `${ROOT}/runtime/core`;
      expect(ran.slice(-2)).toEqual([
        ["cargo fetch --locked", core],
        ["rustup show active-toolchain", core],
      ]);
      expect(opened.env).toEqual(expect.objectContaining({
        CARGO_TARGET_DIR: `${core}/target`,
        RUSTUP_TOOLCHAIN: "1.93.0-x86_64-unknown-linux-gnu",
      }));
      expect(opened.env).not.toHaveProperty("CARGO_PROFILE_DEV_DEBUG");
      expect(opened.env).not.toHaveProperty("CARGO_INCREMENTAL");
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
        `${ROOT}/.github/row-binaryen`,
      ]]);
      expect(
        opened.env.PATH?.startsWith(
          `${ROOT}/.github/row-binaryen/node_modules/.bin:`,
        ),
      ).toBe(true);
    });
  });

  describe("webkit", () => {
    const webkit = CAPABILITIES.get("webkit")!;

    it("returns what is missing where Playwright holds no WebKit", async () => {
      expect(await webkit.missing?.(machine(false).context)).toBe(
        playwrightInstalled("webkit")
          ? undefined
          : "Playwright's WebKit is not installed",
      );
    });

    const pinned = expect.stringMatching(/^playwright-core@[0-9.]+$/);
    const bound = ["timeout", "--kill-after=30", "240"];

    /** How the libraries that WebKit needs are installed. */
    const libraries = [
      "sudo",
      ...bound,
      "env",
      expect.stringMatching(/^PATH=/),
      "npx",
      "-y",
      pinned,
      "install-deps",
      "webkit",
    ];

    /** How WebKit itself is installed. */
    const download = [...bound, "npx", "-y", pinned, "install", "webkit"];

    it("installs the libraries and the WebKit of the Playwright the client pins", async () => {
      const { context, ran, where } = machine(false);
      const opened = await webkit.open(context);
      expect(opened.env).toEqual({});
      expect(ran).toEqual([libraries, download]);
      const client = `${ROOT}/runtime/client`;
      expect(where).toEqual([client, client]);
    });

    it("runs a command that fails again, and goes on once it succeeds", async () => {
      const { context, ran } = machine(false);
      let failures = 2;
      await webkit.open({
        ...context,
        exec: async (command, args, options) => {
          await context.exec(command, args, options);
          if (failures-- > 0) throw new Error("stalled");
          return "";
        },
      });
      expect(ran).toEqual([libraries, libraries, libraries, download]);
    });

    it("throws where a command fails three times", async () => {
      const { context, ran } = machine(true);
      await expect(webkit.open(context)).rejects.toThrow("sudo failed");
      expect(ran).toEqual([libraries, libraries, libraries]);
    });

    it("installs nothing in a dry run", async () => {
      const { context, ran } = machine(false, true);
      await webkit.open(context);
      expect(ran).toEqual([]);
    });
  });
});
