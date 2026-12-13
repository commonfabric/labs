/** Runs a frozen transition inventory against an isolated row deployment. */

import { parseArgs } from "@std/cli/parse-args";

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import { readKey } from "../cli/lib/row/client.ts";
import {
  formatReport,
  type Inventory,
  runTransition,
  TransitionFailure,
} from "./mod.ts";

/** Reads seeds locally and emits a single report on standard output. */
export async function runCli(args: string[]) {
  const flags = parseArgs(args, {
    string: ["source", "target", "carry", "config", "identity", "viewer"],
    collect: ["viewer"],
    boolean: ["rehearsal", "verify", "json"],
    unknown: (arg) => {
      throw new Error("Unknown argument " + arg);
    },
  });
  const { source, target, carry, config } = flags;
  if (
    !source || !target || !carry || !config ||
    (flags.verify && !flags.viewer?.length)
  ) {
    throw new Error(
      "Expected --source DB_OR_DIR --target URL --carry KINDS --config INVENTORY [--identity SEED] [--verify --viewer SEED ...] [--rehearsal] [--json]",
    );
  }
  const inventory: Inventory = JSON.parse(await Deno.readTextFile(config));
  const report = await runTransition({
    server: inventory.server,
    createdAtMs: inventory.createdAtMs,
    spaces: inventory.spaces,
    addresses: inventory.addresses,
    bindings: inventory.bindings,
    profiles: inventory.profiles,
    controls: inventory.controls,
    source,
    url: target,
    carry: carry.split(","),
    key: await readKey(flags.identity),
    rehearsal: flags.rehearsal,
    viewers: flags.verify
      ? await Promise.all(flags.viewer.map((file) => readKey(file)))
      : undefined,
  });
  const failed = report.viewers.some((v) => v.differences.length) ||
    report.items.some((i) => i.reason === "unresolved-commit");
  return {
    output: flags.json ? JSON.stringify(report) : formatReport(report),
    status: failed ? 1 : 0,
  };
}

if (import.meta.main) {
  try {
    const { output, status } = await runCli(Deno.args);
    console.log(output);
    Deno.exitCode = status;
  } catch (error) {
    const message = describeFailure(error);
    const integrity = error instanceof TransitionFailure
      ? error.integrity
      : undefined;
    console.error(
      Deno.args.includes("--json")
        ? JSON.stringify({ error: message, integrity })
        : [
          message,
          ...(integrity ?? []).map((i) =>
            JSON.stringify(i.file) + " SHA-256 " + i.before + " → " + i.after
          ),
        ].join("\n"),
    );
    Deno.exitCode = 1;
  }
}
