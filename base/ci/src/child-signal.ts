/**
 * Passes `signal` on to `child`, and returns whether it was sent. Deno
 * refuses to signal a child that has exited, which has nothing left to stop.
 */
export function signalChild(
  child: Pick<Deno.ChildProcess, "kill">,
  signal: Deno.Signal,
): boolean {
  try {
    child.kill(signal);
    return true;
  } catch {
    return false;
  }
}
