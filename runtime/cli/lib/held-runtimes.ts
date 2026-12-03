/**
 * The runtimes this process opened to a deployment and has not disposed,
 * which `main()` disposes before the process exits.
 *
 * A command ends the process with `Deno.exit()`, and a runtime still open
 * then ends with it: its memory connections close with its sessions never
 * ended, which the server cannot tell from connections that dropped and may
 * come back. So it keeps each of those sessions as client demand for its
 * detach grace, and a serving loop goes on deriving for a client that has
 * gone. Disposing a runtime ends its sessions first
 * (`docs/specs/memory-v2/04-protocol.md`, section 4.3.7).
 *
 * A runtime is held no longer once its disposal begins, whoever starts it,
 * so a run that opens and disposes one runtime after another, as a bulk run
 * does for each group, holds only the one still open and keeps none of the
 * others alive.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";

/** A runtime as this module needs to see it. */
export interface HeldRuntime {
  /** Ends the runtime's work and its sessions; it may be called twice. */
  dispose(): Promise<unknown>;

  /**
   * Aborts once the runtime's `dispose()` has begun, as
   * `Runtime.writeTeardownSignal` does.
   */
  readonly writeTeardownSignal: AbortSignal;
}

/** The runtimes held, in the order they were held. */
const held = new Set<HeldRuntime>();

/**
 * Holds `runtime` for {@link disposeHeldRuntimes} until its disposal begins.
 * A runtime whose disposal has begun already is not held.
 */
export function holdRuntime(runtime: HeldRuntime): void {
  const signal = runtime.writeTeardownSignal;
  if (signal.aborted) return;
  held.add(runtime);
  signal.addEventListener("abort", () => held.delete(runtime), { once: true });
}

/**
 * Disposes every runtime held, all at once, and holds none of them from then
 * on. A disposal that fails goes to `report` rather than being thrown, since
 * the process exits either way and with the status its command decided.
 */
export async function disposeHeldRuntimes(
  report: (message: string) => void = (message) => console.warn(message),
): Promise<void> {
  const runtimes = [...held];
  held.clear();
  const outcomes = await Promise.allSettled(
    runtimes.map((runtime) => runtime.dispose()),
  );
  for (const outcome of outcomes) {
    if (outcome.status === "rejected") {
      report(`closing a connection failed: ${describeFailure(outcome.reason)}`);
    }
  }
}
