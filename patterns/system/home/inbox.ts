/**
 * Home's inbox: offers that principals with no role in this home send it,
 * and the owner's block list. A sender only appends, so what it is shown
 * never depends on what anyone else sent (SHARE-14, SHARE-15).
 */

import {
  type AdmitsSender,
  type CurrentPrincipal,
  type Default,
  handler,
  type MaxConfidentiality,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

/** A delivery from an authenticated sender, awaiting the owner's choice. */
export interface Offer {
  /** The sender, attested by the core from the event's issuer. */
  fromPrincipal: RepresentsCurrentUser<Principal>;

  /** The name the sender gave itself, shown as its own words. */
  fromName: string;

  /** The sender's key for the offered space; a later offer replaces it. */
  id: string;

  did: string;
  instance: string;

  /** Empty when the sender granted a role instead of inviting. */
  invitationId: string;

  title: string;
  note: string;
  receivedAt: number;
}

/** A sender whose offers the owner no longer wants listed or accepted. */
export interface Blocked {
  who: Principal;
}

/**
 * Acceptance reads private membership data and records a choice. Pruning
 * reads those choices and removes deliveries. Both operations need the
 * owner's ceiling, while a sender appends without reading any rows.
 */
type InboxRows<T> = MaxConfidentiality<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** Deliveries and the owner's decisions about them. */
export interface InboxState {
  offers: InboxRows<Default<Offer[], []>>;
  choices: InboxRows<Default<{ delivery: Offer }[], []>>;
  blocked: InboxRows<Default<Blocked[], []>>;
}

/** The most open offers listed for one sender. */
export const OFFERS_PER_SENDER = 3;

/** Whether an offer later in `offers` has the same sender and `id`. */
function replaced(row: Offer, offers: readonly Offer[]): boolean {
  return offers.slice(offers.indexOf(row) + 1).some((o) =>
    o.fromPrincipal === row.fromPrincipal && o.id === row.id
  );
}

/**
 * Whether `row` is open, its sender is not blocked, and no later offer of
 * the same sender and `id` replaces it. Later means later in `offers`, which
 * holds offers in the order they committed; `receivedAt` has a resolution of
 * one second (LANG-33), so it cannot order two offers.
 */
export function latest(
  row: Offer,
  offers: readonly Offer[],
  choices: readonly { delivery: Offer }[],
  blocked: readonly Blocked[],
): boolean {
  return !blocked.some((b) => b.who === row.fromPrincipal) &&
    !choices.some((c) => c.delivery === row) && !replaced(row, offers);
}

/**
 * Whether fewer than `OFFERS_PER_SENDER` of `latestOffers`, the offers that
 * `latest` keeps, come after `row` from its sender.
 */
export function withinCap(row: Offer, latestOffers: readonly Offer[]): boolean {
  return latestOffers.slice(latestOffers.indexOf(row) + 1).filter((o) =>
    o.fromPrincipal === row.fromPrincipal
  ).length < OFFERS_PER_SENDER;
}

// It reads no other row, so its outcome is the same whatever else the inbox
// holds (T-SHARE-9). A field past its bound refuses the whole offer.
const offer = handler<
  AdmitsSender<
    {
      did: string;
      fromName: string;
      id: string;
      instance: string;
      invitationId: string;
      note: string;
      title: string;
    }
  >,
  Pick<InboxState, "offers">
>((event, state, { issuer, time }) => {
  if (
    event.did.length > 256 || event.instance.length > 256 ||
    event.id.length > 64 || event.invitationId.length > 64 ||
    event.fromName.length > 100 || event.title.length > 200 ||
    event.note.length > 500
  ) throw new Error("An offer field is too long.");
  state.offers.push({
    fromPrincipal: issuer,
    fromName: event.fromName,
    id: event.id,
    did: event.did,
    instance: event.instance,
    invitationId: event.invitationId,
    title: event.title,
    note: event.note,
    receivedAt: time,
  });
});

const dismissOffer = handler<
  RequiresOwner<{ delivery: Offer }>,
  Pick<InboxState, "choices" | "offers">
>(({ delivery }, state) => {
  const item = state.offers.find((r) => r === delivery);
  if (
    item !== undefined && !state.choices.some((c) => c.delivery === delivery)
  ) state.choices.push({ delivery });
});

// Both name the principal, so unblocking works after `prune` has removed
// every offer the sender made.
const blockSender = handler<
  RequiresOwner<{ who: Principal }>,
  Pick<InboxState, "blocked">
>(({ who }, state) => {
  if (!state.blocked.some((b) => b.who === who)) state.blocked.push({ who });
});

const unblockSender = handler<
  RequiresOwner<{ who: Principal }>,
  Pick<InboxState, "blocked">
>(({ who }, state) => {
  const row = state.blocked.find((b) => b.who === who);
  if (row !== undefined) state.blocked.remove(row);
});

/** Removes every offer the inbox does not list, and the choices naming one. */
const pruneOffers = handler<RequiresOwner<void>, InboxState>((_, state) => {
  const kept = state.offers.filter((row) =>
    latest(row, state.offers, state.choices, state.blocked)
  );
  const listed = kept.filter((row) => withinCap(row, kept));
  for (const choice of state.choices) {
    if (!listed.includes(choice.delivery)) state.choices.remove(choice);
  }
  const drop = state.offers.filter((row) => !listed.includes(row));
  for (const row of drop) state.offers.remove(row);
});

export { blockSender, dismissOffer, offer, pruneOffers, unblockSender };
