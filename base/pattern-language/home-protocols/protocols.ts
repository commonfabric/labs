/** Client steps for joining, leaving and offering a space across two commits. */

import { deriveProtocolEventId } from "./event-id.ts";

export { deriveProtocolEventId };

/** A user-approved join. Only redemption receives the optional secret. */
export interface JoinRequest {
  spaceId: Uint8Array;
  invitationId: Uint8Array;
  title: string;
  secret?: Uint8Array;
}

/** The membership and root returned by the target's original redemption. */
export interface Redemption {
  role: "reader" | "writer" | "owner";
  rootAddress: string;
}

/** Each write resolves on commit or redelivery and rejects on refusal. */
export interface JoinClient<Frame> {
  /** Redeems as the authenticated principal in the target space. */
  redeem(
    spaceId: Uint8Array,
    eventId: Uint8Array,
    invitationId: Uint8Array,
    secret?: Uint8Array,
  ): Promise<Redemption>;

  /** Invokes the owner's Home verb. The handler stamps the commit time. */
  recordSpace(
    eventId: Uint8Array,
    row: Redemption & { spaceId: string; title: string },
  ): Promise<void>;

  /** Resolves with the subscription's first frame. */
  openRoot(
    spaceId: Uint8Array,
    requestId: Uint8Array,
    rootAddress: string,
  ): Promise<Frame>;
}

/** Copies identifiers so an asynchronous caller cannot change later steps. */
function identifier(value: Uint8Array, length: number): Uint8Array {
  if (value.length !== length) {
    throw new RangeError("Invalid identifier length.");
  }
  return Uint8Array.from(value);
}

/** Replays from redemption on every attempt, including on a new device. */
export async function runJoinProtocol<Frame>(
  client: JoinClient<Frame>,
  request: JoinRequest,
): Promise<Frame> {
  const space = identifier(request.spaceId, 32);
  const invitation = identifier(request.invitationId, 16);
  const { title, secret } = request;
  const { role, rootAddress } = await client.redeem(
    space.slice(),
    deriveProtocolEventId(invitation, "redeem"),
    invitation.slice(),
    secret,
  );
  await client.recordSpace(
    deriveProtocolEventId(invitation, "record-home-space"),
    {
      spaceId: space.toHex(),
      title,
      role,
      rootAddress,
    },
  );
  return client.openRoot(
    space,
    deriveProtocolEventId(invitation, "open-root"),
    rootAddress,
  );
}

/** Membership removal and cleanup in the same principal's Home. */
export interface LeaveClient {
  /**
   * Reads the owner's Home spaces view and returns the matching row ID.
   * Return undefined only after confirming absence in both spaces.
   */
  membershipRow(spaceId: string): Promise<Uint8Array | undefined>;

  /** Resolves on commit or confirmed absence of the principal's own entry. */
  leave(spaceId: Uint8Array, eventId: Uint8Array): Promise<void>;

  /** Removes only the observed row after the target step succeeds. */
  removeSpace(
    eventId: Uint8Array,
    row: { spaceId: string; membershipRowId: string },
  ): Promise<void>;
}

/** Derives both steps from the Home row that survives until cleanup commits. */
export async function runLeaveProtocol(
  client: LeaveClient,
  spaceId: Uint8Array,
): Promise<void> {
  const space = identifier(spaceId, 32);
  const row = await client.membershipRow(space.toHex());
  if (row === undefined) return;
  const membership = new Uint8Array(64);
  membership.set(space);
  membership.set(identifier(row, 32), 32);
  const membershipRowId = membership.subarray(32).toHex();
  await client.leave(space.slice(), deriveProtocolEventId(membership, "leave"));
  await client.removeSpace(
    deriveProtocolEventId(membership, "remove-home-space"),
    {
      spaceId: space.toHex(),
      membershipRowId,
    },
  );
}

/** Terms shown to the owner for a single-use addressed invitation. */
export interface OfferRequest {
  spaceId: Uint8Array;
  invitationId: Uint8Array;
  receiver: Uint8Array;
  role: "reader" | "writer";
  expiresAtMs: number;
  note: string;
}

/** The sender's authenticated access to the target and recipient's Home. */
export interface OfferClient {
  /** Issues the reviewed terms with the receiver as the sole addressee. */
  invite(eventId: Uint8Array, terms: OfferRequest & { uses: 1 }): Promise<void>;

  /** Invokes the recipient's append-only verb as the authenticated sender. */
  deliverOffer(
    receiver: Uint8Array,
    eventId: Uint8Array,
    offer: { targetSpace: string; invitationId: string; note: string },
  ): Promise<void>;
}

/** Delivers an offer only after the addressed invitation commits. */
export async function runOfferProtocol(
  client: OfferClient,
  request: OfferRequest,
): Promise<void> {
  const space = identifier(request.spaceId, 32);
  const invitation = identifier(request.invitationId, 16);
  const receiver = identifier(request.receiver, 32);
  const { note, role, expiresAtMs } = request;
  await client.invite(deriveProtocolEventId(invitation, "offer-invite"), {
    spaceId: space,
    invitationId: invitation.slice(),
    receiver: receiver.slice(),
    role,
    expiresAtMs,
    note,
    uses: 1,
  });
  await client.deliverOffer(
    receiver,
    deriveProtocolEventId(invitation, "deliver-offer"),
    {
      targetSpace: space.toHex(),
      invitationId: invitation.toHex(),
      note,
    },
  );
}
