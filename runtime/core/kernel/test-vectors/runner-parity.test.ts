import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, type CfcAtom } from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import { joinLocationIntegrity } from "../../../runner/src/cfc/access-integrity.ts";
import { normalizeClause } from "../../../runner/src/cfc/clause.ts";
import {
  cfcIntegritySatisfiesFloor,
  cfcObservationFitsCeiling,
  joinCfcObservedConfidentiality,
} from "../../../runner/src/cfc/observation.ts";
import {
  buildCfcTrustConfig,
  createTrustResolver,
} from "../../../runner/src/cfc/trust.ts";
import kernel from "./kernel.json" with { type: "json" };
import writerFit from "./writer-fit.json" with { type: "json" };

type Atom =
  | { user: string }
  | { displayable_to_user: string }
  | { expires: number }
  | { ttl: number }
  | {
    runtime: {
      environment: {
        kind: string;
        device_id?: string;
        app_id?: string;
        image_hash?: string;
        platform?: string;
        tee?: string;
        provider?: string;
        operator?: string;
        attestation?: string;
      };
    };
  };
type IntegrityPattern =
  | { policy_certified: { policy_id?: string; enforcer?: Atom } }
  | { authored_by: { sender?: string; message_id?: string } }
  | { runtime_image: { image_hash: string } }
  | { concept: { uri: string } }
  | {
    external_ingest: {
      channel?: string;
      audience?: string;
      kind?: string;
      pinned_source?: { url?: string; commit_sha?: string };
      received_at?: string;
      value_digest?: string;
    };
  };
type Label = {
  confidentiality?: Atom[][];
  integrity?: IntegrityPattern[];
  exchangeUnits?: unknown[];
};

const atomBase = "https://commonfabric.org/cfc/atom/";
const labels: Record<string, Label> = kernel.labels;

/** Translates a fixture atom to the runner's wire shape. */
function atom(value: Atom): CfcAtom {
  if ("user" in value) {
    return { type: CFC_ATOM_TYPE.User, subject: value.user };
  }
  if ("displayable_to_user" in value) {
    return {
      type: `${atomBase}DisplayableToUser`,
      subject: value.displayable_to_user,
    };
  }
  if ("expires" in value) {
    return { type: CFC_ATOM_TYPE.Expires, timestamp: value.expires };
  }
  if ("runtime" in value) {
    const { device_id, app_id, image_hash, ...environment } =
      value.runtime.environment;
    return {
      type: `${atomBase}Runtime`,
      environment: {
        ...environment,
        ...(device_id === undefined ? {} : { deviceId: device_id }),
        ...(app_id === undefined ? {} : { appId: app_id }),
        ...(image_hash === undefined ? {} : { imageHash: image_hash }),
      },
    };
  }
  return { type: `${atomBase}TTL`, seconds: value.ttl };
}

/** Translates an integrity witness or pattern, preserving omitted fields. */
function integrityAtom(value: IntegrityPattern): CfcAtom {
  if ("policy_certified" in value) {
    const { policy_id, enforcer } = value.policy_certified;
    return {
      type: CFC_ATOM_TYPE.PolicyCertified,
      ...(policy_id === undefined ? {} : { policyId: policy_id }),
      ...(enforcer === undefined ? {} : { enforcer: atom(enforcer) }),
    };
  }
  if ("authored_by" in value) {
    const { message_id, ...fields } = value.authored_by;
    return {
      type: `${atomBase}AuthoredBy`,
      ...fields,
      ...(message_id === undefined ? {} : { messageId: message_id }),
    };
  }
  if ("runtime_image" in value) {
    return {
      type: `${atomBase}RuntimeImage`,
      imageHash: value.runtime_image.image_hash,
    };
  }
  if ("concept" in value) {
    return { type: CFC_ATOM_TYPE.Concept, uri: value.concept.uri };
  }
  const { pinned_source, received_at, value_digest, ...fields } =
    value.external_ingest;
  return {
    type: CFC_ATOM_TYPE.ExternalIngest,
    ...fields,
    ...(pinned_source === undefined ? {} : {
      pinnedSource: {
        ...(pinned_source.url === undefined ? {} : { url: pinned_source.url }),
        ...(pinned_source.commit_sha === undefined
          ? {}
          : { commitSha: pinned_source.commit_sha }),
      },
    }),
    ...(received_at === undefined ? {} : { receivedAt: received_at }),
    ...(value_digest === undefined ? {} : { valueDigest: value_digest }),
  };
}

/** Converts fixture clauses to the runner's canonical wire shape. */
function clauses(cnf: Atom[][] = []) {
  return cnf.map((alternatives) =>
    normalizeClause({ anyOf: alternatives.map(atom) })
  );
}

describe("Shared writer-fit vectors", () => {
  for (const vector of writerFit.filter((v) => v.runnerFits === v.writerFits)) {
    it(vector.name, () => {
      expect(
        cfcObservationFitsCeiling(
          clauses(vector.source),
          clauses(vector.destination),
        ),
      ).toBe(vector.writerFits);
    });
  }
});

describe("Runner writer-fit behavior for malformed ceilings", () => {
  for (const vector of writerFit.filter((v) => v.runnerFits !== v.writerFits)) {
    it(vector.name, () => {
      expect(
        cfcObservationFitsCeiling(
          clauses(vector.source),
          clauses(vector.destination),
        ),
      ).toBe(vector.runnerFits);
    });
  }
});

describe("Shared flat label join vectors", () => {
  for (const vector of kernel.joins) {
    it(vector.name, () => {
      const operands = [labels[vector.left], labels[vector.right]];
      const expected = labels[vector.expected];
      for (const label of [...operands, expected]) {
        expect(label.exchangeUnits).toBeUndefined();
      }

      // Distinct consumed locations exercise the runner's actual binary join.
      const locations = operands.map((label, index) => ({
        key: String(index),
        confidentiality: clauses(label.confidentiality),
        integrity: (label.integrity ?? []).map(integrityAtom),
        evidence: [],
      }));
      const joined = joinCfcObservedConfidentiality(
        locations.map((location) => location.confidentiality),
      );
      const expectedClauses = clauses(expected.confidentiality);
      expect(cfcObservationFitsCeiling(joined, expectedClauses)).toBe(true);
      expect(cfcObservationFitsCeiling(expectedClauses, joined)).toBe(true);
      // Both joins drop ExternalIngest. The runner classifies that atom as
      // provenance, while §15 classifies it as digest-bound admission evidence.
      expect(joinLocationIntegrity(locations)).toEqual(
        (expected.integrity ?? []).map(integrityAtom),
      );
    });
  }
});

describe("Shared integrity floor vectors", () => {
  for (const vector of kernel.integrityFloors) {
    it(vector.name, () => {
      const actingPrincipal = "did:key:alice";
      const verifier = "did:key:auditor";
      const statements = (vector.derivations ?? []).map((derivation) => ({
        concrete: integrityAtom(derivation.witness),
        implements: derivation.conclusion.concept,
        verifier,
      }));
      const trustResolver = createTrustResolver(buildCfcTrustConfig({
        statements,
        delegations: [{
          delegator: actingPrincipal,
          verifier,
          concepts: statements.map((statement) => statement.implements),
        }],
      }));
      expect(
        cfcIntegritySatisfiesFloor(
          (labels[vector.label].integrity ?? []).map(integrityAtom),
          vector.required.map(integrityAtom),
          { trustResolver, actingPrincipal },
        ),
      ).toBe(vector.allowed);
    });
  }
});

// The kernelOnly* suites in kernel.json run in Rust. They exercise factored
// exchange units, full principal/time access, dictionary identity, and CORE-99
// flow classification. The runner exposes no equivalent entry points.
