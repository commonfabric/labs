/** Only a labeled search can supply values to a browsing release. */
import { isObjectNotArray } from "@commonfabric/js-values/types";

export type HarnessLoomCommandsConfig = (
  args: { query: string; peek: true; limit: number },
  signal?: AbortSignal,
) => Promise<unknown>;

/** Refuse any other command and keep host failures out of the model. */
export async function runLoomCommand(
  search: HarnessLoomCommandsConfig,
  request: { command: string; args: Parameters<HarnessLoomCommandsConfig>[0] },
  signal?: AbortSignal,
) {
  if (request.command !== "search.query") {
    throw new Error("Expected search.query");
  }
  try {
    const body = await search(request.args, signal);
    if (isObjectNotArray(body)) return { status: "ok" as const, body };
  } catch {
    signal?.throwIfAborted();
  }
  return { status: "failed" as const };
}
