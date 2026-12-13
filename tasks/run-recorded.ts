#!/usr/bin/env -S deno run --unstable-lazy-dynamic-imports --allow-read --allow-write --allow-run --allow-env --allow-net

/**
 * Runs a command and spools one record from its exit code:
 *
 *   deno task run-recorded <kind> <scope> <name> -- <command...>
 *
 * This is the producer for command-level checks — format, lint, the
 * whole-tree type check, every repository gate — and the escape hatch for
 * anything future that has no native reporter. The command's exit code is
 * the wrapper's exit code; recording failures warn and change nothing.
 *
 * Inside an enclosing run (CF_TEST_RECORDS_DIR set, as CI jobs do) the
 * wrapper joins it as a producer. Otherwise, with a personal key present,
 * it owns a run of its own: it stamps a spool, ships it afterward, and
 * sweeps for orphans. With neither, it only runs the command.
 */

import {
  type Environment,
  FragmentWriter,
  readEnv,
} from "@commonfabric/test-support/records";
import {
  finishRunRecording,
  recordingChildEnv,
  runWrapped,
  type Spawn,
  spawnInherited,
  startRunRecording,
} from "@commonfabric/ci/records-local";
import { LABS_LOCAL } from "./local-recording.ts";

const USAGE =
  "usage: deno task run-recorded <kind> <scope> <name> -- <command...>";

/**
 * Runs the wrapper for a command line and returns its exit status: the
 * command's own, 127 when the command cannot be started, and 2 for a
 * malformed command line.
 */
export async function runRecorded(
  args: readonly string[],
  env: Environment = Deno.env.get,
  spawn: Spawn = spawnInherited,
): Promise<number> {
  const [kind, scope, name, separator, program, ...rest] = args;
  // Empty identity components are rejected here, loudly: the record schema
  // requires non-empty parts, so a record built from one would be dropped
  // by every reader and the command would silently vanish from history.
  if (!kind || !scope || !name || separator !== "--" || program === undefined) {
    console.error(USAGE);
    return 2;
  }

  const recording = await startRunRecording(LABS_LOCAL, env);
  const startedAt = performance.now();
  // A root deno task runs with the workspace root as its working
  // directory and the invoker's directory in INIT_CWD. The wrapped
  // command belongs where the caller stood — a member-directory step
  // wrapping `deno task <member task>` must resolve that member's task.
  const { code, stopped } = await runWrapped(
    "run-recorded",
    program,
    rest,
    readEnv("INIT_CWD", env) || Deno.cwd(),
    recordingChildEnv(recording),
    spawn,
  );
  const durationMs = performance.now() - startedAt;

  const dir = recording.mode === "join"
    ? recording.dir
    : recording.mode === "own"
    ? recording.spool.dir
    : undefined;
  // A command a signal cut short neither passed nor failed its check.
  if (dir !== undefined && !stopped) {
    const writer = FragmentWriter.open(dir);
    writer?.append({
      line: "record",
      test: { k: kind, s: scope, n: name },
      outcome: code === 0 ? "pass" : "fail",
      durationMs: Math.round(durationMs),
    });
    writer?.close();
  }
  await finishRunRecording(recording);
  return code;
}

if (import.meta.main) Deno.exit(await runRecorded(Deno.args));
