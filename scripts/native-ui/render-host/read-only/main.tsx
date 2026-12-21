/** A public string is the only input to the embedded guest. */

import {
  type Default,
  guest,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

type State = { message: PerSpace<Default<string, "Welcome aboard">> };
type Card = { inputs: { message: string } };
const Notice = guest<Card>({
  document: "./notice.html",
  script: "./notice.js",
});

export default pattern((state: PatternState<State>) => ({
  [UI]: <Notice message={state.message} />,
}));
