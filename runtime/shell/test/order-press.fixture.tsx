// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type TrustedActionWrite,
  UI,
} from "@commonfabric/pattern-language";

interface Order {
  name: string;
  count: number;
}

/** A list that everyone in the space can change, and what was sent last. */
interface State {
  orders: Default<Order[], []>;
  sent: TrustedActionWrite<Default<string, "">, typeof send, "Send", "Orders">;
}
type Orders = Pick<State, "orders">;

const add = handler<void, Orders>((_, s) => {
  s.orders.push({ name: "Tea", count: 1 });
});

const more = handler<{ order: Order }, Orders>(({ order }) => {
  order.count += 1;
});

const send = handler<{ order: Order; count: number }, State>(
  ({ order, count }, s) => {
    s.sent = `${count} ${order.name}`;
  },
);

/** A reviewed button that discloses the name of an order and sends its count. */
export default pattern((s: PatternState<State>) => {
  const grow = more(s);
  const post = send(s);
  return {
    [UI]: (
      <section>
        <button type="button" onClick={add(s)}>Add</button>
        {s.orders.map((order) => (
          <div>
            <span>{order.count} {order.name}</span>
            <button type="button" onClick={() => grow({ order })}>More</button>
            <button
              type="button"
              data-ui-action="Send"
              data-ui-pattern="Orders"
              data-ui-event-integrity="Orders"
              discloses={[order.name]}
              onClick={() => post({ order, count: order.count })}
            >
              Send
            </button>
          </div>
        ))}
        <p aria-label="Sent">{s.sent}</p>
      </section>
    ),
  };
});
