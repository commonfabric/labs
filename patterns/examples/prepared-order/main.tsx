// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Prepare an order here and send this page's reference to a question list. */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  type TrustedActionUiContract,
  UI,
} from "@commonfabric/pattern-language";

type PrivateText = Confidential<
  Default<string, "">,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface Order {
  draft: PerUser<PrivateText>;
  ordered: PerUser<TrustedActionUiContract<PrivateText, "Order", "Bakery">>;
}

const prepare = handler<{ title: string }, Order>(({ title }, state) => {
  if (state.ordered === "") state.draft = title.trim();
});
const order = handler<void, Order>((_, state) => {
  const title = state.draft.trim();
  if (title !== "" && state.ordered === "") {
    state.ordered = title;
  }
});

export default pattern((state: PatternState<Order>) => ({
  title: state.draft,
  done: state.ordered !== "",
  prepare: prepare(state),
  [UI]: (
    <section>
      <h1>Bakery</h1>
      {state.ordered !== ""
        ? <p>Ordered {state.ordered}</p>
        : state.draft === ""
        ? <p>No order prepared.</p>
        : (
          <button
            type="button"
            data-ui-pattern="Bakery"
            data-ui-event-integrity="Bakery"
            data-ui-action="Order"
            discloses={[state.draft]}
            onClick={order(state)}
          >
            Order {state.draft}
          </button>
        )}
    </section>
  ),
}));
