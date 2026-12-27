/**
 * Rust coverage, measured as rustc's `-C instrument-coverage` measures it:
 * each instrumented process writes a raw profile, and the toolchain's own
 * `llvm-profdata` and `llvm-cov` turn the profiles and the binaries that
 * wrote them into an LCOV report.
 */

import { exists } from "@std/fs/exists";
import * as path from "@std/path";
import { type Exec, run } from "../ci-capabilities.ts";
import {
  isCheckoutFile,
  relativeLcovSourcePaths,
} from "../write-coverage-lcov.ts";

/** The toolchain's coverage tools, as absolute paths. */
export interface CoverageTools {
  profdata: string;
  cov: string;
  objdump: string;
}

/**
 * The coverage tools of the toolchain Cargo uses in `workspace`, which are
 * the ones whose profile format that toolchain's binaries write.
 *
 * @throws where the toolchain has no `llvm-tools` component, saying how to
 * add it.
 */
export async function coverageTools(
  workspace: string,
  exec: Exec = run,
): Promise<CoverageTools> {
  const sysroot = (await exec("rustc", ["--print", "sysroot"], {
    cwd: workspace,
  })).trim();
  const host = /^host: (.+)$/m.exec(
    await exec("rustc", ["-vV"], { cwd: workspace }),
  )?.[1];
  if (host === undefined) throw new Error("`rustc -vV` named no host");
  const bin = path.join(sysroot, "lib", "rustlib", host, "bin");
  const tools = {
    profdata: path.join(bin, "llvm-profdata"),
    cov: path.join(bin, "llvm-cov"),
    objdump: path.join(bin, "llvm-objdump"),
  };
  for (const tool of Object.values(tools)) {
    if (!await exists(tool, { isFile: true })) {
      throw new Error(
        `measuring Rust coverage needs ${tool}, which the toolchain's ` +
          "`llvm-tools` component provides: run `rustup component add " +
          `llvm-tools\` in ${workspace}`,
      );
    }
  }
  return tools;
}

/**
 * The LCOV report of what `profiles` say `objects` ran, holding only the
 * files of the checkout at `root`, each named relative to it. A dependency's
 * source outside the checkout is not one of the repository's files, and the
 * lane refuses a report naming one.
 *
 * `scratch` is a directory the merged profile may be written in.
 *
 * A binary that holds none of the workspace's instrumented code, as a test
 * binary of a crate whose code is all for another architecture does, has
 * no coverage mapping for `llvm-cov` to read, which refuses it. The report
 * leaves such a binary out, and is empty where every binary is one.
 *
 * @throws where a tool fails.
 */
export async function lcovOf(
  tools: CoverageTools,
  profiles: readonly string[],
  objects: readonly string[],
  root: string,
  scratch: string,
  exec: Exec = run,
): Promise<string> {
  if (objects.length === 0) throw new Error("no binary to report coverage of");
  const mapped: string[] = [];
  for (const object of objects) {
    const sections = await exec(tools.objdump, ["--section-headers", object]);
    if (/__llvm_covmap\b/.test(sections)) mapped.push(object);
  }
  const [first, ...rest] = mapped;
  if (first === undefined) return "";
  // A batch writes a profile per test process, so they are named in a file
  // rather than on a command line that thousands of them would overrun.
  const stem = path.join(scratch, crypto.randomUUID());
  await Deno.writeTextFile(`${stem}.inputs`, profiles.join("\n") + "\n");
  const merged = `${stem}.profdata`;
  // A process that is killed while it writes its profile leaves a damaged
  // one. The merge names it in a warning and uses the others.
  await exec(tools.profdata, [
    "merge",
    "--failure-mode=all",
    "-sparse",
    "-f",
    `${stem}.inputs`,
    "-o",
    merged,
  ]);
  const report = await exec(tools.cov, [
    "export",
    "-format=lcov",
    `-instr-profile=${merged}`,
    first,
    ...rest.flatMap((object) => ["-object", object]),
  ]);
  const kept: string[] = [];
  for (const record of report.split(/^end_of_record$/m)) {
    const source = /^SF:(.*)$/m.exec(record)?.[1];
    if (source !== undefined && await isCheckoutFile(source, root)) {
      kept.push(`${record.trim()}\nend_of_record\n`);
    }
  }
  return relativeLcovSourcePaths(kept.join(""), root);
}
