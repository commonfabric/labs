/**
 * A passage reference as the harness holds one, for tests that mint a
 * passage without a page having been read.
 */

import type { CfcConfClause } from "@commonfabric/runner/cfc";

import type { BrowsingPassageRef } from "../../src/browsing/sessions.ts";
import {
  BROWSER_OBSERVED_ATOM_TYPE,
  BROWSER_PASSAGE_HARNESS,
  urlAddressAtom,
} from "../../src/cfc-browsing.ts";

/**
 * A passage of `site`'s page holding `text`, labeled `confidentiality`, read
 * at the site's root over a connection whose security the host did not
 * report, in a document no agent of the run wrote into, with the address
 * under the `url-address` clause of `person`.
 */
export const passageFixture = (
  text: string,
  site: string,
  confidentiality: CfcConfClause[] = [],
  person = "did:key:zPerson",
): BrowsingPassageRef => ({
  kind: "passage",
  text,
  site,
  confidentiality,
  observed: {
    type: BROWSER_OBSERVED_ATOM_TYPE,
    view: "passage",
    viewDigest: "sha256:text",
    site,
    credentialed: false,
    observedAt: "2026-12-15T10:00:00.000Z",
    harness: BROWSER_PASSAGE_HARNESS,
  },
  address: {
    url: `${site}/`,
    confidentiality: [...confidentiality, urlAddressAtom(person, site)],
  },
});
