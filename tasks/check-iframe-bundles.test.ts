import { expect } from "@std/expect";
import { parse as parseJsonc } from "@std/jsonc";
import { dirname, fromFileUrl, join } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { runBundleCheck } from "./check-iframe-bundles.ts";
import {
  bundleIframeGuest,
  collectGuestBundles,
} from "./iframe-guest-bundles.ts";

const REPO_ROOT = dirname(dirname(fromFileUrl(import.meta.url)));

/** A guest whose bundle differs from its source text, so a copy is wrong. */
const GUEST_SOURCE = `const greeting: string = "guest";
document.body.textContent = greeting;
`;

/**
 * Makes a patterns tree holding one iframe pattern, whose `guest.js` is the
 * bundle its `guest.ts` builds. Returns the tree and the pattern's paths.
 */
async function bundledTree(): Promise<{
  dir: string;
  guest: string;
  bundle: string;
}> {
  const dir = await Deno.makeTempDir({ prefix: "check-iframe-bundles-" });
  const pattern = join(dir, "examples", "iframe-greeting");
  await Deno.mkdir(pattern, { recursive: true });
  const guest = join(pattern, "guest.ts");
  const bundle = join(pattern, "guest.js");
  await Deno.writeTextFile(guest, GUEST_SOURCE);
  await Deno.writeFile(bundle, await bundleIframeGuest(guest));
  return { dir, guest, bundle };
}

/** Runs `body` over a fresh `bundledTree()`, and removes the tree afterward. */
async function withBundledTree(
  body: (tree: Awaited<ReturnType<typeof bundledTree>>) => Promise<void>,
): Promise<void> {
  const tree = await bundledTree();
  try {
    await body(tree);
  } finally {
    await Deno.remove(tree.dir, { recursive: true });
  }
}

/** Runs the script with `flags` and `args`, the way its deno tasks do. */
async function runScript(
  flags: string[],
  args: string[],
): Promise<{ code: number; out: string; err: string }> {
  const output = await runDenoCommandWithTemporaryLock({
    root: REPO_ROOT,
    args: (lockPath) => [
      "run",
      "--config",
      join(REPO_ROOT, "deno.jsonc"),
      "--lock",
      lockPath,
      ...flags,
      join(REPO_ROOT, "tasks/check-iframe-bundles.ts"),
      ...args,
    ],
  });
  const decoder = new TextDecoder();
  return {
    code: output.code,
    out: decoder.decode(output.stdout),
    err: decoder.decode(output.stderr),
  };
}

/** The permissions the `check-iframe-bundles` task grants. */
const CHECK_FLAGS = ["--allow-read", `--allow-run=${Deno.execPath()}`];

describe("check-iframe-bundles", () => {
  describe("collectGuestBundles()", () => {
    it("pairs each bundle in an iframe pattern with the one guest source beside it", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        const tsx = join(dir, "showcase", "iframe-react", "guest.tsx");
        await Deno.mkdir(dirname(tsx), { recursive: true });
        await Deno.writeTextFile(tsx, "export {};\n");
        await Deno.writeTextFile(join(dirname(tsx), "guest.js"), "");

        expect(await collectGuestBundles(dir)).toEqual([
          { bundle, source: guest },
          { bundle: join(dirname(tsx), "guest.js"), source: tsx },
        ]);
      });
    });

    it("leaves out a `guest.js` outside an iframe pattern, and the baselines", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        for (const at of ["examples/board", "baselines/examples/iframe-x"]) {
          await Deno.mkdir(join(dir, at), { recursive: true });
          await Deno.writeTextFile(join(dir, at, "guest.ts"), "export {};\n");
          await Deno.writeTextFile(join(dir, at, "guest.js"), "");
        }

        expect(await collectGuestBundles(dir)).toEqual([
          { bundle, source: guest },
        ]);
      });
    });

    it("returns no source for a bundle beside neither or both guest sources", async () => {
      await withBundledTree(async ({ dir, guest }) => {
        const lone = join(dir, "examples", "iframe-lone", "guest.js");
        await Deno.mkdir(dirname(lone), { recursive: true });
        await Deno.writeTextFile(lone, "");
        await Deno.writeTextFile(join(dirname(guest), "guest.tsx"), "");

        expect(await collectGuestBundles(dir)).toEqual([
          { bundle: join(dirname(guest), "guest.js"), source: undefined },
          { bundle: lone, source: undefined },
        ]);
      });
    });
  });

  describe("runBundleCheck()", () => {
    it("checks compiled guests outside iframe directories and requires the runtime module", async () => {
      await withBundledTree(async ({ dir }) => {
        const folder = join(dir, "apps", "board");
        await Deno.mkdir(folder, { recursive: true });
        const source = join(folder, "guest.ts");
        const bundle = join(folder, "guest.js");
        const module = "@commonfabric/pattern-language/guest";
        const sdk = new URL(
          "../base/pattern-language/guest/mod.ts",
          import.meta.url,
        );
        const rootConfig = parseJsonc(
          await Deno.readTextFile(join(REPO_ROOT, "deno.jsonc")),
        ) as { compilerOptions?: Record<string, unknown> };
        // Match the repository's transpile options so bundling the workspace
        // guest SDK does not replace cached emits that coverage reports read.
        await Deno.writeTextFile(
          join(folder, "deno.json"),
          JSON.stringify({
            lock: false,
            compilerOptions: rootConfig.compilerOptions,
            imports: { [module]: sdk.href },
          }),
        );
        await Deno.writeTextFile(
          source,
          `import {connect} from "${module}"; void connect();`,
        );
        await Deno.writeTextFile(bundle, "stale");
        expect((await runBundleCheck(dir, false)).problems).toEqual([{
          bundle,
          detail: "differs from the bundle `guest.ts` builds now.",
        }]);
        expect(await runBundleCheck(dir, true)).toEqual({
          examined: 2,
          written: [bundle],
          problems: [],
        });
        expect((await runBundleCheck(dir, false)).problems).toEqual([]);
        for (const clause of ["type {GuestContract}", "{connect}"]) {
          await Deno.writeTextFile(
            source,
            `import ${clause} from "${module}";\n${GUEST_SOURCE}`,
          );
          const { problems } = await runBundleCheck(dir, true);
          expect(problems.length).toBe(1);
          expect(problems[0].detail).toContain(module);
        }
      });
    });

    it("returns no problem for a bundle that matches its build", async () => {
      await withBundledTree(async ({ dir }) => {
        expect(await runBundleCheck(dir, false)).toEqual({
          examined: 1,
          written: [],
          problems: [],
        });
      });
    });

    it("names a bundle that differs from its build by one byte, and leaves it as it was", async () => {
      await withBundledTree(async ({ dir, bundle }) => {
        const stale = await Deno.readFile(bundle);
        stale[0] ^= 1;
        await Deno.writeFile(bundle, stale);

        expect(await runBundleCheck(dir, false)).toEqual({
          examined: 1,
          written: [],
          problems: [{
            bundle,
            detail: "differs from the bundle `guest.ts` builds now.",
          }],
        });
        expect(await Deno.readFile(bundle)).toEqual(stale);
      });
    });

    it("names a bundle whose guest source changed since it was built", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        await Deno.writeTextFile(
          guest,
          GUEST_SOURCE.replace(`"guest"`, `"host"`),
        );

        expect((await runBundleCheck(dir, false)).problems).toEqual([{
          bundle,
          detail: "differs from the bundle `guest.ts` builds now.",
        }]);
      });
    });

    it("names a bundle with no single source to build it from", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        await Deno.remove(guest);

        expect((await runBundleCheck(dir, false)).problems).toEqual([{
          bundle,
          detail:
            "has no single `guest.ts` or `guest.tsx` beside it to be built from.",
        }]);
      });
    });

    it("names a bundle whose source does not build, with the build's diagnostics, and checks the rest", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        const broken = join(dir, "examples", "iframe-broken");
        await Deno.mkdir(broken);
        await Deno.writeTextFile(join(broken, "guest.ts"), "const = ;\n");
        await Deno.writeTextFile(join(broken, "guest.js"), "");
        await Deno.writeTextFile(guest, `document.title = "changed";\n`);

        const { examined, problems } = await runBundleCheck(dir, false);

        expect(examined).toBe(2);
        expect(problems.map((problem) => problem.bundle)).toEqual([
          join(broken, "guest.js"),
          bundle,
        ]);
        expect(problems[0].detail).toContain(
          `Could not bundle ${join(broken, "guest.ts")}`,
        );
      });
    });

    it("rebuilds a stale bundle given `write`, after which the check passes", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        await Deno.writeTextFile(
          guest,
          GUEST_SOURCE.replace(`"guest"`, `"host"`),
        );

        expect(await runBundleCheck(dir, true)).toEqual({
          examined: 1,
          written: [bundle],
          problems: [],
        });
        expect(await Deno.readFile(bundle)).toEqual(
          await bundleIframeGuest(guest),
        );
        expect((await runBundleCheck(dir, false)).problems).toEqual([]);
      });
    });
  });

  describe("the script run as a command", () => {
    // The calls above pass their arguments directly, so they would still
    // pass if the entry point never ran the check, read its arguments
    // wrongly, or needed permissions the deno tasks do not grant.

    it("exits 0 for a tree whose bundles match, under the check task's permissions", async () => {
      await withBundledTree(async ({ dir }) => {
        const { code, out, err } = await runScript(CHECK_FLAGS, [dir]);

        expect(code, err).toBe(0);
        expect(out).toContain("matches its build (1 examined)");
      });
    });

    it("exits 1 naming a stale bundle and the task that rebuilds it, writing nothing", async () => {
      await withBundledTree(async ({ dir, bundle }) => {
        await Deno.writeTextFile(bundle, "stale;\n");

        const { code, err } = await runScript(CHECK_FLAGS, [dir]);

        expect(code).toBe(1);
        expect(err).toContain(bundle);
        expect(err).toContain("deno task bundle-iframe-guests");
        expect(await Deno.readTextFile(bundle)).toBe("stale;\n");
      });
    });

    it("rebuilds the bundle given `--write`", async () => {
      await withBundledTree(async ({ dir, guest, bundle }) => {
        await Deno.writeTextFile(bundle, "stale;\n");

        const { code, err } = await runScript(
          [...CHECK_FLAGS, `--allow-write=${dir}`],
          ["--write", dir],
        );

        expect(code, err).toBe(0);
        expect(await Deno.readFile(bundle)).toEqual(
          await bundleIframeGuest(guest),
        );
      });
    });

    it("exits 2 with its usage, checking nothing, for an argument that is not a directory", async () => {
      const { code, out, err } = await runScript(CHECK_FLAGS, ["--help"]);

      expect(code).toBe(2);
      expect(out).toBe("");
      expect(err).toContain("usage: check-iframe-bundles.ts [--write] [dir]");
    });
  });
});
