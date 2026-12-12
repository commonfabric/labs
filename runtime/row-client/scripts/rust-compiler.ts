/** Builds one browser executable from a local entry with the native CLI. */

import { fromFileUrl, join, resolve } from "@std/path";

import { linkTool } from "./native-fixture.ts";

/** Writes the binary artifacts and canonical lock using the native codec. */
export async function compileRust(entry: string, output: string) {
  const dir = await Deno.makeTempDir();
  try {
    const adapter = join(dir, "editors");
    const compiler = await linkTool(
      fromFileUrl(new URL("./rust-compiler.rs", import.meta.url)),
      adapter,
      "commonfabric-compiler",
      [
        "--offline",
        "-p",
        "commonfabric-core-compiler",
        "--bin",
        "commonfabric-compiler",
      ],
    );
    // The CLI and the shell each own a manifest with a different schema.
    const result = await new Deno.Command(compiler, {
      args: ["--compile", resolve(entry), "--out-dir", dir],
      stderr: "inherit",
    }).output();
    if (!result.success) throw new Error("Native pattern compilation failed");
    const { root, links } = JSON.parse(
      await Deno.readTextFile(join(dir, "manifest.json")),
    );
    if (links.length || !root.root.startsWith("entry#")) {
      throw new Error("Rust browser builds require a single entry pattern");
    }
    const analysis = await new Deno.Command(adapter, {
      cwd: dir,
      stderr: "inherit",
    }).output();
    if (!analysis.success) throw new Error("Editor analysis failed");
    const { hash, localEditors }: { hash: number[]; localEditors: number[][] } =
      JSON.parse(new TextDecoder().decode(analysis.stdout));
    if (Uint8Array.from(hash).toHex() !== root.planHash) {
      throw new Error("Executable hash mismatch");
    }
    for (const suffix of ["plan", "debug", "lock"]) {
      await Deno.copyFile(
        join(dir, "root." + suffix),
        join(output, "instance." + suffix),
      );
    }
    return {
      name: root.root.slice("entry#".length),
      file: "instance.plan",
      hash: root.planHash,
      localEditors,
    };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
