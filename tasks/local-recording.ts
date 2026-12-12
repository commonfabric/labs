/**
 * This repository as a run that records locally sees it, which is what
 * every entry point owning such a run is handed.
 */

import type { LocalRepository } from "@commonfabric/ci/records-local";
import { LABS_KEY_NAMES, LABS_RECORDS } from "./test-records-config.ts";

/**
 * `LABS_RECORDS`, where the personal key lives, and the topology that
 * places the results a spool's tests wrote. The topology reaches most of this repository's tooling, and only a
 * spool holding results needs it, so it is loaded only for one.
 */
export const LABS_LOCAL: LocalRepository = {
  ...LABS_RECORDS,
  keyNames: LABS_KEY_NAMES,
  topology: async (root) =>
    // deno-lint-ignore cf-imports/no-inline-module-import
    (await import("./test-topology.ts")).loadTopology(root),
};
