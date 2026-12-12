/** Provisions ephemeral signers before the native CLI reads the owner map. */

import { Identity } from "@commonfabric/identity";

import { serve } from "../demo/serve.ts";

const server = await Identity.generate({ implementation: "noble" });
const identities = [await Identity.generate(), await Identity.generate()];
const viewers = identities.map((identity) => identity.did());
const path = Deno.args.at(-1)!;
const config = JSON.parse(await Deno.readTextFile(path));
await Deno.writeTextFile(
  path,
  JSON.stringify({
    ...config,
    server: server.did(),
    principals: viewers,
    pattern_owners: { [config.space]: viewers[0] },
  }),
);

await serve({
  viewers,
  async proof(viewer, challenge) {
    const message = JSON.parse(challenge);
    if (
      message.server !== server.did() || !/^[0-9a-f]{64}$/.test(message.nonce)
    ) {
      throw new Error("Unexpected server challenge");
    }
    const payload = new Uint8Array([
      ...new TextEncoder().encode("commonfabric-row-session/v1\0"),
      ...server.keyPair.publicKeyBytes.slice(),
      ...Uint8Array.fromHex(message.nonce),
    ]);
    const { ok, error } = await identities[viewer].sign(payload);
    if (error) throw error;
    const token = viewers[viewer].slice("did:key:".length);
    return `cf-auth.${message.nonce}.${token}.${ok.toHex()}`;
  },
});
