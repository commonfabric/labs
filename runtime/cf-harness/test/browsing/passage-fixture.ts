/**
 * A passage reference as the harness holds one, for tests that mint a
 * passage without a page having been read.
 */

import type { CfcConfClause } from "@commonfabric/runner/cfc";

import type { BrowsingPassageRef } from "../../src/browsing/sessions.ts";
import { BROWSER_OBSERVED_ATOM_TYPE } from "../../src/cfc-browsing.ts";

/**
 * A passage of `site`'s page holding `text`, labeled `confidentiality`, read
 * at the site's root over a connection whose security the host did not
 * report.
 */
export const passageFixture = (
  text: string,
  site: string,
  confidentiality: CfcConfClause[] = [],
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
    urlDigest: "sha256:address",
    observedAt: "2026-12-15T10:00:00.000Z",
  },
  address: { url: `${site}/`, confidentiality },
});
