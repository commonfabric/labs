/**
 * The CFC labels of `web_fetch`: the caveats on what a fetch returns, and the
 * provenance a picture it saved may carry once stored.
 *
 * A fetch reads bytes a website wrote. Text the model is shown, and a picture
 * saved in the workspace, may carry instructions and may sway a decision, so
 * both enter under the two prompt caveats, sourced to every origin the fetch
 * asked: the address asked for, each address a redirect named, and the last
 * one. The picture's provenance names the address asked for, the address
 * that answered, when the bytes arrived, and the digest of the bytes. No immutable source stands behind an address, so this is
 * the weakest `ExternalIngest` claim.
 */

import {
  cfcAtom,
  type CfcNetworkProvenanceAtom,
  type CfcUrlFetchExternalIngestAtom,
} from "@commonfabric/api/cfc";
import type { IFCLabel } from "@commonfabric/runner/cfc";

import { browsingPageCaveat, PAGE_CAVEAT_KINDS } from "./cfc-browsing.ts";
import { httpOriginOf } from "./tools/handle-values.ts";
import type { WebFetchToolFileOutput } from "./tools/web-fetch.ts";

/**
 * The label of what a fetch that touched `urls` returns: both prompt
 * caveats, each sourced to the web page at every distinct origin of `urls`,
 * in the order they first appear. An address that has no HTTP origin is
 * named as the opaque origin, `"null"`.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/120
export const webFetchCaveatLabel = (
  urls: readonly [string, ...string[]],
): IFCLabel => ({
  confidentiality: [
    ...new Set(urls.map((url) => httpOriginOf(url) ?? "null")),
  ].flatMap((origin) =>
    PAGE_CAVEAT_KINDS.map((kind) => browsingPageCaveat(origin, kind))
  ),
});

/**
 * The provenance a stored copy of `picture` carries when its bytes are
 * exactly those `picture` saved, the last of which arrived at `receivedAt`:
 * a URL fetch's `ExternalIngest`, which no reader takes for a pinned fetch's.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/120
export const webFetchPictureIngest = (
  picture: WebFetchToolFileOutput,
  receivedAt: string,
): CfcUrlFetchExternalIngestAtom =>
  cfcAtom.externalUrlFetchIngest(
    picture.url,
    picture.finalUrl,
    receivedAt,
    picture.digest,
  );

/**
 * The transport facts of the answer `picture` saved: the host, with its port,
 * of the address that answered last, and whether it answered over TLS.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/120
export const webFetchPictureTransport = (
  picture: WebFetchToolFileOutput,
): CfcNetworkProvenanceAtom => {
  const answered = new URL(picture.finalUrl);
  return cfcAtom.networkProvenance(
    answered.host,
    answered.protocol === "https:",
  );
};
