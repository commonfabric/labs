import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import type { Exec } from "../ci-capabilities.ts";
import { coverageTools, lcovOf } from "./coverage.ts";

/** A toolchain at `sysroot` for host `aarch64`, as `rustc` reports it. */
function rustcAt(sysroot: string): Exec {
  return (command, args) => {
    if (command !== "rustc") throw new Error(`ran ${command}`);
    return Promise.resolve(
      args[0] === "--print" ? `${sysroot}\n` : "rustc 1.0.0\nhost: aarch64\n",
    );
  };
}

describe("coverage", () => {
  describe("coverageTools()", () => {
    it("returns the tools of the toolchain's own sysroot", async () => {
      const sysroot = await Deno.makeTempDir();
      try {
        const bin = path.join(sysroot, "lib/rustlib/aarch64/bin");
        await Deno.mkdir(bin, { recursive: true });
        await Deno.writeTextFile(path.join(bin, "llvm-profdata"), "");
        await Deno.writeTextFile(path.join(bin, "llvm-cov"), "");
        await Deno.writeTextFile(path.join(bin, "llvm-objdump"), "");
        expect(await coverageTools("/workspace", rustcAt(sysroot))).toEqual({
          profdata: path.join(bin, "llvm-profdata"),
          cov: path.join(bin, "llvm-cov"),
          objdump: path.join(bin, "llvm-objdump"),
        });
      } finally {
        await removeDirectory(sysroot);
      }
    });

    it("throws where `rustc` names no host", async () => {
      const exec: Exec = () => Promise.resolve("rustc 1.0.0\n");
      await expect(coverageTools("/workspace", exec)).rejects.toThrow(
        "named no host",
      );
    });

    it("throws, saying how to add them, for a toolchain without them", async () => {
      const sysroot = await Deno.makeTempDir();
      try {
        await expect(coverageTools("/workspace", rustcAt(sysroot))).rejects
          .toThrow("`rustup component add llvm-tools` in /workspace");
      } finally {
        await removeDirectory(sysroot);
      }
    });
  });

  describe("lcovOf()", () => {
    it("returns the records of the checkout's files, named relative to it", async () => {
      const root = await Deno.realPath(await Deno.makeTempDir());
      try {
        await Deno.mkdir(path.join(root, "src"));
        await Deno.writeTextFile(path.join(root, "src/lib.rs"), "");
        const calls: string[][] = [];
        const exec: Exec = (command, args) => {
          calls.push([command, ...args]);
          if (command === "objdump") {
            return Promise.resolve(
              args[1] === "unmapped"
                ? " 1 .text"
                : " 1 .text\n 2 __llvm_covmap",
            );
          }
          return Promise.resolve(
            command !== "cov" ? "" : [
              `SF:${root}/src/lib.rs`,
              "DA:1,3",
              "end_of_record",
              "SF:/home/registry/serde/src/lib.rs",
              "DA:1,0",
              "end_of_record",
              "",
            ].join("\n"),
          );
        };
        const report = await lcovOf(
          { profdata: "profdata", cov: "cov", objdump: "objdump" },
          ["a.profraw", "b.profraw"],
          ["test-binary", "unmapped", "server"],
          root,
          root,
          exec,
        );
        expect(report).toBe("SF:src/lib.rs\nDA:1,3\nend_of_record\n");
        const [, , , merge, report_] = calls;
        const inputs = merge![merge!.indexOf("-f") + 1]!;
        expect(await Deno.readTextFile(inputs)).toBe("a.profraw\nb.profraw\n");
        // Without this option, one damaged profile fails the merge of all.
        expect(merge).toContain("--failure-mode=all");
        // A binary without a coverage mapping is left out.
        expect(report_!.slice(-3)).toEqual([
          "test-binary",
          "-object",
          "server",
        ]);
      } finally {
        await removeDirectory(root);
      }
    });

    it("returns an empty report where no binary holds a coverage mapping", async () => {
      const calls: string[] = [];
      const exec: Exec = (command) => {
        calls.push(command);
        return Promise.resolve(" 1 .text\n");
      };
      expect(
        await lcovOf(
          { profdata: "p", cov: "c", objdump: "o" },
          ["a.profraw"],
          ["test-binary"],
          "/",
          "/",
          exec,
        ),
      ).toBe("");
      expect(calls).toEqual(["o"]);
    });

    it("throws where there is no binary to report on", async () => {
      await expect(
        lcovOf(
          { profdata: "p", cov: "c", objdump: "o" },
          ["a.profraw"],
          [],
          "/",
          "/",
        ),
      ).rejects.toThrow("no binary to report coverage of");
    });
  });
});
