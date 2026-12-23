#!/usr/bin/env -S deno run --allow-read --allow-write --allow-env --allow-run --allow-ffi --allow-net=127.0.0.1
/** Builds the CLI and server with the verified browser assets embedded. */
import * as path from "@std/path";

export const BINARY_NAMES = ["cf"] as const;
export type BinaryName = typeof BINARY_NAMES[number];

/** Publishes the release binary under the checkout's dist directory. */
export async function buildCli(root: string) {
  const core = path.join(root, "runtime/core");
  const steps = [
    {
      command: Deno.execPath(),
      cwd: root,
      args: ["task", "shell-assets"],
    },
    {
      command: "cargo",
      cwd: core,
      args: [
        "build",
        "--locked",
        "--release",
        "--target-dir",
        "target",
        "-p",
        "commonfabric-core-cf",
        "--features",
        "embed-assets",
      ],
    },
  ];
  for (const { command, cwd, args } of steps) {
    const result = await new Deno.Command(command, {
      cwd,
      args,
      stdout: "inherit",
      stderr: "inherit",
    }).spawn().status;
    if (!result.success) throw new Error("Failed to build CLI binary");
  }
  await Deno.mkdir(path.join(root, "dist"), { recursive: true });
  await Deno.copyFile(
    path.join(core, "target/release/cf"),
    path.join(root, "dist", "cf"),
  );
  console.log("CLI binary built successfully");
}

if (import.meta.main) {
  if (
    Deno.args.length > 1 ||
    (Deno.args.length && !["cf", "--cli-only"].includes(Deno.args[0]))
  ) throw new Error("Usage: build-binaries [cf]");
  await buildCli(path.resolve(import.meta.dirname!, ".."));
}
