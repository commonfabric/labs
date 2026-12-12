/** Source and observation contracts shared by the coverage matrices. */

import type { ExpectedDiagnostic, HarnessFixture } from "./mod.ts";

/** An admitted fixture has a plain source observation and a concrete result. */
export interface AdmittedFixture {
  readonly admitted: true;
  readonly fixture: HarnessFixture;
  readonly expected: unknown;
}

/** A rejected fixture states the responsible stage, rule, and authored span. */
export interface RejectedFixture {
  readonly admitted: false;
  readonly fixture: HarnessFixture;
}

/** The expected behavior of one source fixture. */
export type FixtureCase = AdmittedFixture | RejectedFixture;

/** Makes a module with a callable source probe. */
export function admitted(
  source: string,
  expected: unknown,
  options: Omit<HarnessFixture, "source" | "rejection"> = {},
): AdmittedFixture {
  return {
    admitted: true,
    fixture: { source, probes: [{ name: "probe" }], ...options },
    expected,
  };
}

/** Makes an expression fixture whose value is visible to the executor. */
export function expression(
  code: string,
  expected: unknown,
  setup = "",
): AdmittedFixture {
  return admitted(
    `export function probe() { ${setup} return (${code}); }`,
    expected,
  );
}

/** Pins a language-check diagnostic to an exact substring. */
export function rejected(
  source: string,
  rule: string,
  text: string,
  options: Omit<HarnessFixture, "source" | "rejection"> = {},
  span: Pick<ExpectedDiagnostic, "file" | "offset"> = {},
): RejectedFixture {
  return {
    admitted: false,
    fixture: {
      source,
      ...options,
      rejection: { stage: "check", diagnostic: { rule, text, ...span } },
    },
  };
}

/** Pins a rejection that currently belongs to the lowering stage. */
export function rejectedByLowering(
  source: string,
  construct: string,
  text: string,
  options: Omit<HarnessFixture, "source" | "rejection"> = {},
): RejectedFixture {
  return {
    admitted: false,
    fixture: {
      source,
      ...options,
      rejection: {
        stage: "lower",
        diagnostic: { rule: "PLAN-61", construct, text },
      },
    },
  };
}
