/** Independent checks of source, lowering diagnostics, plan bytes, and behavior. */

import { assertEquals } from "@std/assert";
import type ts from "typescript";

import {
  type CheckDiagnostic,
  checkPattern,
  decodeExecutablePlan,
  encodeExecutablePlan,
  type ExecutablePlan,
  type FunctionId,
  type HandlerId,
  type LockOptions,
  parsePlanLock,
  type PatternCheckResult,
  type PlanLock,
  serializePlanLock,
  type ViewId,
} from "../../src/mod.ts";
import { type Probe, type ProbeInputs, runPlainProbe } from "./plain-module.ts";
import { createHarnessProgram } from "./program.ts";

export type { Probe, ProbeInputs } from "./plain-module.ts";
export { createHarnessProgram } from "./program.ts";

/** A lowering diagnostic identifies the unsupported construct by name. */
export interface LoweringDiagnostic extends CheckDiagnostic {
  readonly construct: string;
  readonly severity: "error" | "notice";
}

/** The input lock and the author's approved changes, if any. */
export interface CompileOptions extends LockOptions {
  readonly entry: string;
  readonly probes: readonly string[];
  readonly lock?: PlanLock;
}

/** The emitted entry point for a named source observation. */
export type ProbeTarget =
  | { readonly kind: "function"; readonly id: FunctionId }
  | { readonly kind: "view"; readonly id: ViewId }
  | { readonly kind: "handler"; readonly id: HandlerId };

/** Lowering produces an artifact with probe targets or a structured rejection. */
export interface CompileResult {
  readonly accepted: boolean;
  readonly diagnostics: readonly LoweringDiagnostic[];
  readonly plan?: ExecutablePlan;
  readonly planBytes?: Uint8Array;
  readonly probes?: ReadonlyMap<string, ProbeTarget>;
  readonly lock?: PlanLock;
}

/** Adapter from the harness to a compiler or an individual lowering package. */
export interface PatternCompiler {
  compile(
    program: ts.Program,
    options: CompileOptions,
  ): CompileResult | Promise<CompileResult>;
}

/** The exact end-exclusive span expected for an authored error. */
export interface ExpectedDiagnostic {
  readonly rule: string;
  readonly text: string;
  readonly file?: string;
  readonly offset?: number;
}

/** An artifact section that a fixture requires the compiler to populate. */
export type PlanSection =
  | "relations"
  | "queries"
  | "views"
  | "handlers"
  | "rules"
  | "effects"
  | "templates"
  | "subPlans"
  | "policies";

/** A trusted source fixture, its observations, or its expected rejection. */
export interface HarnessFixture {
  readonly source: string;
  readonly file?: string;
  readonly modules?: Readonly<Record<string, string>>;
  readonly probes?: readonly Probe[];
  readonly requiredSections?: readonly PlanSection[];
  readonly verifyPlan?: (plan: ExecutablePlan) => void;
  readonly rejection?:
    | { readonly stage: "check"; readonly diagnostic: ExpectedDiagnostic }
    | {
      readonly stage: "lower";
      readonly diagnostic: ExpectedDiagnostic & { readonly construct: string };
    };
}

/** A plan decoded from the compiler's canonical executable bytes. */
export interface HarnessArtifact {
  readonly plan: ExecutablePlan;
  readonly bytes: Uint8Array;
  readonly lock?: PlanLock;
}

/** Accepted plans require semantic verification and execution of each target. */
export interface HarnessOptions
  extends Partial<Omit<CompileOptions, "entry" | "probes">> {
  readonly probes?: readonly Probe[];
  readonly verify?: (artifact: HarnessArtifact) => void | Promise<void>;
  readonly execute?: (
    artifact: HarnessArtifact,
    target: ProbeTarget,
    inputs: ProbeInputs,
    name: string,
  ) => unknown | Promise<unknown>;
}

/** Checks and observations recorded by a successful harness run. */
export interface HarnessResult {
  readonly check: PatternCheckResult;
  readonly artifact?: HarnessArtifact;
  readonly observations: ReadonlyMap<string, unknown>;
}

/** Resolves the fixture's authored diagnostic span and checks its coordinates. */
export function assertDiagnostic(
  program: ts.Program,
  entry: string,
  diagnostics: readonly CheckDiagnostic[],
  expected: ExpectedDiagnostic,
): void {
  const file = program.getSourceFile(expected.file ?? entry);
  if (file === undefined) {
    throw new Error("Expected diagnostic file is missing");
  }
  const offset = expected.offset ?? file.text.indexOf(expected.text);
  if (
    offset < 0 ||
    file.text.slice(offset, offset + expected.text.length) !== expected.text ||
    (expected.offset === undefined &&
      file.text.indexOf(expected.text, offset + 1) !== -1)
  ) {
    throw new Error(
      `Diagnostic fixture needs an unambiguous span for ${expected.text}`,
    );
  }
  const position = (offset: number) => {
    const { line, character } = file.getLineAndCharacterOfPosition(offset);
    return { offset, line: line + 1, column: character + 1 };
  };
  const start = position(offset);
  const end = position(offset + expected.text.length);
  const matching = diagnostics.find((diagnostic) =>
    diagnostic.file === file.fileName && diagnostic.rule === expected.rule &&
    diagnostic.start.offset === start.offset &&
    diagnostic.end.offset === end.offset
  );
  if (matching === undefined) {
    throw new Error(
      `Expected ${expected.rule} at ${file.fileName}:${start.line}:${start.column} ` +
        `(${JSON.stringify(expected.text)}); received ${
          summaries(diagnostics)
        }`,
    );
  }
  assertEquals(matching.start, start);
  assertEquals(matching.end, end);
}

/** Runs the real checker and compares its verdict with the fixture contract. */
export function checkFixture(fixture: HarnessFixture): {
  readonly program: ts.Program;
  readonly entry: string;
  readonly check: PatternCheckResult;
} {
  const entry = fixture.file ?? "/fixture.tsx";
  const program = createHarnessProgram(fixture.source, entry, fixture.modules);
  const check = checkPattern(program);
  if (fixture.rejection?.stage === "check") {
    if (check.accepted) throw new Error(`Checker accepted ${entry}`);
    assertDiagnostic(
      program,
      entry,
      check.diagnostics,
      fixture.rejection.diagnostic,
    );
  } else if (!check.accepted || check.diagnostics.length !== 0) {
    throw new Error(
      `Checker rejected ${entry}: ${summaries(check.diagnostics)}`,
    );
  }
  return { program, entry, check };
}

/** Checks lowering and independently compares each probe with plain JavaScript. */
export async function runLoweringHarness(
  source: HarnessFixture | string,
  compiler: PatternCompiler,
  options: HarnessOptions = {},
): Promise<HarnessResult> {
  const fixture = typeof source === "string"
    ? { source, probes: options.probes ?? [{ name: "probe" }] }
    : source;
  const { program, entry, check } = checkFixture(fixture);
  const observations = new Map<string, unknown>();
  const probes = fixture.probes ?? options.probes;
  if (!check.accepted) return { check, observations };
  const frozenLock = options.lock && serializePlanLock(options.lock);
  let result: CompileResult;
  try {
    result = await compiler.compile(program, {
      entry,
      probes: probes?.map(({ name }) => name) ?? [],
      lock: frozenLock === undefined ? undefined : parsePlanLock(frozenLock),
      updateLock: options.updateLock ?? false,
      renames: options.renames,
      retire: options.retire,
    });
  } catch (cause) {
    throw new Error(
      `Rule 5: lowering threw without a structured diagnostic in ${entry}`,
      { cause },
    );
  }
  const errors = result.diagnostics.filter(({ severity }) =>
    severity === "error"
  );
  for (const diagnostic of result.diagnostics) {
    assertStructured(program, diagnostic);
  }
  if (!result.accepted && errors.length === 0) {
    throw new Error("Rule 5: lowering rejected without a structured error");
  }
  if (
    !result.accepted &&
    (result.plan || result.planBytes || result.lock || result.probes)
  ) {
    throw new Error("Rule 5: rejected lowering emitted an artifact");
  }
  if (fixture.rejection?.stage === "lower") {
    if (result.accepted) {
      throw new Error(
        `Rule 5: lowering silently accepted ${fixture.rejection.diagnostic.construct}`,
      );
    }
    const { construct } = fixture.rejection.diagnostic;
    assertDiagnostic(
      program,
      entry,
      errors.filter((error) => error.construct === construct),
      fixture.rejection.diagnostic,
    );
    return { check, observations };
  }
  if (!result.accepted || errors.length !== 0) {
    throw new Error(`Lowering rejected ${entry}: ${summaries(errors)}`);
  }

  const artifact = verifyArtifact(result, fixture.requiredSections ?? []);
  if (frozenLock !== undefined) {
    if (artifact.lock === undefined) throw new Error("PLAN-11: missing lock");
    if (!options.updateLock) {
      assertEquals(
        serializePlanLock(artifact.lock),
        frozenLock,
        "PLAN-11: lowering changed a frozen lock",
      );
    }
  }
  if (!probes?.length) {
    throw new Error("T-PLAN-1: accepted lowering requires probes");
  }
  const names = new Set<string>();
  const resolved = probes.map((probe) => {
    const { name } = probe;
    if (names.has(name)) throw new Error(`Duplicate probe ${name}`);
    names.add(name);
    const target = result.probes?.get(name);
    if (!target || !hasProbeTarget(artifact.plan, target)) {
      throw new Error(
        `Rule 5: probe ${name} does not resolve to an emitted function, view, or handler`,
      );
    }
    return { probe, target };
  });
  if (!options.verify || !options.execute) {
    throw new Error(
      "T-PLAN-1: accepted lowering requires a semantic plan verifier and executor",
    );
  }
  await options.verify(artifact);
  fixture.verifyPlan?.(artifact.plan);
  for (const { probe, target } of resolved) {
    const expected = runPlainProbe(program, entry, probe);
    const actual = await options.execute(
      artifact,
      target,
      probe.inputs?.() ?? { args: [] },
      probe.name,
    );
    assertEquals(
      actual,
      expected,
      `Plain-JS mismatch in ${entry} probe ${probe.name}`,
    );
    observations.set(probe.name, actual);
  }
  return { check, artifact, observations };
}

/** Checks the ID in the decoded plan's corresponding executable section. */
function hasProbeTarget(plan: ExecutablePlan, target: ProbeTarget): boolean {
  const { id } = target;
  if (!Number.isSafeInteger(id) || id < 0) return false;
  switch (target.kind) {
    case "function":
      return id < plan.functions.length;
    case "view":
      return plan.views.has(id);
    case "handler":
      return plan.handlers.has(id);
  }
}

/** Round-trips the artifact before giving any consumer access to it. */
function verifyArtifact(
  result: CompileResult,
  required: readonly PlanSection[],
): HarnessArtifact {
  const encoded = result.plan && encodeExecutablePlan(result.plan).bytes;
  const bytes = result.planBytes ?? encoded;
  if (!bytes?.length) {
    throw new Error("Rule 5: accepted lowering emitted no executable plan");
  }
  const plan = decodeExecutablePlan(bytes);
  assertEquals(
    encodeExecutablePlan(plan).bytes,
    bytes,
    "Noncanonical executable plan",
  );
  if (encoded) {
    assertEquals(encoded, bytes, "Plan object disagrees with emitted bytes");
  }
  if (
    plan.functions.length === 0 && plan.queries.size === 0 &&
    plan.handlers.size === 0 && plan.views.size === 0 &&
    plan.constants.length === 0 && plan.relations.size === 0
  ) {
    throw new Error(
      "Rule 5: accepted lowering emitted an empty executable plan",
    );
  }
  for (const section of required) {
    if (plan[section].size === 0) {
      throw new Error(
        `Rule 5: accepted lowering omitted the ${section} section`,
      );
    }
  }
  const lock = result.lock && parsePlanLock(serializePlanLock(result.lock));
  return { plan, bytes, lock };
}

/** Rejects malformed diagnostics even when another error matches the fixture. */
function assertStructured(
  program: ts.Program,
  diagnostic: LoweringDiagnostic,
): void {
  const { file, rule, message, rewrite, construct, start, end, severity } =
    diagnostic;
  const source = program.getSourceFile(file);
  if (
    !source || !rule?.trim() || !message?.trim() || !rewrite?.trim() ||
    !construct?.trim() || (severity !== "error" && severity !== "notice") ||
    !start || !end || !Number.isInteger(start.offset) ||
    !Number.isInteger(end.offset) || start.offset < 0 ||
    start.offset >= end.offset || end.offset > source.text.length ||
    ![start, end].every(({ offset, line, column }) => {
      const location = source.getLineAndCharacterOfPosition(offset);
      return line === location.line + 1 && column === location.character + 1;
    })
  ) {
    throw new Error(
      `Rule 5: malformed lowering diagnostic ${JSON.stringify(diagnostic)}`,
    );
  }
}

/** Formats unexpected checker or compiler errors with their source locations. */
function summaries(diagnostics: readonly CheckDiagnostic[]): string {
  return diagnostics.map(({ file, rule, start, end, message }) =>
    `${rule} ${file}:${start.line}:${start.column} [${start.offset}, ${end.offset}) ${message}`
  ).join("\n") || "(no diagnostics)";
}
