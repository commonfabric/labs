/** Orders of a bakery, with private drafts and a notice for each ready order. */

import {
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Customer {
  name: string;
}

interface Order {
  cake: string;
  count: number;
  customer: Customer;
  ready: boolean;
}

interface State {
  customers: Default<Customer[], []>;
  orders: Default<Order[], []>;
  notices: Default<{ text: string }[], []>;
  sign: Default<string, "Open">;
  drafts: PerUser<Default<{ cake: string }[], []>>;
}

const welcome = handler<{ name: string }, State>(({ name }, s) => {
  s.customers.push({ name });
});

const order = handler<
  { cakes: string[]; customer: string; ready: boolean },
  State
>(({ cakes, customer, ready }, s) => {
  const buyer = s.customers.find((row) => row.name === customer);
  if (buyer === undefined) throw new Error("Unknown customer.");
  for (const cake of cakes) {
    s.orders.push({ cake, count: 1, customer: buyer, ready });
  }
});

const notify = handler<{ text: string }, State>(({ text }, s) => {
  s.notices.push({ text });
});

const paint = handler<{ sign: string }, State>(({ sign }, s) => {
  s.sign = sign;
});

const draft = handler<{ cake: string }, State>(({ cake }, s) => {
  s.drafts.push({ cake });
});

export default pattern((s: PatternState<State>) => {
  const send = notify(s);
  return {
    sign: s.sign,
    customers: s.customers.map((row) => row.name),
    orders: s.orders.map((row) => ({
      cake: row.cake,
      count: row.count,
      customer: row.customer.name,
      ready: row.ready,
    })),
    drafts: s.drafts.map((row) => row.cake),
    noticeCount: s.notices.length,
    unsent: s.orders.map((row) =>
      once(send, row.ready ? { text: `${row.cake} is ready.` } : undefined)
        .pending
    ),
    send,
    welcome: welcome(s),
    order: order(s),
    paint: paint(s),
    draft: draft(s),
    [TITLE]: "Orders",
    [UI]: (
      <section>
        <h1>{s.sign}</h1>
        <ul>
          {s.orders.map((row) => (
            <li>
              {row.count} {row.cake} for {row.customer.name}
              {row.ready ? " (ready)" : ""}
            </li>
          ))}
        </ul>
        <p>{s.notices.length} notices</p>
      </section>
    ),
  };
});
