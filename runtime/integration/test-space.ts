/** Creates test spaces with the same server as the browser harness. */

import type { DID, Identity } from "@commonfabric/identity";
import { API_URL, ROW_ENGINE } from "./env.ts";
import { createRowSpace } from "./row-harness.ts";

/** Creates an owned space and commits all grants before returning its DID. */
export async function createTestSpace(
  owner: Identity,
  options: {
    apiUrl?: string | URL;
    grants?: Parameters<typeof createRowSpace>[1];
  } = {},
): Promise<DID> {
  if (!ROW_ENGINE) {
    throw new Error("Set CF_INTEGRATION_ENGINE=row to create a test space");
  }
  if (
    options.apiUrl &&
    new URL(options.apiUrl).origin !== new URL(API_URL).origin
  ) {
    throw new Error("Row space and shell origins differ");
  }
  return await createRowSpace(owner, options.grants);
}
