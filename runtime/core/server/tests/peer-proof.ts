// Signs test viewer requests through the same identity package as browser clients.
import { Identity } from "@commonfabric/identity";
import { base58btc } from "multiformats/bases/base58";

const [keyFile, request] = Deno.args;
const signer = await Identity.fromPkcs8(await Deno.readFile(keyFile));
if (!request) {
  console.log(signer.did());
} else {
  const grant = JSON.parse(request);
  const viewer = signer.did();
  const bytes = new TextEncoder().encode(JSON.stringify([
    "cf-row-viewer",
    1,
    viewer,
    grant.consumer,
    grant.recipient,
    grant.source,
    grant.export,
    grant.generation,
    grant.expires,
    ...(grant.select ? [grant.select] : []),
  ]));
  const result = await signer.sign(bytes);
  if (!result.ok) throw new Error("Unable to sign viewer statement");
  console.log(
    JSON.stringify({
      ...grant,
      viewer,
      signature: base58btc.baseEncode(result.ok),
    }),
  );
}
