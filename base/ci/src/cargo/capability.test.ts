import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import type { Exec } from "../ci-capabilities.ts";
import { cargoCapability } from "./capability.ts";

/** Records each command it is asked to run, answering as `rustc` would. */
function recording(sysroot: string): { calls: string[][]; exec: Exec } {
  const calls: string[][] = [];
  return {
    calls,
    exec: (command, args, options) => {
      calls.push([options?.cwd ?? "", command, ...args]);
      return Promise.resolve(
        args[0] === "--print" ? `${sysroot}\n` : "host: aarch64\n",
      );
    },
  };
}

describe("cargoCapability()", () => {
  it("installs each directory's toolchain and its coverage tools", async () => {
    const { calls, exec } = recording("/sysroot");
    const capability = cargoCapability([".", "core"]);
    await capability.open({ root: "/r", dryRun: false, workDir: "/w", exec });
    expect(calls).toEqual([
      ["/r", "rustup", "toolchain", "install"],
      ["/r", "rustup", "component", "add", "llvm-tools"],
      ["/r/core", "rustup", "toolchain", "install"],
      ["/r/core", "rustup", "component", "add", "llvm-tools"],
    ]);
  });

  it("runs nothing in a dry run", async () => {
    const { calls, exec } = recording("/sysroot");
    await cargoCapability(["."]).open({
      root: "/r",
      dryRun: true,
      workDir: "/w",
      exec,
    });
    expect(calls).toEqual([]);
  });

  it("asks which toolchain a directory pins without installing it", async () => {
    const envs: (Record<string, string> | undefined)[] = [];
    const exec: Exec = (_command, args, options) => {
      envs.push(options?.env);
      return Promise.resolve(
        args[0] === "--print" ? "/sysroot\n" : "host: aarch64\n",
      );
    };
    await cargoCapability(["core"]).missing?.({ root: "/r", exec });
    expect(envs.length).toBeGreaterThan(0);
    expect(envs.every((env) => env?.RUSTUP_AUTO_INSTALL === "0")).toBe(true);
  });

  it("returns what a machine without the coverage tools lacks", async () => {
    const sysroot = await Deno.makeTempDir();
    try {
      const { exec } = recording(sysroot);
      const { missing } = cargoCapability(["core"]);
      if (missing === undefined) throw new Error("it asks the machine nothing");
      expect(await missing({ root: "/r", exec })).toContain(
        "Cargo in core cannot measure coverage",
      );
      const bin = path.join(sysroot, "lib/rustlib/aarch64/bin");
      await Deno.mkdir(bin, { recursive: true });
      await Deno.writeTextFile(path.join(bin, "llvm-profdata"), "");
      await Deno.writeTextFile(path.join(bin, "llvm-cov"), "");
      await Deno.writeTextFile(path.join(bin, "llvm-objdump"), "");
      expect(await missing({ root: "/r", exec })).toBeUndefined();
    } finally {
      await removeDirectory(sysroot);
    }
  });
});
