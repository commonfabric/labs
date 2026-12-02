import { Identity } from "@commonfabric/identity";
import { signFirstPartyHttpRequest } from "@commonfabric/runner/toolshed-http-auth";

import type { createTestApp } from "@/lib/create-app.ts";

const signer = await Identity.fromPassphrase("toolshed first-party request");

/** Sends `app` a request for `path` carrying a first-party proof. */
export async function firstPartyRequest(
  app: ReturnType<typeof createTestApp>,
  path: string,
  init: {
    method?: string;
    headers?: HeadersInit;
    body?: string | Uint8Array<ArrayBuffer>;
  } = {},
): Promise<Response> {
  const { method = "GET", headers, body } = init;
  return await app.request(path, {
    method,
    headers: await signFirstPartyHttpRequest({
      url: new URL(path, "http://localhost"),
      method,
      headers,
      body,
      signer,
    }),
    body,
  });
}
