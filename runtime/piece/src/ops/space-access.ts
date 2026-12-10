import type { DID } from "@commonfabric/identity";
import { isFirstHandshakeFailure } from "@commonfabric/memory/v2/client";
import type { Runtime } from "@commonfabric/runner";

/**
 * Whether `runtime` has been refused access to `space`, as its storage
 * manager last heard from the server: a refusal of the space, or of the
 * session's authorization in it.
 */
export function accessRefused(runtime: Runtime, space: DID): boolean {
  return Boolean(
    runtime.storageManager.spaceAccessError?.(space) ??
      runtime.storageManager.authorizationError?.(space),
  );
}

/**
 * Returns the failure that keeps `runtime` from reading `space`, as its
 * storage manager last heard: the server's refusal of the space or of the
 * session's authorization in it, or the failure to reach the space when its
 * first connection never completed a handshake. Returns `undefined` for a
 * space with none of these, which says nothing of any one document's load.
 *
 * A read of such a space finds nothing, so a caller that would report a
 * document as absent checks this first.
 */
export function spaceReadFailure(
  runtime: Runtime,
  space: DID,
): Error | undefined {
  const storage = runtime.storageManager;
  const refusal = storage.spaceAccessError?.(space) ??
    storage.authorizationError?.(space);
  if (refusal !== undefined) return refusal;
  const sessionError = storage.spaceSessionError?.(space);
  return isFirstHandshakeFailure(sessionError) ? sessionError : undefined;
}
