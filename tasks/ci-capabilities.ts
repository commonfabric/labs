/** This repository's capability registry. */

import { exists } from "@std/fs";
import * as path from "@std/path";
import {
  apt,
  type Capability,
  COMMON_CAPABILITIES,
  execOf,
  exported,
  onPath,
  platform,
  succeeds,
} from "@commonfabric/ci/capabilities";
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

/**
 * What a lane keeps between runs, relative to the repository root. The
 * lane's workflow restores and saves each part of it with a cache step of
 * its own, so everything a lane wants restored has to sit at a path one
 * of those steps names, and it has to outlive the lane.
 */
export const CACHE_DIR = ".ci-cache";

/**
 * Where the pattern compile byte cache is kept, inside that directory.
 * The workflow caches the file's directory with one step, under a key
 * naming the compiler fingerprint, the lane and the pattern sources, and
 * restores from the prefix naming the fingerprint alone, because a
 * compiled pattern is reused only where its source is unchanged.
 */
export const COMPILE_CACHE_FILE = `${CACHE_DIR}/compile/lane.json`;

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
 * The byte cache that lets an unchanged pattern reuse the last run's
 * emitted bytes. The workflow's cache action puts the file in place; this
 * points the compiler at it and gives it somewhere to write when the
 * action found nothing.
 */
const compileCache: LabsCapability = {
  id: "compile-cache",
  description: "the pattern compile byte cache",
  async open(context) {
    const file = path.join(context.root, COMPILE_CACHE_FILE);
    const env = { CF_COMPILE_CACHE_FILE: file };
    if (context.dryRun) return exported(env);
    const restored = await exists(file);
    await Deno.mkdir(path.dirname(file), { recursive: true });
    return restored
      ? exported(env)
      : { ...exported(env), incomparable: "cold" };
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
    fuse,
    cf,
    compileCache,
  ].map((capability) => [capability.id, capability]),
);
