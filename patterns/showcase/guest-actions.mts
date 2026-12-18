/** Converts bridge refusals into errors for the showcases' action queues. */

import type { GuestOutcome } from "@commonfabric/pattern-language/guest";

/** Resolves only after the host accepts the edit. */
export async function commit(request: Promise<GuestOutcome>): Promise<void> {
  const outcome = await request;
  if (outcome.kind === "committed") return;
  throw new Error(
    outcome.kind === "refused"
      ? outcome.reason
      : `Action failed (${outcome.kind}).`,
  );
}

/** A reader can inspect the initial scene before its first editor arrives. */
export async function startScene(
  start: (event: void) => Promise<GuestOutcome>,
) {
  const result = await start(undefined);
  if (result.kind === "refused" && result.class === "policy") return;
  await commit(Promise.resolve(result));
}

/** Keeps a startup failure visible inside the frame. */
export function showFailure(error: unknown) {
  const message = document.createElement("p");
  message.role = "alert";
  message.textContent = String(error);
  document.body.prepend(message);
}
