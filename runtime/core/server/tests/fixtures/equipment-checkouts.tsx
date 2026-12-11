import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  calendarField,
  civilDate,
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Checkout extends Statement {
  day: Integer;
  tool: string;
}

interface State {
  checkouts: PerSpace<LocalRelation<Checkout, "issuer", "issuer">>;
}

interface View {
  day: Integer;
  mine: Pick<Checkout, "day" | "tool">[];
  checkout: Verb<{ tool: string }>;
  [UI]: unknown;
}

const checkout = handler<{ tool: string }, State>((
  event,
  { checkouts },
  { issuer, utcDay },
) => {
  checkouts.putKey(compositeKey(issuer, utcDay, event.tool), {
    day: utcDay,
    tool: event.tool,
  });
});

export default pattern<State, View>(({ checkouts }, { utcDay }) => ({
  day: utcDay,
  mine: checkouts.toSorted((a, b) => compareRowKeys(a, b)).map((row) => ({
    day: row.day,
    tool: row.tool,
  })),
  checkout: checkout({ checkouts }),
  [UI]: template((view: Pick<View, "day">, _verbs: Pick<View, "checkout">) => (
    <section aria-label="Equipment calendar">
      <p data-equipment-day="">{civilDate(view.day, "full")}</p>
      <p>{calendarField("timezone")}</p>
    </section>
  )),
}));
