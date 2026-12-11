/** Runs the kernel's fixtures against the TypeScript runner's CFC primitives. */

import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, type CfcAtom } from "@commonfabric/api/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { test } from "@commonfabric/test-support/test";

import { joinLocationIntegrity } from "../../../runner/src/cfc/access-integrity.ts";
import { atomEntails } from "../../../runner/src/cfc/atom-pattern.ts";
import { normalizeClause } from "../../../runner/src/cfc/clause.ts";
import {
  atomsOutsideCeiling,
  cfcIntegritySatisfiesFloor,
  joinCfcObservedConfidentiality,
  uniqueCfcAtoms,
} from "../../../runner/src/cfc/observation.ts";
import kernel from "./kernel.json" with { type: "json" };
import writerFit from "./writer-fit.json" with { type: "json" };

type Atom =
  | { user: string }
  | { displayable_to_user: string }
  | { expires: number }
  | { ttl: number };
type Cnf = Atom[][];
type Integrity =
  | { policy_certified: { policy_id: string } }
  | { authored_by: { sender: string; message_id?: string } };
type Label = {
  confidentiality?: Cnf;
  integrity?: Integrity[];
  exchangeUnits?: {
    defaultCeiling: Cnf;
    lowerCeiling: Cnf;
    releaseCondition: Cnf;
  }[];
};
type FlowTerm =
  | { declared: number }
  | { join: FlowTerm[] }
  | { param: number }
  | { field: [number, number] }
  | { existence: number }
  | { context: number }
  | "dynamic";

const atomBase = "https://commonfabric.org/cfc/atom/";
const labels: Record<string, Label> = kernel.labels;

/** Translates the fixtures' compact atoms to runner wire atoms. */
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
  return { type: `${atomBase}TTL`, seconds: value.ttl };
}

/** Translates each specified integrity field, leaving omitted fields absent. */
function integrityAtoms(values: Integrity[] = []): CfcAtom[] {
  return values.map((value): CfcAtom => {
    if ("policy_certified" in value) {
      return {
        type: CFC_ATOM_TYPE.PolicyCertified,
        policyId: value.policy_certified.policy_id,
      };
    }
    const { sender, message_id } = value.authored_by;
    return {
      type: `${atomBase}AuthoredBy`,
      sender,
      ...(message_id === undefined ? {} : { messageId: message_id }),
    };
  });
}

/** Produces the runner's flat wire form for the truth conditions of a label. */
function flatten(label: Label): Cnf {
  const clauses = [...(label.confidentiality ?? [])];
  for (const unit of label.exchangeUnits ?? []) {
    const released = [...unit.lowerCeiling, ...unit.releaseCondition];
    for (const base of unit.defaultCeiling) {
      for (const alternative of released) {
        clauses.push([...base, ...alternative]);
      }
    }
  }
  return clauses;
}

/** Converts clauses to the runner's canonical wire form. */
function clauses(cnf: Cnf) {
  return cnf.map((alternatives) =>
    normalizeClause({ anyOf: alternatives.map(atom) })
  );
}

/** Compares the confidentiality classes with the runner's writer-fit relation. */
function sameClass(
  left: readonly CfcAtom[],
  right: readonly CfcAtom[],
): boolean {
  return atomsOutsideCeiling(left, right).length === 0 &&
    atomsOutsideCeiling(right, left).length === 0;
}

for (const vector of writerFit) {
  test(vector.name, () => {
    const offending = atomsOutsideCeiling(
      clauses(vector.source),
      clauses(vector.destination),
    );
    expect(offending.length === 0).toBe(vector.runnerFits);
  });
}

for (const vector of kernel.joins) {
  test(vector.name, () => {
    const locations = [labels[vector.left], labels[vector.right]].map(
      (label, index) => ({
        key: String(index),
        confidentiality: clauses(flatten(label)),
        integrity: integrityAtoms(label.integrity),
        evidence: [],
      }),
    );
    const expected = labels[vector.expected];
    const confidentiality = joinCfcObservedConfidentiality(
      locations.map((location) => location.confidentiality),
    );
    expect(
      sameClass(confidentiality, clauses(flatten(expected))),
    ).toBe(true);
    expect(joinLocationIntegrity(locations)).toEqual(
      integrityAtoms(expected.integrity),
    );
  });
}

for (const vector of kernel.access) {
  test(vector.name, () => {
    const label = labels[vector.label];
    // The runner exposes atom entailment. Supply authenticated principal
    // atoms and the event time to exercise it over each clause (§4.4.5).
    const facts = vector.facts.filter((fact) =>
      "user" in fact || "displayable_to_user" in fact
    ).map(atom);
    facts.push(atom({ expires: vector.now }));
    const admitted = flatten(label).every((clause) =>
      clause.some((alternative) =>
        facts.some((fact) => atomEntails(fact, atom(alternative)))
      )
    );
    const meetsFloor = cfcIntegritySatisfiesFloor(
      integrityAtoms(label.integrity),
      integrityAtoms(vector.required),
    );
    expect(admitted && meetsFloor).toBe(vector.allowed);
  });
}

for (const vector of kernel.canonical) {
  test(vector.name, () => {
    const left = labels[vector.left];
    const right = labels[vector.right];
    const leftIntegrity = uniqueCfcAtoms(integrityAtoms(left.integrity));
    const rightIntegrity = uniqueCfcAtoms(integrityAtoms(right.integrity));
    expect(
      sameClass(clauses(flatten(left)), clauses(flatten(right))) &&
        leftIntegrity.length === rightIntegrity.length &&
        leftIntegrity.every((atom) =>
          rightIntegrity.some((other) => deepEqual(atom, other))
        ),
    ).toBe(vector.equivalent);
  });
}

/** Adapts CORE-99's fixture terms to the runner's writer-fit inputs. */
function resolve(term: FlowTerm): CfcAtom[] | null {
  if (term === "dynamic") return null;
  if ("join" in term) {
    const parts = term.join.map(resolve);
    return parts.some((part) => part === null)
      ? null
      : [...joinCfcObservedConfidentiality(parts.map((part) => part ?? []))];
  }
  if ("declared" in term) {
    const name = kernel.policies[term.declared];
    if (name === undefined) throw new UnknownPolicy(term.declared);
    if (name === null) return null;
    const label = labels[name];
    if (
      label.exchangeUnits?.length ||
      label.confidentiality?.some((clause) =>
        clause.some((atom) => "ttl" in atom || "expires" in atom)
      )
    ) return null;
    return clauses(label.confidentiality ?? []);
  }
  return null;
}

/** Identifies a missing policy index in a fixture expression. */
class UnknownPolicy extends Error {
  #id: number;

  constructor(id: number) {
    super(`unknown policy ${id}`);
    this.#id = id;
  }

  /** The missing policy's index. */
  get id(): number {
    return this.#id;
  }
}

for (const vector of kernel.flows) {
  test(vector.name, () => {
    let verdict: string | number;
    try {
      const source = resolve(vector.source as FlowTerm);
      const destination = resolve(vector.destination as FlowTerm);
      verdict = source === null || destination === null
        ? "notStatic"
        : atomsOutsideCeiling(source, destination).length === 0
        ? "allowed"
        : "refused";
    } catch (error) {
      if (!(error instanceof UnknownPolicy)) throw error;
      verdict = error.id;
    }
    expect(verdict).toBe(vector.expected);
  });
}
