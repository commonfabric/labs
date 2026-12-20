// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** The space directory and incoming invitations of a single-owner Home. */

// deno-lint-ignore cf-package/no-self-import -- Use the public authoring module.
import {
  type AdmitsSender,
  type Default,
  handler,
  type MaxConfidentiality,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

interface Space {
  spaceId: string;
  rootAddress: string;
  title: string;
  role: string;
  joinedAt: number;
}

interface Offer {
  fromPrincipal: Principal;
  targetSpace: string;
  invitationId: string;
  note: string;
  status: string;
}

interface HomeState {
  owner: Principal;
  spaces: Default<Space[], []>;
  // An empty ceiling within this private space lets the owner read every
  // delivery. A sender needs an explicit user clause to read a row.
  offers: MaxConfidentiality<Default<Offer[], []>, readonly []>;
}

function requireOwner(owner: Principal, issuer: Principal): void {
  if (issuer !== owner) throw new Error("Only the Home owner can do that.");
}

const recordSpace = handler<
  { spaceId: string; rootAddress: string; title: string; role: string },
  Pick<HomeState, "owner" | "spaces">
>(({ spaceId, rootAddress, title, role }, s, { issuer, time }) => {
  requireOwner(s.owner, issuer);
  const row = s.spaces.find((r) => r.spaceId === spaceId);
  // A distinct join event always gets a fresh row, even during cleanup.
  if (row !== undefined) s.spaces.remove(row);
  s.spaces.push({ spaceId, rootAddress, title, role, joinedAt: time });
});

const removeSpace = handler<
  { membership: Space; spaceId: string },
  Pick<HomeState, "owner" | "spaces">
>(
  ({ membership, spaceId }, s, { issuer }) => {
    requireOwner(s.owner, issuer);
    const row = s.spaces.find((r) => r.spaceId === spaceId);
    if (row !== undefined && row === membership) s.spaces.remove(row);
  },
);

// Delivery only appends. Reading other offers would make the outcome
// depend on what other senders have written.
const deliverOffer = handler<
  AdmitsSender<{ targetSpace: string; invitationId: string; note: string }>,
  Pick<HomeState, "offers">
>(({ targetSpace, invitationId, note }, s, { issuer }) => {
  s.offers.push({
    fromPrincipal: issuer,
    targetSpace,
    invitationId,
    note,
    status: "pending",
  });
});

type Inbox = Pick<HomeState, "owner" | "offers">;

const acceptOffer = handler<{ offer: Offer }, Inbox>(
  ({ offer }, s, { issuer }) => {
    requireOwner(s.owner, issuer);
    const row = s.offers.find((r) => r === offer);
    if (row !== undefined && row.status === "pending") row.status = "accepted";
  },
);

const dismissOffer = handler<{ offer: Offer }, Inbox>(
  ({ offer }, s, { issuer }) => {
    requireOwner(s.owner, issuer);
    const row = s.offers.find((r) => r === offer);
    if (row !== undefined && row.status === "pending") row.status = "dismissed";
  },
);

/** Lists spaces and pending offers for the owner of this Home. */
export const Home = pattern((s: PatternState<HomeState>, { viewer }) => {
  const spaces = s.spaces.filter((_) => viewer === s.owner);
  const activeOffers = s.offers.filter((row) =>
    viewer === s.owner && row.status === "pending"
  );
  return {
    // Installation reads the minimum roles from this constant view.
    verbRoles: {
      acceptOffer: "owner",
      deliverOffer: "sender",
      dismissOffer: "owner",
      recordSpace: "owner",
      removeSpace: "owner",
    },
    spaces: spaces.map((row) => ({ membership: row, spaceId: row.spaceId })),
    activeOffers,
    inboxSummary: activeOffers.length,
    recordSpace: recordSpace(s),
    removeSpace: removeSpace(s),
    deliverOffer: deliverOffer(s),
    acceptOffer: acceptOffer(s),
    dismissOffer: dismissOffer(s),
    [UI]: (
      <section>
        <h2>My spaces</h2>
        {spaces.map((row) => <p>{row.title} · {row.role}</p>)}
        <h2>Offers ({activeOffers.length})</h2>
        {activeOffers.map((row) => <p>{row.note}</p>)}
      </section>
    ),
  };
});
