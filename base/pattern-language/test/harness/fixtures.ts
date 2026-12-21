/** Source and observation contracts shared by the coverage matrices. */

import type { HarnessFixture } from "./mod.ts";

/** An admitted fixture has a plain source observation and a concrete result. */
export interface AdmittedFixture {
  readonly admitted: true;
  readonly fixture: HarnessFixture;
  readonly expected: unknown;
}

/** A negative source case for the native type agreement test. */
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
  options: Omit<HarnessFixture, "source"> = {},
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

/** Supplies a source without running it as a plain JavaScript probe. */
export function rejected(
  source: string,
  options: Omit<HarnessFixture, "source"> = {},
): RejectedFixture {
  return { admitted: false, fixture: { source, ...options } };
}
