/** Synchronous runtime binding for the authored integrity guard. */

let activeGuard: ((value: unknown) => boolean) | undefined;

/** Runs a fixture with its own integrity guard for the duration of the call. */
export function withPlainEvalIntegrity<Output>(
  guard: ((value: unknown) => boolean) | undefined,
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
export function checkPlainEvalIntegrity(value: unknown): boolean {
  if (activeGuard === undefined) {
    throw new Error("`hasIntegrity` requires a guard inside plain evaluation");
  }
  return activeGuard(value);
}
