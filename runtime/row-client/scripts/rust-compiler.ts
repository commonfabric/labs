/** Builds one native executable from the local TypeScript module graph. */

import {
  common,
  dirname,
  fromFileUrl,
  join,
  relative,
  resolve,
} from "@std/path";

import { linkTool } from "./native-fixture.ts";

/** Collects local sources with Deno's native parser, without evaluating them. */
async function bundle(entry: string) {
  const path = resolve(entry);
  const info = await new Deno.Command(Deno.execPath(), {
    args: [
      "info",
      "--json",
      "--no-config",
      "--no-lock",
      "--no-remote",
      "--no-npm",
      "--unstable-sloppy-imports",
      path,
    ],
  }).output();
  if (!info.success) throw new Error(new TextDecoder().decode(info.stderr));
  const graph: { modules: { local?: string }[] } = JSON.parse(
    new TextDecoder().decode(info.stdout),
  );
  const files = new Set([path]);
  for (const { local } of graph.modules) {
    if (local && /\.tsx?$/.test(local)) files.add(local);
  }
  const base = files.size === 1 ? dirname(path) : common([...files]);
  const key = (file: string) => relative(base, file).replaceAll("\\", "/");
  const modules = new Map<string, string>();
  for (const file of files) {
    modules.set(key(file), await Deno.readTextFile(file));
  }
  return [key(path), Object.fromEntries(modules)];
}

/** Writes the binary artifacts and canonical lock using the native codec. */
export async function compileRust(entry: string, output: string) {
  const dir = await Deno.makeTempDir();
  try {
    const adapter = join(dir, "compile");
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
    const request = new TextEncoder().encode(
      JSON.stringify(await bundle(entry)),
    );
    const child = new Deno.Command(adapter, {
      args: [compiler],
      cwd: output,
      stdin: "piped",
      stdout: "piped",
      stderr: "inherit",
    }).spawn();
    const writer = child.stdin.getWriter();
    await writer.write(request);
    await writer.close();
    const result = await child.output();
    if (!result.success) throw new Error("Native pattern compilation failed");
    const { name, hash, file, localEditors }: {
      name: string;
      hash: number[];
      file: string;
      localEditors: number[][];
    } = JSON.parse(
      new TextDecoder().decode(result.stdout),
    );
    return { name, file, localEditors, hash: Uint8Array.from(hash).toHex() };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}
