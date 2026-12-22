/**
 * The capability a suite of Rust tests needs: Cargo, with the toolchain each
 * of the repository's workspaces pins and that toolchain's coverage tools.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import * as path from "@std/path";
import {
  type Capability,
  type Exec,
  execOf,
  exported,
} from "../ci-capabilities.ts";
import { coverageTools } from "./coverage.ts";

/**
 * Cargo, with the toolchain each of `directories` (repository-relative)
 * resolves to and that toolchain's `llvm-tools` component, which measuring
 * Rust coverage needs. A directory holding no `rust-toolchain.toml`, such as
 * `.`, resolves to the toolchain the machine uses by default.
 *
 * Opening it installs in each directory the toolchain the directory resolves
 * to, where the machine lacks it, which `rustup toolchain install` does from
 * rustup 1.28 on, and then adds the component to it. Restoring a dependency
 * cache is a step of the lane's job, which the job takes where the dry run's
 * `capabilities` output names this capability.
 */
export function cargoCapability(directories: readonly string[]): Capability {
  return {
    id: "cargo",
    description: "Cargo, its pinned toolchains, and their coverage tools",
    preparesRunner: true,
    async missing(context) {
      // Asking which toolchain a directory pins installs it unless rustup
      // is told not to, and asking changes nothing.
      const exec: Exec = (command, args, options) =>
        execOf(context)(command, args, {
          ...options,
          env: { ...options?.env, RUSTUP_AUTO_INSTALL: "0" },
        });
      for (const directory of directories) {
        try {
          await coverageTools(path.join(context.root, directory), exec);
        } catch (error) {
          return `Cargo in ${directory} cannot measure coverage: ` +
            describeFailure(error);
        }
      }
      return undefined;
    },
    async open(context) {
      if (!context.dryRun) {
        const exec = execOf(context);
        for (const directory of directories) {
          const cwd = path.join(context.root, directory);
          await exec("rustup", ["toolchain", "install"], { cwd });
          await exec("rustup", ["component", "add", "llvm-tools"], { cwd });
        }
      }
      return exported({});
    },
  };
}
