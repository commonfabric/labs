/** Runs the offline transition against a new local signed directory. */

import { parseArgs } from "@std/cli/parse-args";

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import { SigningKey } from "../row-client/src/identity/mod.ts";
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

/** Accepts a raw seed or its hexadecimal representation from a local file. */
async function readKey(file = Deno.env.get("CF_ROW_IDENTITY")) {
  if (!file) {
    throw new Error(
      "Select a seed file with `--identity` or `CF_ROW_IDENTITY`",
    );
  }
  const bytes = await Deno.readFile(file);
  if (bytes.length === 32) return new SigningKey(bytes);
  const hex = new TextDecoder().decode(bytes).trim();
  if (!/^[a-fA-F0-9]{64}$/.test(hex)) {
    throw new TypeError("Expected a 32-byte row identity seed");
  }
  return new SigningKey(Uint8Array.fromHex(hex));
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
