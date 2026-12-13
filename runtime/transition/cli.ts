/** Runs the offline transition against a new local signed directory. */

import { parseArgs } from "@std/cli/parse-args";

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import { readKey } from "../cli/lib/row/client.ts";
import {
  formatReport,
  type Inventory,
  runTransition,
  TransitionFailure,
} from "./mod.ts";
import type { Review } from "./src/transition.ts";

/** Displays all exact subjects and roles, including temporary verification roles. */
export function confirmMembers(review: readonly Review[]) {
  console.error(JSON.stringify(review, null, 2));
  console.error(
    "Grant these roles and revoke all temporary roles after checking? Type yes to confirm.",
  );
  if (!Deno.stdin.isTerminal()) return false;
  const input = new Uint8Array(16);
  const n = Deno.stdin.readSync(input);
  return !!n && new TextDecoder().decode(input.subarray(0, n)).trim() === "yes";
}

/** Reads only the transition principal's signing seed. */
export async function runCli(args: string[]) {
  const flags = parseArgs(args, {
    string: ["source", "target", "carry", "config", "identity"],
    boolean: ["rehearsal", "json"],
    unknown: () => {
      throw new Error("Unexpected transition option");
    },
  });
  const { source, target, carry, config } = flags;
  if (!source || !target || !carry || !config) {
    throw new Error(
      "Expected --source COPIES --target NEW_DIRECTORY --carry KINDS --config INVENTORY [--identity SEED] [--rehearsal] [--json]",
    );
  }
  const { spaces, authority, controls }: Inventory = JSON.parse(
    await Deno.readTextFile(config),
  );
  const report = await runTransition({
    source,
    target,
    spaces,
    authority,
    controls,
    key: await readKey(flags.identity),
    carry: carry.split(","),
    rehearsal: flags.rehearsal,
    confirm: confirmMembers,
  });
  return {
    output: flags.json ? JSON.stringify(report) : formatReport(report),
    status: report.viewers.some((v) => v.differences.length) ? 1 : 0,
  };
}

if (import.meta.main) {
  try {
    const { output, status } = await runCli(Deno.args);
    console.log(output);
    Deno.exitCode = status;
  } catch (error) {
    console.error(
      JSON.stringify({
        error: describeFailure(error),
        integrity: error instanceof TransitionFailure
          ? error.integrity
          : undefined,
      }),
    );
    Deno.exitCode = 1;
  }
}
