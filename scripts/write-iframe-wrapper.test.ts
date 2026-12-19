import { expect } from "@std/expect";
import { resolve } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

const root = resolve(import.meta.dirname!, "..");
const generator = resolve(import.meta.dirname!, "write-iframe-wrapper.ts");
const source = 'document.body.textContent = "guest";\n';

describe("write-iframe-wrapper", () => {
  for (const kind of ["symlink", "hard link", "file", "directory"]) {
    it(
      kind === "directory"
        ? "writes nothing when --out names a directory even with --force"
        : `replaces each output ${kind} with --force and preserves the guest source`,
      async () => {
        const directory = await Deno.makeTempDir();
        try {
          const contract = resolve(directory, "contract.ts");
          const guest = resolve(directory, "guest.ts");
          const out = resolve(directory, "main.tsx");
          const script = resolve(directory, "guest.js");
          const html = resolve(directory, "guest.html");
          await Deno.writeTextFile(
            contract,
            `
export const IFRAME_PATTERN = { name: "Donuts" };
export const DEFAULT_INPUT = {};
export const DEFAULT_STATE = {};
export const DEFAULT_OUTPUT = {};
`,
          );
          await Deno.writeTextFile(guest, source);
          const outputs = [out, script, html];
          if (kind === "directory") {
            await Deno.mkdir(out);
          } else {
            for (const output of outputs) {
              if (kind === "symlink") await Deno.symlink("guest.ts", output);
              if (kind === "hard link") await Deno.link(guest, output);
              if (kind === "file") await Deno.writeTextFile(output, "old");
            }
          }
          const result = await runDenoCommandWithTemporaryLock({
            root,
            args: (lock) => [
              "run",
              "-A",
              "--frozen",
              "--lock",
              lock,
              generator,
              "--contract",
              contract,
              "--guest",
              guest,
              "--out",
              out,
              "--force",
            ],
          });
          const error = new TextDecoder().decode(result.stderr);
          if (kind === "directory") {
            expect(result.code).not.toBe(0);
            expect(error).toContain(
              `--out names ${out}, which is a directory.`,
            );
            for (const other of [script, html]) {
              await expect(Deno.lstat(other)).rejects.toBeInstanceOf(
                Deno.errors.NotFound,
              );
            }
            return;
          }
          expect(result.code, error).toBe(0);
          expect(await Deno.readTextFile(guest)).toBe(source);
          const inode = (await Deno.stat(guest)).ino;
          for (const output of outputs) {
            const info = await Deno.lstat(output);
            expect(info.isFile).toBe(true);
            if (inode !== null) expect(info.ino).not.toBe(inode);
          }
          expect(await Deno.readTextFile(out)).toContain(
            "export default pattern<DonutsInput, DonutsOutput>",
          );
          expect(await Deno.readTextFile(script)).toContain(
            'document.body.textContent="guest"',
          );
          expect(await Deno.readTextFile(html)).toContain("<!doctype html>");
        } finally {
          await Deno.remove(directory, { recursive: true });
        }
      },
    );
  }
});
