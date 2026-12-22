/** Source fixtures shared by the compiled comparison and the type agreement check. */

/** A trusted entry module and the modules it imports. */
export interface HarnessFixture {
  /** Source of the entry module. */
  readonly source: string;

  /** Virtual entry path, which defaults to `/fixture.tsx`. */
  readonly file?: string;

  /** Other modules keyed by virtual path. */
  readonly modules?: Readonly<Record<string, string>>;
}

/** What shows that a fixture's compiled form means what its source means. */
export type Observation =
  /** `probe()` gives this value in a handler and in a live view. */
  | { readonly value: unknown }
  /**
   * The steps of a `cf test` over the fixture's default export, which they
   * name `Fixture`. The actor `ada` owns the space and `ben` writes to it.
   */
  | { readonly steps: string; readonly inputs?: string }
  /** The fixture only has to type-check. */
  | "types";

/** A fixture whose source is in the language. */
export interface AdmittedFixture {
  readonly admitted: true;
  readonly fixture: HarnessFixture;
  readonly observation: Observation;
}

/** A negative source case for the native type agreement test. */
export interface RejectedFixture {
  readonly admitted: false;
  readonly fixture: HarnessFixture;
}

/** The expected behavior of one source fixture. */
export type FixtureCase = AdmittedFixture | RejectedFixture;

type Options = Omit<HarnessFixture, "source">;

/** Makes a module whose exported `probe()` returns `value`. */
export function admitted(
  source: string,
  value: unknown,
  options: Options = {},
): AdmittedFixture {
  return {
    admitted: true,
    fixture: { source, ...options },
    observation: { value },
  };
}

/** Makes a `probe()` that returns the value of an expression. */
export function expression(
  code: string,
  value: unknown,
  setup = "",
): AdmittedFixture {
  return admitted(
    `export function probe() { ${setup} return (${code}); }`,
    value,
  );
}

/** Makes a pattern module that `cf test` steps observe. */
export function stepped(
  source: string,
  steps: string,
  { inputs, ...options }: Options & { inputs?: string } = {},
): AdmittedFixture {
  return {
    admitted: true,
    fixture: { source, ...options },
    observation: { steps, inputs },
  };
}

/** Makes a module whose types the native checker has to agree on. */
export function typed(
  source: string,
  options: Options = {},
): AdmittedFixture {
  return {
    admitted: true,
    fixture: { source, ...options },
    observation: "types",
  };
}

/** Makes a module that is outside the language. */
export function rejected(
  source: string,
  options: Options = {},
): RejectedFixture {
  return { admitted: false, fixture: { source, ...options } };
}
