import { expect } from "@std/expect";
import { exists } from "@std/fs/exists";
import { fromFileUrl } from "@std/path";
import { openCapabilities } from "@commonfabric/ci/capabilities";
import { describe, it } from "@commonfabric/test-support/test";
import { playwrightInstalled } from "../runtime/client/integration/playwright.ts";
import { CAPABILITIES } from "./ci-capabilities.ts";

/** The root of this checkout, wherever the tests run from. */
const ROOT = fromFileUrl(new URL("../", import.meta.url)).replace(/\/$/, "");

/** The toolchain that `directory`'s own file pins, where it holds one. */
async function channelOf(directory: string): Promise<string | undefined> {
  const file = `${directory}/rust-toolchain.toml`;
  if (!await exists(file)) return undefined;
  return /^channel = "(.+)"$/m.exec(await Deno.readTextFile(file))?.[1];
}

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
    const showing: (boolean | undefined)[] = [];
    const exec = (
      command: string,
      args: readonly string[],
      options?: { cwd?: string; inheritOutput?: boolean },
    ) => {
      ran.push([command, ...args]);
      where.push(options?.cwd);
      showing.push(options?.inheritOutput);
      return fails
        ? Promise.reject(new Error(`${command} failed`))
        : Promise.resolve("");
    };
    return {
      ran,
      where,
      showing,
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

    it("asks for coverage tools only where a workspace pins its toolchain", async () => {
      const { context, ran, where } = machine(false);
      await CAPABILITIES.get("cargo")!.open(context);
      const asked = where.filter((_, i) => ran[i]!.includes("llvm-tools"));
      expect(asked).toContain(`${ROOT}/runtime/core`);
      for (const directory of asked) {
        expect(await channelOf(directory!)).toBeDefined();
      }
    });

    it("finds one toolchain pinned by every workspace", async () => {
      const pinned = await channelOf(`${ROOT}/runtime/core`);
      expect(pinned).toBeDefined();
      for (
        const workspace of [
          "base/ci/test/cargo/fixture",
          "runtime/client/integration/native",
        ]
      ) {
        expect(await channelOf(`${ROOT}/${workspace}`)).toBe(pinned);
      }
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
      `PATH=${Deno.env.get("PATH")}`,
      "sh",
      "-c",
      expect.stringMatching(
        /^dpkg --configure -a && npx -y playwright-core@[0-9.]+ install-deps webkit$/,
      ),
    ];

    /** How WebKit itself is installed. */
    const download = [...bound, "npx", "-y", pinned, "install", "webkit"];

    /** How the size of what `apt-get` fetched so far is asked for. */
    const size = ["du", "--summarize", "--bytes", "/var/cache/apt/archives"];

    /**
     * Opens the capability where the first `failures` runs of `failing` fail.
     * `sizes` are the answers about what `apt-get` fetched, before the first
     * try and after each that fails. The last one stays.
     */
    const openWith = (failing: string, failures: number, sizes = [4096]) => {
      const { context, ran, where, showing } = machine(false);
      let asked = 0;
      const opened = webkit.open({
        ...context,
        exec: async (command, args, options) => {
          if (args[0] === "du") {
            expect([command, ...args]).toEqual(["sudo", ...size]);
            return `${sizes[Math.min(asked++, sizes.length - 1)]}\t${
              size[3]
            }\n`;
          }
          await context.exec(command, args, options);
          if (command === failing && failures-- > 0) throw new Error("stalled");
          return "";
        },
      });
      return { opened, ran, where, showing };
    };

    it("installs the libraries and the WebKit of the Playwright the client pins, and shows their output", async () => {
      const { opened, ran, where, showing } = openWith("none", 0);
      expect((await opened).env).toEqual({});
      expect(ran).toEqual([libraries, download]);
      const client = `${ROOT}/runtime/client`;
      expect(where).toEqual([client, client]);
      expect(showing).toEqual([true, true]);
    });

    it("runs a command that fails again, and goes on once it succeeds", async () => {
      const first = openWith("sudo", 2);
      await first.opened;
      expect(first.ran).toEqual([libraries, libraries, libraries, download]);
      const second = openWith("timeout", 2);
      await second.opened;
      expect(second.ran).toEqual([libraries, download, download, download]);
    });

    it("goes on for as long as each try leaves more packages for the next", async () => {
      const slow = openWith("sudo", 5, [1, 2, 3, 4, 5, 6]);
      await slow.opened;
      expect(slow.ran).toEqual([...Array(6).fill(libraries), download]);
    });

    it("counts only the tries in a row that fetch nothing", async () => {
      const { opened, ran } = openWith("sudo", 99, [1, 1, 1, 2, 2, 2, 2]);
      await expect(opened).rejects.toThrow("could not install the libraries");
      expect(ran).toEqual(Array(6).fill(libraries));
    });

    it("throws where the size of what was fetched cannot be read", async () => {
      const { opened, ran } = openWith("none", 0, [NaN]);
      await expect(opened).rejects.toThrow("`du` printed no size");
      expect(ran).toEqual([]);
    });

    it("throws where a command fails three times, and says what it could not install", async () => {
      const first = openWith("sudo", 3);
      await expect(first.opened).rejects.toThrow(
        "could not install the libraries of WebKit: each of 3 tries failed " +
          "or took more than 240s and fetched nothing that the next one could " +
          "use, and what they said is in the log above: stalled",
      );
      expect(first.ran).toEqual([libraries, libraries, libraries]);
      const second = openWith("timeout", 3);
      await expect(second.opened).rejects.toThrow("could not install WebKit:");
      expect(second.ran).toEqual([libraries, download, download, download]);
    });

    it("installs nothing in a dry run", async () => {
      const { context, ran } = machine(false, true);
      await webkit.open(context);
      expect(ran).toEqual([]);
    });
  });
});
