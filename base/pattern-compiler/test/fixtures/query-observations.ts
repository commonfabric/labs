import {
  type CfcUserAtom,
  type Confidential,
  type MaxConfidentiality,
  pattern,
  type PerSpace,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  countBy,
  type Integer,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

type Alice = CfcUserAtom & { readonly subject: "did:example:alice" };

interface Signal {
  active: Confidential<boolean, readonly [Alice]>;
  priority: Confidential<Integer, readonly [Alice]>;
  name: string;
}

interface Input {
  signals: PerSpace<LocalRelation<Signal, "writer">>;
}

interface Entry {
  name: string;
}

interface Outputs {
  matchingCount: MaxConfidentiality<number, readonly []>;
  matchedNames: MaxConfidentiality<Entry[], readonly []>;
  rankedNames: MaxConfidentiality<Entry[], readonly []>;
  publicGroups: MaxConfidentiality<
    { key: unknown; count: number }[],
    readonly []
  >;
  publicCount: MaxConfidentiality<number, readonly []>;
  floorOnlyCount: Confidential<number, readonly [Alice]>;
  publicNames: MaxConfidentiality<Entry[], readonly []>;
  audienceCount: MaxConfidentiality<number, readonly [Alice]>;
}

export default pattern<Input, Outputs>(({ signals }) => ({
  matchingCount: signals.filter((signal) => signal.active === true).length,
  matchedNames: signals
    .filter((signal) => signal.active === false)
    .toSorted(compareRowKeys)
    .map((signal) => ({ name: signal.name })),
  rankedNames: signals
    .toSorted((a, b) => (a.priority - b.priority) || compareRowKeys(a, b))
    .map((signal) => ({ name: signal.name })),
  publicGroups: countBy(signals, "name"),
  publicCount: signals.length,
  floorOnlyCount: signals.filter((signal) => signal.active === true).length,
  publicNames: signals.toSorted(compareRowKeys).map((signal) => ({
    name: signal.name,
  })),
  audienceCount: signals.filter((signal) => signal.active === true).length,
}));
