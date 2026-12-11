/** Synchronous runtime binding for the authored integrity guard. */

/** The originating row and field path of an authored read. */
export interface PlainFieldRead {
  readonly row: unknown;
  readonly field: string;
}

/** Supplies integrity evidence for a read in a plain-evaluation fixture. */
export type PlainEvalIntegrityGuard = (
  value: unknown,
  read?: PlainFieldRead,
) => boolean;

let activeGuard: PlainEvalIntegrityGuard | undefined;

/** Runs a fixture with its own integrity guard for the duration of the call. */
export function withPlainEvalIntegrity<Output>(
  guard: PlainEvalIntegrityGuard | undefined,
  run: () => Output,
): Output {
  const previous = activeGuard;
  activeGuard = guard;
  try {
    return run();
  } finally {
    activeGuard = previous;
  }
}

/** Checks integrity using the evidence supplied by the current fixture. */
export function checkPlainEvalIntegrity(
  value: unknown,
  read?: PlainFieldRead,
): boolean {
  if (activeGuard === undefined) {
    throw new Error("`hasIntegrity` requires a guard inside plain evaluation");
  }
  return activeGuard(value, read);
}
