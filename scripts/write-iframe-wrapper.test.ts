import { expect } from "@std/expect";
import { resolve } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const root = resolve(import.meta.dirname!, "..");
const generator = resolve(import.meta.dirname!, "write-iframe-wrapper.ts");
const source = 'document.body.textContent = "guest";\n';

describe("write-iframe-wrapper", () => {
  let directory: string;
  let contract: string;
  let guest: string;
  let out: string;
  let script: string;
  let html: string;

  beforeEach(async () => {
    directory = await Deno.makeTempDir();
    contract = resolve(directory, "contract.ts");
    guest = resolve(directory, "guest.ts");
    out = resolve(directory, "main.tsx");
    script = resolve(directory, "guest.js");
    html = resolve(directory, "guest.html");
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
  });

  afterEach(async () => {
    await Deno.remove(directory, { recursive: true });
  });

  async function generate(...flags: string[]) {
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
        ...flags,
      ],
    });
    return {
      code: result.code,
      error: new TextDecoder().decode(result.stderr),
    };
  }

  async function expectAbsent(path: string) {
    await expect(Deno.lstat(path)).rejects.toBeInstanceOf(Deno.errors.NotFound);
  }

  for (const name of ["main.tsx", "guest.js", "guest.html"]) {
    it(`preserves an authored \`${name}\` unless forced`, async () => {
      const authored = resolve(directory, name);
      await Deno.writeTextFile(authored, "authored\n");

      const refused = await generate();
      expect(refused.code).not.toBe(0);
      const advice = name === "guest.html"
        ? "regenerate it, or --html to read it as the guest's document."
        : "regenerate it.";
      expect(refused.error).toContain(
        `${authored} already exists; pass --force to ${advice}`,
      );
      expect(await Deno.readTextFile(authored)).toBe("authored\n");
      for (const path of [out, script, html]) {
        if (path !== authored) await expectAbsent(path);
      }

      const forced = await generate("--force");
      expect(forced.code, forced.error).toBe(0);
      expect(await Deno.readTextFile(authored)).not.toBe("authored\n");
    });
  }

  it("writes nothing when \`--html\` names a missing file", async () => {
    const missing = resolve(directory, "missing.html");
    const result = await generate("--html", missing);
    expect(result.code).not.toBe(0);
    expect(result.error).toContain(
      `--html names ${missing}, which is not a file.`,
    );
    for (const path of [out, script, html, missing]) await expectAbsent(path);
  });

  it("preserves a guest source named \`guest.js\` even with \`--force\`", async () => {
    await Deno.rename(guest, script);
    guest = script;
    const result = await generate("--force");
    expect(result.code).not.toBe(0);
    expect(result.error).toContain(
      "guest.js beside --out must not replace a source file.",
    );
    expect(await Deno.readTextFile(guest)).toBe(source);
    await expectAbsent(out);
    await expectAbsent(html);
  });

  for (const name of ["guest.js", "guest.html"]) {
    it(`writes nothing when \`--out\` names \`${name}\``, async () => {
      out = resolve(directory, name);
      const result = await generate("--force");
      expect(result.code).not.toBe(0);
      expect(result.error).toContain(
        `--out must not be ${name}, which the generator writes beside it.`,
      );
      expect(await Deno.readTextFile(guest)).toBe(source);
      await expectAbsent(script);
      await expectAbsent(html);
    });
  }

  for (const kind of ["symlink", "hard link", "file", "directory"]) {
    it(
      kind === "directory"
        ? "writes nothing when --out names a directory even with --force"
        : `replaces each output ${kind} with --force and preserves the guest source`,
      async () => {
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
        const { code, error } = await generate("--force");
        if (kind === "directory") {
          expect(code).not.toBe(0);
          expect(error).toContain(`--out names ${out}, which is a directory.`);
          await expectAbsent(script);
          await expectAbsent(html);
          return;
        }
        expect(code, error).toBe(0);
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
      },
    );
  }
});
