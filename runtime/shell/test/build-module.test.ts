import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { buildAssets, importMainModule } from "../src/row/build-module.ts";
import { installGlobals } from "./browser-globals.ts";

/** A module the test process can import by its path, in place of a build's. */
const main = new URL("../src/row/build-module.ts", import.meta.url);

const manifest = {
  files: [
    { name: "main.js", path: fromFileUrl(main), sha256: "ab".repeat(32) },
    { name: "worker.js", path: "/assets/1/worker.js" },
    {
      name: "commonfabric_core_wasm.wasm",
      path: "/assets/2/commonfabric_core_wasm.wasm",
    },
  ],
} as Parameters<typeof buildAssets>[0]["manifest"];

/** The parts of a script element that the module under test uses. */
class Script {
  type = "";
  integrity = "";
  src = "";
  removed = false;
  onload?: () => void;
  onerror?: () => void;

  remove() {
    this.removed = true;
  }
}

/** Gives a page whose browser accepts or refuses each script it is given. */
async function page(
  answer: "onload" | "onerror",
  run: (scripts: Script[]) => Promise<void>,
) {
  const scripts: Script[] = [];
  const restore = installGlobals({
    location: { origin: "file://" },
    document: {
      createElement: () => new Script(),
      head: {
        append(script: Script) {
          scripts.push(script);
          queueMicrotask(() => script[answer]?.());
        },
      },
    },
  });
  try {
    await run(scripts);
  } finally {
    restore();
  }
}

describe("build-module", () => {
  describe("buildAssets()", () => {
    it("returns the paths of the build's worker and core", () => {
      expect(buildAssets({ manifest })).toEqual({
        worker: "/assets/1/worker.js",
        wasm: "/assets/2/commonfabric_core_wasm.wasm",
      });
    });
  });

  describe("importMainModule()", () => {
    it("returns the module's exports after a script with the manifest's digest loads", () =>
      page("onload", async (scripts) => {
        const module = await importMainModule({ manifest }, "file:///other.js");

        expect(module).toHaveProperty("importMainModule");
        expect(scripts).toHaveLength(1);
        expect(scripts[0]).toMatchObject({
          type: "module",
          src: main.href,
          integrity: "sha256-" + new Uint8Array(32).fill(0xab).toBase64(),
          removed: true,
        });
      }));

    it("rejects a module that the browser refuses, and removes its script", () =>
      page("onerror", async (scripts) => {
        await expect(importMainModule({ manifest }, "file:///other.js"))
          .rejects.toThrow("Build main module refused");
        expect(scripts.map(({ removed }) => removed)).toEqual([true]);
      }));

    it("returns `undefined` and adds no script for the module that is running", () =>
      page("onload", async (scripts) => {
        expect(await importMainModule({ manifest }, main.href)).toBeUndefined();
        expect(scripts).toEqual([]);
      }));
  });
});
