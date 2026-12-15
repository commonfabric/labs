#!/usr/bin/env -S deno run -A

/**
 * Compiles pattern files with the compiler of one checkout and writes each
 * one's cause assignment (`cause-assignments-lib.ts`) as JSON, for
 * `check-cause-assignments.ts`.
 *
 * The checkout is the one `--root` names, which need not be the one this file
 * is in: the gate runs this file against a checkout of the base revision, so
 * that one description of a cell, this file's, is applied to what each of the
 * two compilers built. It reaches the checkout's compiler only through modules
 * it loads from under `--root`, and runs under that checkout's configuration,
 * with imports added for any package this file's checkout has and that one
 * lacks (`dumperConfig()` in `check-cause-assignments.ts`).
 *
 *   cause-assignments-dump.ts --root <dir> --out <file> <pattern path>...
 *
 * Each pattern path is relative to the root. A file that compiles to no
 * pattern is written with the digest of its source alone, which tells the gate
 * a helper module from a pattern the compiler stopped building; one that fails
 * to compile is written as an error.
 */

import { encodeHex } from "@std/encoding/hex";
import { sha256 } from "@commonfabric/content-hash";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { utf8Compare } from "@commonfabric/text/utf8";
import { patternKey } from "./pattern-files.ts";
import {
  assignmentLevels,
  type PatternAssignment,
  type PatternAssignmentError,
  type UnassignedPattern,
} from "./cause-assignments-lib.ts";

/** What `main()` writes. */
export interface DumpOutput {
  assignments: PatternAssignment[];
  unassigned: UnassignedPattern[];
  errors: PatternAssignmentError[];
}

/** A digest of the files `files` names, in an order of its own. */
function sourceDigest(
  files: readonly { name: string; contents: string }[],
): string {
  const text = [...files]
    .sort((a, b) => utf8Compare(a.name, b.name))
    .map((file) => `${file.name}\0${file.contents}`)
    .join("\0");
  return encodeHex(sha256(new TextEncoder().encode(text)));
}

/**
 * The runtime surface the dump reaches, which is the same in every checkout
 * the gate compiles with, apart from whether evaluating a graph returns a
 * promise.
 */
export interface DumpRuntime {
  harness: {
    compileToRecordGraph(
      program: Program,
      options: { noCheck: boolean },
    ): Promise<{ id: string; graph: unknown; mainSpecifier: string }>;
    evaluateRecordGraph(
      id: string,
      graph: unknown,
      mainSpecifier: string,
      program: Program,
    ): EvaluatedModules | Promise<EvaluatedModules>;
  };
  patternManager: {
    registerEvaluatedModules(evaluated: unknown): void;
    getArtifactEntryRef(
      artifact: object,
    ): { identity: string; symbol: string } | undefined;
  };
}

/** What an evaluation of a program gives the dump. */
export interface EvaluatedModules {
  main?: Record<string, unknown>;

  /** Each module's exports, by the module's identity. */
  exportsByIdentity?: Map<string, Record<string, unknown>>;

  /** Each module's `__cfReg` registrations, by the module's identity. */
  registrationsByIdentity?: Map<string, Map<string, unknown>>;
}

/**
 * The entry ref `runtime` gives `artifact`, with its symbol replaced by the
 * least, in UTF-8 order, of the names `evaluated` gives the artifact under
 * that identity: the runtime's description of a sub-pattern child
 * (`getLeastArtifactEntryRef()`), taken from the evaluation, so that it is
 * the same whether or not the checkout's runtime has that lookup. A name
 * gives the artifact where the runtime gives the value under it the same
 * entry ref, which a derived copy shares with its original.
 */
function leastEntryRef(
  runtime: DumpRuntime,
  evaluated: EvaluatedModules,
  artifact: object,
): { identity: string; symbol: string } | undefined {
  const ref = runtime.patternManager.getArtifactEntryRef(artifact);
  if (ref === undefined) return undefined;
  const named = [
    ...Object.entries(evaluated.exportsByIdentity?.get(ref.identity) ?? {}),
    ...(evaluated.registrationsByIdentity?.get(ref.identity) ?? []),
  ];
  let symbol = ref.symbol;
  for (const [name, value] of named) {
    if (
      utf8Compare(name, symbol) >= 0 ||
      (typeof value !== "object" && typeof value !== "function") ||
      value === null
    ) {
      continue;
    }
    const other = runtime.patternManager.getArtifactEntryRef(value);
    if (other?.identity === ref.identity && other.symbol === ref.symbol) {
      symbol = name;
    }
  }
  return { identity: ref.identity, symbol };
}

/** A program to compile, as `resolveLocalProgram()` returns one. */
export interface Program {
  main: string;
  files: { name: string; contents: string }[];
}

/**
 * The cause assignment of the pattern `program` exports by default, built by
 * `runtime`'s compiler and named `pattern`, or `undefined` where it exports
 * none.
 */
export async function buildAssignment(
  runtime: DumpRuntime,
  program: Program,
  pattern: string,
): Promise<PatternAssignment | undefined> {
  // `noCheck`: the compile exists only to reach the built pattern, and
  // `cfcheck` type-checks this tree in its own job.
  const { id, graph, mainSpecifier } = await runtime.harness
    .compileToRecordGraph(program, { noCheck: true });
  const evaluated = await runtime.harness.evaluateRecordGraph(
    id,
    graph,
    mainSpecifier,
    program,
  );
  // Indexes each evaluated artifact's pattern identity, which names a
  // sub-pattern child.
  runtime.patternManager.registerEvaluatedModules(evaluated);
  const entry = evaluated.main?.default;
  if (
    (typeof entry !== "object" && typeof entry !== "function") ||
    entry === null
  ) {
    return undefined;
  }
  const levels = assignmentLevels(
    entry,
    (artifact) => leastEntryRef(runtime, evaluated, artifact),
  );
  if (levels.length === 0) return undefined;
  return { pattern, source: sourceDigest(program.files), levels };
}

/** The arguments `runDump()` takes, read from `args`. Throws on a missing one. */
function parseArgs(args: readonly string[]): {
  root: string;
  out: string;
  files: string[];
} {
  let root: string | undefined;
  let out: string | undefined;
  const files: string[] = [];
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--root") root = args[++i];
    else if (args[i] === "--out") out = args[++i];
    else files.push(args[i]);
  }
  if (root === undefined || out === undefined) {
    throw new Error(
      "usage: cause-assignments-dump.ts --root <dir> --out <file> <path>...",
    );
  }
  return { root: root.replace(/\/$/, ""), out, files };
}

/**
 * Compiles the patterns `args` names with the compiler of the checkout its
 * `--root` names, and writes what it found to the file its `--out` names.
 */
export async function runDump(args: readonly string[]): Promise<void> {
  const { root, out, files } = parseArgs(args);
  // Loaded from under `root`, so that the compiler is that checkout's.
  const { createRuntime } = await import(
    `${root}/tasks/connector-tests/runtime.ts`
  );
  const { resolveLocalProgram } = await import(
    `${root}/runtime/runner/src/harness/local-program.deno.ts`
  );
  const runtime = await createRuntime();
  const output: DumpOutput = { assignments: [], unassigned: [], errors: [] };
  try {
    for (const file of files) {
      const pattern = patternKey(file);
      try {
        const program = await resolveLocalProgram(
          (resolver: unknown) => runtime.harness.resolve(resolver),
          { main: `${root}/${file}`, root },
        );
        const assignment = await buildAssignment(runtime, program, pattern);
        if (assignment === undefined) {
          output.unassigned.push({
            pattern,
            source: sourceDigest(program.files),
          });
        } else {
          output.assignments.push(assignment);
        }
      } catch (error) {
        output.errors.push({
          pattern,
          error: describeFailure(error),
        });
      }
    }
  } finally {
    await runtime.dispose();
  }
  await Deno.writeTextFile(out, JSON.stringify(output));
}

if (import.meta.main) await runDump(Deno.args);
