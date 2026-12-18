import { expect } from "@std/expect";
import { join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";
import { keyCreations, scan } from "./check-key-creation.ts";

describe("check-key-creation", () => {
  describe("keyCreations()", () => {
    it("returns a WebCrypto Ed25519 key generation, with its line", () => {
      const source =
        `const a = 1;\nawait crypto.subtle.generateKey("Ed25519", false, ["sign"]);\n`;
      expect(keyCreations(source, "x.ts")).toEqual([
        { path: "x.ts", line: 2, what: "generateKey() for Ed25519" },
      ]);
    });

    it("returns a P-256 key named inside an algorithm object, in any case", () => {
      const source =
        `subtle.importKey("jwk", jwk, { name: "ECDSA", namedCurve: "p-256" }, false, ["sign"]);`;
      expect(keyCreations(source, "x.ts").map((found) => found.what)).toEqual([
        "importKey() for p-256",
      ]);
    });

    it("returns static, re-exported and dynamic imports of the refused modules", () => {
      const source = [
        `import * as ed from "@noble/ed25519";`,
        `export { p256 } from "npm:@noble/curves@2.5.0/nist.js";`,
        `const m = await import("@noble/curves/ed25519.js");`,
      ].join("\n");
      expect(keyCreations(source, "x.ts").map((found) => found.line)).toEqual([
        1,
        2,
        3,
      ]);
    });

    it("returns Node key generation, calls named by a string, and the generic noble modules", () => {
      const source = [
        `generateKeyPairSync("ed25519");`,
        `crypto.generateKeyPair("ec", { namedCurve: "prime256v1" }, done);`,
        `subtle["generateKey"]({ name: "ECDSA", namedCurve: "P-256" }, false, []);`,
        `import { ed25519 } from "@noble/curves/abstract/edwards.js";`,
        `import * as wc from "@noble/curves/webcrypto.js";`,
        `import { weierstrass } from "@noble/curves/abstract/weierstrass.js";`,
        `import nacl from "npm:tweetnacl@1.0.3";`,
      ].join("\n");
      expect(keyCreations(source, "x.ts").map((found) => found.line)).toEqual([
        1,
        2,
        3,
        4,
        5,
        6,
        7,
      ]);
    });

    it("returns nothing for other algorithms, other modules, or the names in prose", () => {
      const source = [
        `// generateKey("Ed25519") belongs in base/identity.`,
        `const message = "an Ed25519 key";`,
        `await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt"]);`,
        `await crypto.subtle.importKey("raw", key, "X25519", false, []);`,
        `generateKeyPairSync("rsa", { modulusLength: 4096 });`,
        `import { sha256 } from "@noble/hashes/sha2.js";`,
        `import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";`,
      ].join("\n");
      expect(keyCreations(source, "x.ts")).toEqual([]);
    });
  });

  describe("scan()", () => {
    it("returns production files outside base/identity, and skips tests and the identity package", async () => {
      const root = await Deno.makeTempDir();
      try {
        const write = async (path: string, text: string) => {
          await Deno.mkdir(join(root, path, ".."), { recursive: true });
          await Deno.writeTextFile(join(root, path), text);
        };
        const ed25519 =
          `await crypto.subtle.generateKey("Ed25519", false, []);`;
        await write("runtime/a/src/keys.ts", ed25519);
        await write("runtime/a/test/keys.test.ts", ed25519);
        await write("runtime/a/src/fixture-keys.ts", ed25519);
        await write("base/identity/src/keys.ts", ed25519);
        await write("runtime/a/src/clean.ts", `export const x = 1;`);
        await write(".gitattributes", "runtime/a/src/fixture-keys.ts test\n");
        const git = (...args: string[]) =>
          new Deno.Command("git", { args, cwd: root, stdout: "null" }).output();
        await git("init", "-q");
        await git("add", ".");
        expect((await scan(root)).map((found) => found.path)).toEqual([
          "runtime/a/src/keys.ts",
        ]);
        // Scanning a subdirectory names paths from it, and still leaves the
        // identity package out.
        await write("base/other/src/keys.ts", ed25519);
        await git("add", ".");
        expect((await scan(join(root, "base"))).map((found) => found.path))
          .toEqual(["other/src/keys.ts"]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });
});
