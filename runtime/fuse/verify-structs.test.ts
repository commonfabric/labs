/**
 * Compiles and runs `verify-structs.c` to validate that the hardcoded struct
 * offsets in `platform-linux.ts` are correct. It runs only on Linux, where
 * the libfuse3 headers are available. It compares the parts of each struct
 * that the bindings use, and leaves out what a release adds after them.
 */

import { fromFileUrl } from "@std/path";
import { test } from "@commonfabric/test-support/test";

test({
  name: "Linux struct offsets match C headers",
  ignore: Deno.build.os !== "linux",
  async fn() {
    const decoder = new TextDecoder();
    const isCi = Deno.env.get("CI") === "true";
    const src = fromFileUrl(new URL("./verify-structs.c", import.meta.url));
    // The binary goes to a directory this test owns, removed however the
    // test ends, so a failing run leaves nothing in the package.
    const work = Deno.makeTempDirSync({ prefix: "fuse-verify-structs-" });
    const bin = `${work}/verify-structs`;
    try {
      // Get FUSE3 cflags
      const pkgConfig = new Deno.Command("pkg-config", {
        args: ["--cflags", "fuse3"],
        stdout: "piped",
        stderr: "piped",
      });
      let pkgOut: Deno.CommandOutput;
      try {
        pkgOut = await pkgConfig.output();
      } catch (error) {
        if (error instanceof Deno.errors.NotFound && !isCi) {
          console.warn(
            "Skipping Linux FUSE struct verification: pkg-config is missing. " +
              "Install pkg-config, gcc, and libfuse3-dev to run this check.",
          );
          return;
        }
        throw error;
      }
      if (!pkgOut.success) {
        const stderr = decoder.decode(pkgOut.stderr);
        if (!isCi && stderr.includes("Package 'fuse3'")) {
          console.warn(
            "Skipping Linux FUSE struct verification: fuse3 headers were not found by pkg-config. " +
              "Install libfuse3-dev, pkg-config, and gcc to run this check.",
          );
          return;
        }
        throw new Error(
          `pkg-config failed: ${stderr}`,
        );
      }
      const cflags = decoder
        .decode(pkgOut.stdout)
        .trim()
        .split(/\s+/);

      // Compile
      const compile = new Deno.Command("gcc", {
        args: ["-o", bin, src, ...cflags],
        stderr: "piped",
      });
      let compileResult: Deno.CommandOutput;
      try {
        compileResult = await compile.output();
      } catch (error) {
        if (error instanceof Deno.errors.NotFound && !isCi) {
          console.warn(
            "Skipping Linux FUSE struct verification: gcc is missing. " +
              "Install gcc, pkg-config, and libfuse3-dev to run this check.",
          );
          return;
        }
        throw error;
      }
      if (!compileResult.success) {
        throw new Error(
          `gcc failed: ${decoder.decode(compileResult.stderr)}`,
        );
      }

      // Run and check exit status
      const run = new Deno.Command(bin, { stdout: "piped", stderr: "piped" });
      const runResult = await run.output();
      if (!runResult.success) {
        throw new Error(
          `verify-structs exited with code ${runResult.code}: ${
            decoder.decode(runResult.stderr)
          }`,
        );
      }
      const output = decoder.decode(runResult.stdout);

      // Parse key=value pairs
      const values = new Map<string, number>();
      for (const line of output.trim().split("\n")) {
        const [key, val] = line.split("=");
        values.set(key, parseInt(val, 10));
      }

      // Log all values for debugging CI
      console.log("verify-structs output:");
      for (const [k, v] of values) {
        console.log(`  ${k} = ${v}`);
      }

      // Import the platform-linux values to compare
      // The Linux bindings cannot load anywhere else, and this test runs only on
      // Linux.
      // deno-lint-ignore cf-imports/no-inline-module-import
      const linux = await import("./platform-linux.ts");
      const p = linux.default;

      // Collect all mismatches before failing
      const mismatches: string[] = [];
      const check = (
        label: string,
        actual: number | undefined,
        expected: number,
      ) => {
        if (actual !== expected) {
          mismatches.push(`${label}: actual=${actual}, expected=${expected}`);
        }
      };

      // struct stat
      check("STAT_SIZE", values.get("stat_size"), p.STAT_SIZE);
      check(
        "STAT_ST_SIZE_OFFSET",
        values.get("stat_st_size"),
        p.STAT_ST_SIZE_OFFSET,
      );
      check(
        "STAT_ST_MTIM_OFFSET",
        values.get("stat_st_mtim"),
        p.STAT_ST_MTIM_OFFSET,
      );

      // The members writeStat places before st_size, which sit differently on
      // each architecture. Nothing else in this file varies that way, so these
      // are what a run on one architecture confirms and a run on the other
      // cannot.
      const stat = linux.STAT_LAYOUT;
      check("st_nlink", values.get("stat_st_nlink"), stat.nlink);
      check(
        "st_nlink width",
        values.get("stat_st_nlink_bytes"),
        stat.nlinkBytes,
      );
      check("st_mode", values.get("stat_st_mode"), stat.mode);
      check("st_uid", values.get("stat_st_uid"), stat.uid);
      check("st_gid", values.get("stat_st_gid"), stat.gid);
      check("st_ino", values.get("stat_st_ino"), 8);
      const mtim = p.STAT_ST_MTIM_OFFSET;
      check("st_atim", values.get("stat_st_atim"), mtim - 16);
      check("st_ctim", values.get("stat_st_ctim"), mtim + 16);

      // fuse_entry_param
      check(
        "ENTRY_PARAM_SIZE",
        values.get("entry_param_size"),
        p.ENTRY_PARAM_SIZE,
      );
      for (
        const [member, offset] of [
          ["ino", 0],
          ["generation", 8],
          ["attr", 16],
          ["attr_timeout", 16 + p.STAT_SIZE],
          ["entry_timeout", 24 + p.STAT_SIZE],
        ] as const
      ) {
        check(
          `entry_param ${member}`,
          values.get(`entry_param_${member}`),
          offset,
        );
      }

      // fuse_file_info
      check("file_info_flags", values.get("file_info_flags"), 0);
      check("file_info_fh", values.get("file_info_fh"), p.FH_OFFSET);

      // fuse_args
      check(
        "FUSE_ARGS_STRUCT_SIZE",
        values.get("fuse_args_size"),
        p.FUSE_ARGS_STRUCT_SIZE,
      );
      check("fuse_args argc", values.get("fuse_args_argc"), 0);
      check("fuse_args argv", values.get("fuse_args_argv"), 8);
      check("fuse_args allocated", values.get("fuse_args_allocated"), 16);

      // fuse_lowlevel_ops, whose end libfuse may add to
      for (const [opName, expectedOffset] of Object.entries(p.OPS_OFFSETS)) {
        check(
          `OPS_OFFSETS.${opName}`,
          values.get(`ops_${opName}`),
          expectedOffset,
        );
      }

      if (mismatches.length > 0) {
        throw new Error(`Struct offset mismatches:\n${mismatches.join("\n")}`);
      }
    } finally {
      Deno.removeSync(work, { recursive: true });
    }
  },
});
