/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Friends bake cakes for each other. Several people work on a cake, and the
 * person who ordered it is told when everything is done.
 *
 * New here: `once`, which sends an event to a handler by itself, one time for
 * each row, as soon as the row meets a condition.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  once,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  principalOf,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";
import { Cake, type Flavor } from "./cake.tsx";

/** What a person's profile shows. */
interface ProfileView {
  profile?: { principal: Principal; displayName: string };
}

interface Order {
  flavor: Flavor;
  occasion: string;
  customer: Principal;
  customerProfile?: InstanceRef<ProfileView>;
  iced: Default<boolean, false>;
  card: Default<boolean, false>;
  box: Default<boolean, false>;
}

/** Says that a cake can be collected. */
interface Notice {
  order: Order;
}

interface State {
  orders: Default<Order[], []>;
  notices: Default<Notice[], []>;

  /** The flavor chosen for the next order. */
  flavor: PerSession<Default<Flavor, "raspberry">>;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
}

/** What has to be done, in any order. */
type Step = "iced" | "card" | "box";

const chooseFlavor = handler<{ flavor: Flavor }, State>(({ flavor }, s) => {
  s.flavor = flavor;
});

const placeOrder = handler<{ flavor: Flavor; occasion: string }, State>(
  (e, s, { issuer }) => {
    const occasion = e.occasion.trim();
    if (occasion === "") throw new Error("Say what the cake is for.");
    s.orders.push({
      flavor: e.flavor,
      occasion,
      customer: issuer,
      customerProfile: s.profile,
    });
  },
);

/**
 * Any friend can take any step. No press knows whether it is the last one. The
 * event says what the step becomes, so two people who mark the same step at the
 * same time agree.
 */
const markStep = handler<{ order: Order; step: Step; done: boolean }, State>(
  ({ order, step, done }) => {
    switch (step) {
      case "iced":
        order.iced = done;
        break;
      case "card":
        order.card = done;
        break;
      case "box":
        order.box = done;
        break;
    }
  },
);

/** No button sends this event. `once` does. */
const announce = handler<{ order: Order }, State>(({ order }, s) => {
  s.notices.push({ order });
});

const collect = handler<{ notice: Notice }, State>(
  ({ notice }, s, { issuer }) => {
    const order = notice.order;
    if (order.customer !== issuer) throw new Error("This is not your cake.");
    s.notices.remove(notice);
    s.orders.remove(order);
  },
);

function isReady(order: Order): boolean {
  return order.iced && order.card && order.box;
}

function customerName(order: Order): string {
  const shown = order.customerProfile;
  if (shown === undefined || isUnavailable(shown.profile)) return "a friend";
  const record = shown.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === order.customer
    ? record.displayName
    : "a friend";
}

function flavorName(flavor: Flavor): string {
  switch (flavor) {
    case "raspberry":
      return "Raspberry cream";
    case "lemon":
      return "Lemon drizzle";
    case "chocolate":
      return "Dark chocolate";
    case "pistachio":
      return "Pistachio";
  }
}

export default pattern((s: PatternState<State>, { viewer }) => {
  const choose = chooseFlavor(s);
  const order = placeOrder(s);
  const mark = markStep(s);
  const pickUp = collect(s);
  const tell = announce(s);

  // The server looks at an order whenever it changes. While the second argument
  // is undefined, nothing happens. Once it is an event, `tell` gets that event
  // a single time. Nobody needs to have this page open.
  const calls = s.orders.map((cake) =>
    once(tell, isReady(cake) ? { order: cake } : undefined)
  );

  const flavors: Flavor[] = ["raspberry", "lemon", "chocolate", "pistachio"];
  // Shown while there is nothing to bake.
  const stages = [
    { text: "You order a cake", iced: false, card: false, box: false },
    { text: "Somebody ices it", iced: true, card: false, box: false },
    { text: "Somebody writes the card", iced: true, card: true, box: false },
    {
      text: "It is packed, and you are told",
      iced: true,
      card: true,
      box: true,
    },
  ];
  const kitchen = s.orders.filter((cake) =>
    !s.notices.some((notice) => notice.order === cake)
  );
  return {
    orders: s.orders,
    notices: s.notices,
    calls,
    order,
    mark,
    collect: pickUp,
    // `once` can only call a verb that the pattern returns.
    tell,
    [TITLE]: "Cake orders",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b0355c", dark: "#f29bb4" } }}>
        <div style="display:grid;gap:2rem;box-sizing:border-box;width:100%;max-width:60rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <header>
            <h1 style="margin:0;font-size:1.75rem">Cake orders</h1>
            <p style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)">
              We bake for each other. Order a cake, or help with one.
            </p>
          </header>

          {s.notices.length > 0 && (
            <section
              aria-label="Ready to collect"
              style="display:grid;gap:0.75rem"
            >
              {s.notices.map((notice) => (
                <div
                  role="status"
                  style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1rem;padding:0.75rem 1rem;border:2px dashed var(--cf-theme-color-primary);border-radius:var(--cf-theme-border-radius)"
                >
                  <Cake flavor={notice.order.flavor} iced card box />
                  <div style="flex:1 1 9rem">
                    <strong style="font-size:1.25rem">
                      {notice.order.customer === viewer
                        ? "Your cake is ready"
                        : `Ready for ${customerName(notice.order)}`}
                    </strong>
                    <div>
                      {flavorName(notice.order.flavor)}, {notice.order.occasion}
                    </div>
                  </div>
                  {notice.order.customer === viewer && (
                    <cf-button
                      color="primary"
                      variant="solid"
                      onClick={() => pickUp({ notice })}
                    >
                      Collected
                    </cf-button>
                  )}
                </div>
              ))}
            </section>
          )}

          <section style="display:grid;gap:1rem">
            <h2 style="margin:0;font-size:1.125rem">Order a cake</h2>
            <div
              role="group"
              aria-label="Flavor"
              style="display:grid;grid-template-columns:repeat(auto-fit,minmax(9rem,1fr));gap:0.75rem"
            >
              {flavors.map((flavor) => (
                <button
                  type="button"
                  aria-pressed={flavor === s.flavor}
                  onClick={() => choose({ flavor })}
                  style={`display:grid;justify-items:center;gap:0.5rem;padding:1rem 0.5rem;font-family:inherit;font-size:1rem;color:inherit;cursor:pointer;background-color:var(--cf-theme-color-surface);border-radius:var(--cf-theme-border-radius);border:2px solid ${
                    flavor === s.flavor
                      ? "var(--cf-theme-color-primary)"
                      : "var(--cf-theme-color-border)"
                  }`}
                >
                  <Cake flavor={flavor} iced card={false} box={false} />
                  {flavorName(flavor)}
                </button>
              ))}
            </div>
            <cf-message-input
              aria-label="What is the cake for?"
              placeholder="What is it for?"
              buttonText="Order"
              oncf-send={(e) =>
                order({ flavor: s.flavor, occasion: e.message })}
            />
          </section>

          <section style="display:grid;gap:1rem">
            <h2 style="margin:0;font-size:1.125rem">
              In the kitchen
            </h2>
            {kitchen.length === 0 && (
              <div style="display:grid;gap:1rem">
                <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                  Nothing to bake right now. This is how the next order goes:
                </p>
                <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(9rem,1fr));gap:1rem;text-align:center">
                  {stages.map((stage) => (
                    <div>
                      <Cake
                        flavor={s.flavor}
                        iced={stage.iced}
                        card={stage.card}
                        box={stage.box}
                      />
                      <div>{stage.text}</div>
                    </div>
                  ))}
                </div>
              </div>
            )}
            <ul style="display:grid;grid-template-columns:repeat(auto-fill,minmax(18rem,1fr));align-items:start;gap:1rem;margin:0;padding:0">
              {kitchen.map((cake) => (
                <li style="display:grid;gap:0.75rem;padding:1rem;background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)">
                  <div style="display:grid;grid-template-columns:120px 1fr;gap:1rem;align-items:center">
                    <Cake
                      flavor={cake.flavor}
                      iced={cake.iced}
                      card={cake.card}
                      box={cake.box}
                    />
                    <div>
                      <strong>{cake.occasion}</strong>
                      <div style="color:var(--cf-theme-color-text-muted)">
                        {flavorName(cake.flavor)} for{" "}
                        {cake.customer === viewer ? "you" : customerName(cake)}
                      </div>
                    </div>
                  </div>
                  <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                    <cf-button
                      variant={cake.iced ? "solid" : "outline"}
                      aria-pressed={cake.iced}
                      onClick={() =>
                        mark({ order: cake, step: "iced", done: !cake.iced })}
                    >
                      Cake iced
                    </cf-button>
                    <cf-button
                      variant={cake.card ? "solid" : "outline"}
                      aria-pressed={cake.card}
                      onClick={() =>
                        mark({ order: cake, step: "card", done: !cake.card })}
                    >
                      Card written
                    </cf-button>
                    <cf-button
                      variant={cake.box ? "solid" : "outline"}
                      aria-pressed={cake.box}
                      onClick={() =>
                        mark({ order: cake, step: "box", done: !cake.box })}
                    >
                      Box folded
                    </cf-button>
                  </div>
                </li>
              ))}
            </ul>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
