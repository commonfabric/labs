/** This repository's capability registry. */

import * as path from "@std/path";
import {
  apt,
  type Capability,
  COMMON_CAPABILITIES,
  type Exec,
  execOf,
  exported,
  onPath,
  platform,
  succeeds,
} from "@commonfabric/ci/capabilities";
import { cargoCapability } from "@commonfabric/ci/cargo";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  darwinLibfusePaths,
  LINUX_LIBFUSE_PATHS,
} from "@commonfabric/fuse/library-paths";

/** A capability of this repository. */
export interface LabsCapability extends Capability {
  /** Opens against an isolated source snapshot when run locally. */
  builds?: true;

  /**
   * Whether what it opens shares the checkout with its owner's own work, so a
   * run on a workstation leaves suites needing one out.
   */
  sharesCheckout?: true;
}

/** The FUSE headers and tools, installed where the runner lacks them. */
const fuse: LabsCapability = {
  id: "fuse",
  description: "the FUSE headers and tools the mount suite needs",
  preparesRunner: true,
  async missing(context, os = Deno.build.os) {
    const exec = execOf(context);
    // The paths are the shell's arguments, so none is read as shell syntax.
    const anyOf = (paths: readonly string[]) =>
      succeeds(exec, [
        "sh",
        "-c",
        'for at; do test -e "$at" && exit 0; done; exit 1',
        "sh",
        ...paths,
      ]);
    if (os === "darwin") {
      return await anyOf(darwinLibfusePaths())
        ? undefined
        : "neither FUSE-T nor macFUSE is installed";
    }
    if (!await anyOf(LINUX_LIBFUSE_PATHS)) {
      return "libfuse3 is not where the FUSE bindings look for it";
    }
    if (!await succeeds(exec, onPath("fusermount3"))) {
      return "fusermount3 is not on the path";
    }
    return await succeeds(exec, [
        "sh",
        "-c",
        "test -r /dev/fuse -a -w /dev/fuse",
      ])
      ? undefined
      : "/dev/fuse is not open to this user";
  },
  async open(context) {
    if (!context.dryRun) {
      const exec = execOf(context);
      await apt(
        exec,
        ["pkg-config", "gcc", "libfuse3-dev", "fuse3"],
        [
          onPath("gcc"),
          onPath("fusermount3"),
          ["pkg-config", "--exists", "fuse3"],
        ],
      );
      // The mount itself needs the device, and the runner image leaves it
      // owned by root.
      await exec("sudo", ["chmod", "666", "/dev/fuse"]);
    }
    return exported({});
  },
};

/** Where `.github/row-binaryen` installs binaryen's tools. */
const BINARYEN = ".github/row-binaryen";

/**
 * binaryen's tools, installed at the version `.github/row-binaryen` pins and
 * put on the path, where `wasm/build-browser.sh` looks for `wasm-opt`.
 */
const binaryen: LabsCapability = {
  id: "binaryen",
  description: "binaryen's tools, at the version the repository pins",
  preparesRunner: true,
  async missing(context) {
    const tool = path.join(
      context.root,
      BINARYEN,
      "node_modules/.bin/wasm-opt",
    );
    return await succeeds(execOf(context), ["test", "-x", tool])
      ? undefined
      : `binaryen is not installed: run \`npm ci --prefix ${BINARYEN}\``;
  },
  async open(context) {
    if (!context.dryRun) {
      await execOf(context)("npm", [
        "ci",
        "--ignore-scripts",
        "--prefix",
        path.join(context.root, BINARYEN),
      ]);
    }
    const bin = path.join(context.root, BINARYEN, "node_modules/.bin");
    return exported({
      PATH: `${bin}${path.DELIMITER}${Deno.env.get("PATH") ?? ""}`,
    });
  },
};

/**
 * The most seconds one command that installs WebKit may take. The commands
 * take less than a minute from a server that answers.
 */
const WEBKIT_BOUND_SECONDS = 240;

/** The most tries in a row to install WebKit that may fetch nothing. */
const WEBKIT_TRIES = 3;

/** Where `apt-get` keeps what it fetched, also a part of a package. */
const APT_ARCHIVES = "/var/cache/apt/archives";

/**
 * Runs a command that installs `what` in `cwd` until it succeeds. Its output
 * goes to the job's log, so a stall shows how far the command got. `fetched`
 * says how much the tries so far have left for the next one. A slow server can
 * need many tries, and only a try that leaves nothing new counts.
 *
 * @throws where `WEBKIT_TRIES` tries in a row fail and leave nothing new.
 */
async function repeated(
  exec: Exec,
  what: string,
  [command, ...args]: readonly string[],
  cwd: string,
  fetched: () => Promise<number>,
): Promise<void> {
  let before = await fetched();
  for (let tries = 1;; tries++) {
    try {
      await exec(command!, args, { cwd, inheritOutput: true });
      return;
    } catch (error) {
      const now = await fetched();
      if (now > before) tries = 0;
      before = now;
      if (tries < WEBKIT_TRIES) continue;
      throw new Error(
        `could not install ${what}: each of ${WEBKIT_TRIES} tries failed or ` +
          `took more than ${WEBKIT_BOUND_SECONDS}s and fetched nothing that ` +
          `the next one could use, and what they said is in the log above: ` +
          describeFailure(error),
        { cause: error },
      );
    }
  }
}

/**
 * The Playwright WebKit that the native WebKit tests drive, at the version of
 * Playwright the client pins, with the system libraries it needs.
 */
const webkit: LabsCapability = {
  id: "webkit",
  description: "Playwright's WebKit, at the version the client pins",
  preparesRunner: true,
  async missing() {
    // deno-lint-ignore cf-imports/no-inline-module-import -- loading Playwright reads the environment and the home directory, which every other use of the capabilities runs without
    const { playwrightInstalled } = await import(
      "../runtime/client/integration/playwright.ts"
    );
    return playwrightInstalled("webkit")
      ? undefined
      : "Playwright's WebKit is not installed";
  },
  async open(context) {
    if (!context.dryRun) {
      const client = path.join(context.root, "runtime/client");
      const pinned = (await Deno.readTextFile(
        path.join(client, "deno.jsonc"),
      )).match(/playwright-core@[0-9.]+/)?.[0];
      if (pinned === undefined) {
        throw new Error("runtime/client/deno.jsonc pins no playwright-core");
      }
      // The servers that WebKit and the libraries it needs come from can
      // stall, so `timeout` bounds both commands. The lane has no permission
      // to signal what `sudo` started, so `timeout` runs inside `sudo`, and
      // `env` hands on the search path that `sudo` replaces.
      const bound = ["timeout", "--kill-after=30", `${WEBKIT_BOUND_SECONDS}`];
      const searchPath = `PATH=${Deno.env.get("PATH") ?? ""}`;
      // Deno's Node layer stops while Playwright unpacks WebKit, so Node
      // installs it.
      const playwright = `npx -y ${pinned}`;
      const exec = execOf(context);
      // A try that is stopped can leave a package half installed, and `apt-get`
      // installs nothing until `dpkg` has finished that package.
      await repeated(
        exec,
        "the libraries of WebKit",
        [
          "sudo",
          ...bound,
          "env",
          searchPath,
          "sh",
          "-c",
          `dpkg --configure -a && ${playwright} install-deps webkit`,
        ],
        client,
        async () => {
          const du = ["du", "--summarize", "--bytes", APT_ARCHIVES];
          const size = Number.parseInt(await exec("sudo", du));
          if (Number.isNaN(size)) throw new Error("`du` printed no size");
          return size;
        },
      );
      await repeated(
        exec,
        "WebKit",
        [...bound, ...playwright.split(" "), "install", "webkit"],
        client,
        // Playwright starts its download from the beginning each time.
        () => Promise.resolve(0),
      );
    }
    return exported({});
  },
};

/**
 * The Rust toolchain the CI library provides, at what each workspace pins: the
 * runtime's, and the fixture that the CI library's own Cargo tests copy.
 */
const toolchain = cargoCapability([
  "base/ci/test/cargo/fixture",
  "runtime/core",
]);

/**
 * That toolchain, with the Cargo builds of every batch needing it pointed at
 * one target directory. It leaves the profile alone, so test runs build as
 * every other Cargo build in the same environment does and share what those
 * builds compile. Builds sharing one target directory share one toolchain
 * too, the one the runtime's workspace pins, wherever they run from: two
 * releases of Cargo writing into one directory at once corrupt each other's
 * work. Some of the runtime's tests build with `--offline`, so it fetches
 * every dependency the lockfile names.
 */
const cargo: LabsCapability = {
  ...toolchain,
  description: `${toolchain.description}, with the runtime's dependencies ` +
    "fetched and one target directory for every build",
  async open(context) {
    const opened = await toolchain.open(context);
    const core = path.join(context.root, "runtime/core");
    let active: string | undefined;
    if (!context.dryRun) {
      const exec = execOf(context);
      await exec("cargo", ["fetch", "--locked"], { cwd: core });
      // Rustup prints the toolchain's name, then why it chose it.
      active = (await exec("rustup", ["show", "active-toolchain"], {
        cwd: core,
      })).trim().split(/\s+/)[0] || undefined;
    }
    return {
      ...opened,
      env: {
        ...opened.env,
        CARGO_TARGET_DIR: path.join(core, "target"),
        ...active === undefined ? {} : { RUSTUP_TOOLCHAIN: active },
      },
    };
  },
};

/** The release of `wasm-tools` the runtime's layout tests read modules with. */
const WASM_TOOLS_VERSION = "1.264.0";

/** `wasm-tools`, at that release, installed for the lane and on the path. */
const wasmTools: LabsCapability = {
  id: "wasm-tools",
  description: `wasm-tools ${WASM_TOOLS_VERSION}, which reads WebAssembly`,
  needs: ["cargo"],
  preparesRunner: true,
  async missing(context) {
    return await succeeds(execOf(context), [
        "sh",
        "-c",
        "wasm-tools --version | grep -qE " +
        `'^wasm-tools ${WASM_TOOLS_VERSION.replaceAll(".", "\\.")}( |$)'`,
      ])
      ? undefined
      : `wasm-tools ${WASM_TOOLS_VERSION} is not on the path: run ` +
        `\`cargo install --locked wasm-tools@${WASM_TOOLS_VERSION}\``;
  },
  async open(context) {
    const root = path.join(context.workDir, "wasm-tools");
    if (!context.dryRun) {
      await execOf(context)("cargo", [
        "install",
        "--locked",
        "--root",
        root,
        `wasm-tools@${WASM_TOOLS_VERSION}`,
      ]);
    }
    return exported({
      PATH: `${path.join(root, "bin")}${path.DELIMITER}${
        Deno.env.get("PATH") ?? ""
      }`,
    });
  },
};

/** The compiled `cf` command line on PATH, built on demand from this checkout. */
const cf: LabsCapability = {
  id: "cf",
  description: "the cf command line on the path, run from source",
  needs: ["deno"],
  open(context) {
    const bin = path.join(context.root, "bin");
    return Promise.resolve(exported({
      PATH: `${bin}${path.DELIMITER}${Deno.env.get("PATH") ?? ""}`,
      CF_LABS_ROOT: context.root,
    }));
  },
};

/**
 * The platform every suite of this repository runs on: the Linux runners
 * the lanes' job names, every one of whose suites runs whole on every push.
 */
export const LINUX = "linux";

/**
 * Every capability a suite of this repository may name, by name: the
 * common ones, and this repository's own.
 */
export const CAPABILITIES: ReadonlyMap<string, LabsCapability> = new Map(
  [
    ...COMMON_CAPABILITIES,
    platform(LINUX, "a Linux runner", "every-push"),
    // Every Rust build of a lane, the CI library's tests of its Rust support
    // included, uses the toolchain the runtime's workspace pins.
    cargo,
    binaryen,
    fuse,
    webkit,
    wasmTools,
    cf,
  ].map((capability) => [capability.id, capability]),
);
