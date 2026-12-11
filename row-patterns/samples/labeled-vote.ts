import {
  handler,
  pattern,
  type PerUser,
  type Verb,
} from "@commonfabric/pattern-language";
import type { LocalRelation } from "@commonfabric/pattern-language/prototype";

interface Ballot {
  support: boolean;
}

interface State {
  ballots: PerUser<LocalRelation<Ballot, "self", "self">>;
}

interface Projection {
  ballot: { kind: "empty" | "withheld" } | { kind: "vote"; support: boolean };
  cast: Verb<Ballot>;
}

const cast = handler<Ballot, State>((event, { ballots }, { issuer }) => {
  ballots.putKey(issuer, { support: event.support });
});

export default pattern<State, Projection>(({ ballots }) => ({
  ballot: { kind: "withheld" },
  cast: cast({ ballots }),
}));
