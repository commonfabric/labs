import {
  type CfcUserAtom,
  type Confidential,
  handler,
  type MaxConfidentiality,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import { type LocalRelation } from "@commonfabric/pattern-language/prototype";

type Alice = CfcUserAtom & { readonly subject: "did:example:alice" };

interface PrivateRow {
  flag: Confidential<boolean, readonly [Alice]>;
}

interface PublicRow {
  message: MaxConfidentiality<string, readonly []>;
}

interface NarrowRow {
  message: MaxConfidentiality<string, readonly [Alice]>;
}

interface State {
  signals: PerSpace<LocalRelation<PrivateRow, "writer">>;
  publicRows: PerSpace<LocalRelation<PublicRow, "writer">>;
  narrowRows: PerSpace<LocalRelation<NarrowRow, "writer">>;
}

interface Outputs {
  guarded: Verb<{ unused: string }>;
  sameAudience: Verb<{ unused: string }>;
  constant: Verb<{ unused: string }>;
  supplied: Verb<{ text: string }>;
  empty: Verb<{ unused: string }>;
}

const guarded = handler<
  { unused: string },
  Pick<State, "signals" | "publicRows">
>(
  (_event, { signals, publicRows }) => {
    if (signals.field("probe", "flag") === true) {
      publicRows.putKey("message", { message: "Ready" });
    }
  },
);

const sameAudience = handler<
  { unused: string },
  Pick<State, "signals" | "narrowRows">
>(
  (_event, { signals, narrowRows }) => {
    if (signals.field("probe", "flag") === true) {
      narrowRows.putKey("message", { message: "Ready" });
    }
  },
);

const constant = handler<{ unused: string }, Pick<State, "publicRows">>(
  (_event, { publicRows }) => {
    publicRows.putKey("message", { message: "Ready" });
  },
);

const supplied = handler<{ text: string }, Pick<State, "publicRows">>(
  (event, { publicRows }) => {
    publicRows.putKey("message", { message: event.text });
  },
);

const empty = handler<
  { unused: string },
  Pick<State, "signals" | "publicRows">
>(
  (_event, { signals, publicRows }) => {
    if (signals.length === 0) {
      publicRows.putKey("message", { message: "No signals" });
    }
  },
);

export default pattern<State, Outputs>((
  { signals, publicRows, narrowRows },
) => ({
  guarded: guarded({ signals, publicRows }),
  sameAudience: sameAudience({ signals, narrowRows }),
  constant: constant({ publicRows }),
  supplied: supplied({ publicRows }),
  empty: empty({ signals, publicRows }),
}));
