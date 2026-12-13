/** Provisions ephemeral signers before the native CLI reads the owner map. */

import { serve } from "../demo/serve.ts";
import { challengeProof } from "../demo/session.ts";
import { SigningKey } from "../src/identity/mod.ts";

const server = new SigningKey().did;
const identities = [new SigningKey(), new SigningKey()];
const viewers = identities.map((identity) => identity.did);
const path = Deno.args.at(-1)!;
const config = JSON.parse(await Deno.readTextFile(path));
// Bootstrap subjects can name a viewer before its signer exists.
for (const row of config.bootstrap?.rows ?? []) {
  if (typeof row.subject !== "number") continue;
  const subject = viewers[row.subject];
  if (!subject) throw new Error("Unknown bootstrap viewer.");
  row.subject = subject;
}
await Deno.writeTextFile(
  path,
  JSON.stringify({
    ...config,
    server,
    principals: viewers,
    pattern_owners: { [config.space]: viewers[0] },
  }),
);

await serve({
  viewers,
  proof: (viewer, challenge) =>
    challengeProof(identities[viewer], server, challenge),
});
