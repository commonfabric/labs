/**
 * Keeps the experimental flags that rest on the memory store enforcing space
 * access lists off in a deployment whose store does not.
 *
 * A pattern reclassification is honored only where a space's access list lets
 * the piece's creator alone write (`writableOnlyBy` in
 * `@commonfabric/runner`'s CFC space membership). The releasing runtime reads
 * the list as declared, so the condition holds only where the store refuses
 * every write the list does not grant, which is `MEMORY_ACL_MODE=enforce`.
 * Under `observe` or `off` anyone the transport admits may write the space
 * while its list still names the creator alone, so this toolshed's runtimes,
 * and the posture its clients adopt from `/api/meta`, run with the flag off
 * whatever the environment or a followed posture says.
 */

import type { ExperimentalOptions } from "@commonfabric/runner";

import type { env as ToolshedEnv } from "@/env.ts";

/**
 * `experimental` as this toolshed runs it under `aclMode`: unchanged under
 * `enforce`, and with `cfcPatternReclassification` off otherwise. An unknown
 * mode counts as one that does not enforce. A flag turned off here that the
 * environment or followed posture turned on is logged once per call.
 */
export function withAclGatedFlags(
  experimental: ExperimentalOptions,
  aclMode: ToolshedEnv["MEMORY_ACL_MODE"] | undefined,
): ExperimentalOptions {
  if (aclMode === "enforce") return experimental;
  if (experimental.cfcPatternReclassification === true) {
    console.warn(
      "cfcPatternReclassification is off: it is honored only where the " +
        "memory store enforces space access lists, and MEMORY_ACL_MODE is " +
        `${aclMode ?? "unset"}, not enforce`,
    );
  }
  return { ...experimental, cfcPatternReclassification: false };
}
