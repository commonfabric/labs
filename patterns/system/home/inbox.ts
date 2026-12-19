/**
 * Home's inbox: offers that principals with no role in this home send it,
 * and the owner's block list. A sender only appends, so what it is shown
 * never depends on what anyone else sent (SHARE-14, SHARE-15).
 */

import {
  type AdmitsSender,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type MaxConfidentiality,
  type PerSpace,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

/** A delivery from an authenticated sender, awaiting the owner's choice. */
export interface Offer {
  /** The sender, attested by the core from the event's issuer. */
  fromPrincipal: RepresentsCurrentUser<Principal>;

  /** The name the sender gave itself, shown as its own words. */
  fromName: Default<string, "">;

  /** The sender's key for the offered space; a later offer replaces it. */
  id: Default<string, "">;

  did: string;
  instance: string;

  /** Empty when the sender granted a role instead of inviting. */
  invitationId: string;

  title: Default<string, "">;
  note: string;
  receivedAt: Default<number, 0>;
}

/** A sender whose offers the owner no longer wants listed or accepted. */
export interface Blocked {
  who: Principal;
}

type User = readonly [{
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
}];

type Private<T> = Confidential<T, User>;

/** Senders append without reading. Only the owner sees decisions about deliveries. */
export interface InboxState {
  offers: MaxConfidentiality<Default<Offer[], []>, User>;
  choices: PerSpace<Private<Default<{ delivery: Offer }[], []>>>;
  blocked: PerSpace<Private<Default<Blocked[], []>>>;
}

/** Maximum number of open offers listed from one sender. */
export const OFFERS_PER_SENDER = 3;

/** Maximum number of open offers across all senders. */
export const ACTIVE_OFFERS = 24;

/**
 * Walk commit order backward so that the first delivery for a sender and id
 * supersedes all older copies, even if the owner dismissed it. Return the
 * selected rows in commit order, including when timestamps tie.
 */
export function listedOffers(
  offers: readonly Offer[],
  choices: readonly { delivery: Offer }[],
  blocked: readonly Blocked[],
): readonly Offer[] {
  const hidden = new Set(blocked.map((row) => row.who));
  const decided = new Set(choices.map((row) => row.delivery));
  const senders = new Map<Principal, number>();
  const seen = new Map<string, boolean>();
  const counts = new Map<Principal, number>();
  const listed = new Map<Offer, boolean>();
  for (
    const entry of offers.map((row, index) => ({ row, index })).toReversed()
  ) {
    const row = entry.row;
    const sender = row.fromPrincipal;
    // A local number distinguishes senders without converting a principal to text.
    const number = senders.get(sender) ?? entry.index;
    senders.set(sender, number);
    const key = `${number} ${row.id}`;
    if (seen.get(key) !== true) {
      seen.set(key, true);
      const count = counts.get(sender) ?? 0;
      if (
        count < OFFERS_PER_SENDER &&
        !hidden.has(sender) && !decided.has(row)
      ) {
        counts.set(sender, count + 1);
        listed.set(row, true);
      }
    }
  }
  return offers.filter((row) => listed.get(row) === true).slice(-ACTIVE_OFFERS);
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
  const listed = new Set(
    listedOffers(state.offers, state.choices, state.blocked),
  );
  const drop = state.offers.filter((row) => !listed.has(row));
  // No decided delivery can be in the list.
  for (const choice of state.choices) state.choices.remove(choice);
  for (const row of drop) state.offers.remove(row);
});

export { blockSender, dismissOffer, offer, pruneOffers, unblockSender };
