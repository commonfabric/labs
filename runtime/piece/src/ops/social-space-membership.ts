/**
 * The membership acts on a social space, made by the host as an `OWNER` of
 * the space, one person at a time: offering the space to one of a person's
 * profiles, and removing a principal from the space. An offer grants the
 * profile's principal access, adds the profile to the space's roster through
 * the root's `addParticipant` when the root has one, and delivers the offer to
 * the profile's private inbox, where the recipient's share intake (`share-intake.ts`) takes it up.
 * A removal takes the principal's entry out of the space's access list. An
 * invitation addressed to a profile names the addressee
 * {@link profileAddressee} reads from the profile's label.
 *
 * Both acts refuse the acting principal's own Home space, and a space that
 * declares a kind that is not social, since a runtime acting as a person holds
 * `OWNER` in spaces that are theirs alone (Home, their profiles, their
 * private inbox), where a grant would expose them. An offer also vets the
 * space as the share intake vets an offered one, root included; a removal,
 * which can only narrow who reaches the space, does not, so that no state of
 * a root keeps an owner from taking someone's access away. Nothing here is
 * reachable from pattern code. `docs/features/private-inbox.md`
 * describes the whole arrangement.
 */

import type { JSONSchema, SpaceGrantLevel } from "@commonfabric/api";
import type { DID } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import type { InviteAddressee } from "@commonfabric/memory/space-invites";
import {
  type AccessChangeRefusal,
  accessChangeRefusal,
  AccessChangeRefusedError,
  ACLManager,
  type Cell,
  isCell,
  normalizeSpaceHost,
  type Runtime,
} from "@commonfabric/runner";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { callVerb, pieceVerbs, type VerbCall } from "../verb-call.ts";
import { verbEventTakesField } from "../verb-input.ts";
import { profileInboxOf } from "./private-inbox.ts";
import { representedPrincipalsOf } from "./profile-space-root.ts";
import { ADMITTED_SPACE_KINDS } from "./share-intake.ts";
import { accessRefused } from "./space-access.ts";
import {
  CHAT_ROOM_SPACE_KIND,
  LOOM_SPACE_KIND,
  type SpaceRefusal,
  vetSpace,
} from "./space-vetting.ts";

/**
 * Why an act on a space is refused before it changes anything:
 *
 * - `home-space`: the space is the acting principal's own Home space;
 * - `space-not-social`: the space declares a kind other than `fabrichat-room`
 *   or `loom`, the kinds the share intake admits, or declares none and its
 *   root is not a Loom's, as a Loom space created before kinds were declared
 *   has;
 * - `principal-invalid`, `space-entry` and `actor-entry`: the principal is
 *   not a DID, is the space's own DID, or is the acting principal, none of
 *   whose entries an act changes;
 * - a refusal `vetSpace()` gives the space as a space of its kind, for the
 *   acting principal, such as `recipient-access-refused` when it cannot write
 *   there, or `space-root-missing` for a room without its root.
 */
export type SocialSpaceRefusal =
  | "space-not-social"
  | Extract<
    AccessChangeRefusal,
    "home-space" | "principal-invalid" | "space-entry" | "actor-entry"
  >
  | SpaceRefusal;

/** What an offer offers: the access it grants, and its `id` and `title`. */
export interface SocialSpaceOffer {
  /** The level the principal is granted at least. */
  access: SpaceGrantLevel;

  /**
   * The offer's `id`, which the recipient's inbox keeps one offer per sender
   * under, so that sending the same offer again adds no second one.
   */
  id: string;

  /** The title the offer shows the recipient. */
  title: string;
}

/**
 * Whom an offer is for: a principal, and the profile through which it is
 * offered, whose label has to say it represents that principal. The inbox the
 * offer is sent to is the one the profile points at.
 */
export interface SocialSpaceOfferDestination {
  /** The principal granted access. */
  principal: DID;

  /**
   * The principal's profile, added to the roster and named by the offer
   * unless `toProfile` says otherwise.
   */
  profile: Cell<unknown>;

  /**
   * Whether the principal is granted the level, `true` unless given. With
   * `false` the access list is read and never written: an offer made again
   * after an answer was lost, which must not restore access someone removed
   * meanwhile. Then a principal who no longer holds the level is answered
   * with `granted: false` and no error, and nothing more is done.
   */
  grant?: boolean;

  /**
   * The profile the offer names as the one it is for: the space of
   * `profile`, unless given. `null` names none, an offer to the person, for a
   * sender who knows the person by a principal several of their profiles
   * share and chose none of them. A DID has to be the space of `profile`.
   */
  toProfile?: DID | null;
}

/**
 * The step of an offer that failed, as {@link offerSocialSpace} takes them in
 * order:
 *
 * - a {@link SocialSpaceRefusal}, which left everything as it was;
 * - `profile-unavailable`: this runtime is refused the profile's space, so
 *   whose profile it is is unknown, and nothing was granted;
 * - `profile-principal-mismatch`: the profile's label does not say it
 *   represents the principal, and the principal alone, so the grant and the
 *   offer would go to two different people, or the destination's `toProfile`
 *   names a profile other than its `profile`, and nothing was granted;
 * - `inbox-unavailable`: the profile's inbox pointer could not be read, so
 *   whether it points at an inbox is unknown, and nothing was granted;
 * - `no-inbox`: the profile points at no inbox, and nothing was granted;
 * - `grant`: the access list was not changed to grant the principal the
 *   level, or after the change does not grant it, or the acting principal
 *   holds no `OWNER` there, whether or not the list needed a change; an
 *   observe-only offer that finds the level not held is no failure;
 * - `roster`: the root could not be read, or its `addParticipant` was not
 *   sent, its handling failed, or its outcome was withheld from this
 *   runtime, so that whether it committed is not known, though `listed`
 *   reads `false`. A root that has no `addParticipant` at all is no failure:
 *   the offer goes on to delivery with `listed: false`;
 * - `deliver`: the inbox's `receive` was not sent, or its handling failed; a
 *   handling whose outcome is withheld goes on to the confirmation below;
 * - `unconfirmed`: `receive` was handled, and the inbox's offers hold no row
 *   for the offer as sent.
 */
export type SocialSpaceOfferError =
  | SocialSpaceRefusal
  | "profile-unavailable"
  | "profile-principal-mismatch"
  | "inbox-unavailable"
  | "no-inbox"
  | "grant"
  | "roster"
  | "deliver"
  | "unconfirmed";

/**
 * What came of an offer: whether the principal holds the level, whether the
 * profile was added to the roster, whether the offer was delivered and found
 * in the inbox, the inbox it was sent to, and, when a step failed, which, and
 * what went wrong there. An offer with no `error` was granted and delivered,
 * and listed unless its root has no `addParticipant`; an observe-only one
 * that found the level not held did none of the three.
 */
export interface SocialSpaceOfferOutcome {
  /** Whether the principal's own entry grants at least the level. */
  granted: boolean;

  /**
   * Whether the root's `addParticipant` handling of the profile settled here,
   * with an outcome this runtime was told.
   */
  listed: boolean;

  /** Whether the inbox's offers hold the offer as sent. */
  delivered: boolean;

  /** The inbox the offer is for, once it is known. */
  inbox?: Cell<unknown>;

  /** The step that failed, if one did. */
  error?: SocialSpaceOfferError;

  /** What went wrong at that step, when there is more to say. */
  detail?: string;
}

/**
 * Offers `space` to a principal through one of its profiles, as an `OWNER` of
 * the space, the principal `runtime` acts as, and returns what came of it.
 * The profile is the one checked as the principal's, listed on the roster,
 * and whose inbox the offer goes to; the offer names it as the one it is for,
 * or names none when the destination's `toProfile` is `null` or the inbox
 * takes no `toProfile`. In order, stopping at the first step that fails:
 *
 * 1. refuses the space or the principal for a {@link SocialSpaceRefusal},
 *    vetting the space as the share intake vets an offered one, which reads
 *    the kind it declares, and runs none of its code;
 * 2. reads whom the profile represents, as its label says
 *    (`representedPrincipalsOf()`), and refuses a profile that is not the
 *    principal's alone, so that the grant and the offer go to one person;
 * 3. reads the inbox the profile points at, so that a profile with no inbox
 *    is answered with nothing granted;
 * 4. grants the principal at least `offer.access`, by its own entry, leaving
 *    a higher level as it is, and writing that entry at no less than the
 *    grant to every principal (`"*"`) gives, through `ACLManager.change()`,
 *    which holds the change to the rules a handler's `grantSpaceAccess()` is
 *    held to; or, when the destination's `grant` is `false`, reads the list
 *    through the same call, writing nothing, and stops, with no error, when
 *    the principal's own entry does not hold the level, a decision made after
 *    the profile and inbox steps above, whose errors come first;
 * 5. adds the profile to the roster, through the space root's
 *    `addParticipant`, started in `runtime` when it is not running, or, when
 *    the root has no `addParticipant`, as a Loom made before the roster was
 *    added has none, leaves it unlisted and goes on;
 * 6. sends the offer to the inbox's `receive`, naming the space's social
 *    kind, the one it declares or `loom` for a Loom space declaring none,
 *    this runtime's host, the acting principal as its sender, and as
 *    `toProfile` the profile's space, or no profile when the destination's
 *    `toProfile` is `null`, and confirms it in the inbox's offers. An inbox
 *    whose `receive` takes no `toProfile`, as one still running a program
 *    from before offers named a profile does, is sent the offer without one.
 *
 * Every step leaves what it does in place when it has been done already, so
 * an offer made again after a failure resumes it: a grant held already is
 * left as it is, the roster lists a profile once, and the inbox keeps one
 * offer per sender and `id`.
 *
 * @throws When `runtime` acts for no principal of its own, as a serving
 *   runtime does; when reading what vetting needs fails other than by a
 *   refusal of access; or when the host cannot tell the space's kind.
 */
export async function offerSocialSpace(
  runtime: Runtime,
  space: DID,
  offer: SocialSpaceOffer,
  destination: SocialSpaceOfferDestination,
): Promise<SocialSpaceOfferOutcome> {
  const outcome: SocialSpaceOfferOutcome = {
    granted: false,
    listed: false,
    delivered: false,
  };
  const actor = actingPrincipalOf(runtime);
  const { principal } = destination;
  const profile = destination.profile.resolveAsCell();
  const vetted = await vetSocialSpace(runtime, space, actor, principal);
  if (!("root" in vetted)) return { ...outcome, error: vetted.refusal };
  const { root, kind } = vetted;

  await profile.sync();
  const represented = await representedPrincipalsOf(runtime, profile);
  if (accessRefused(runtime, profile.space)) {
    return { ...outcome, error: "profile-unavailable" };
  }
  if (
    represented?.length !== 1 || represented[0] !== principal ||
    (destination.toProfile != null && destination.toProfile !== profile.space)
  ) return { ...outcome, error: "profile-principal-mismatch" };

  let inbox;
  try {
    inbox = await profileInboxOf(runtime, profile);
  } catch (error) {
    return {
      ...outcome,
      error: "inbox-unavailable",
      detail: describeFailure(error),
    };
  }
  if (inbox === undefined) return { ...outcome, error: "no-inbox" };
  outcome.inbox = inbox;

  let acl: ACL;
  try {
    acl = await new ACLManager(runtime, space).change(
      actor,
      (current) => {
        if (destination.grant === false) return [];
        // The principal's own entry overrides the grant to every principal,
        // so it is written at no less than what that grant gives them.
        const own = current[principal];
        const effective = own ?? current["*"];
        if (rankOf(own) >= rankOf(offer.access)) return [];
        return [{
          principal,
          level: effective !== undefined &&
              rankOf(effective) > rankOf(offer.access)
            ? effective
            : offer.access,
        }];
      },
    );
  } catch (error) {
    return { ...outcome, error: "grant", detail: describeFailure(error) };
  }
  outcome.granted = rankOf(acl[principal]) >= rankOf(offer.access);
  if (!outcome.granted) {
    return destination.grant === false
      ? outcome
      : { ...outcome, error: "grant" };
  }

  try {
    await root.sync();
  } catch (error) {
    return { ...outcome, error: "roster", detail: describeFailure(error) };
  }
  if (root.key("addParticipant").getRaw() !== undefined) {
    const listing = await callVerb(
      runtime,
      root.getAsNormalizedFullLink(),
      "addParticipant",
      { profile: profile.getAsLink() },
    );
    if (listing.status !== "settled") {
      return { ...outcome, error: "roster", detail: listing.message };
    }
    outcome.listed = true;
  }

  const host = normalizeSpaceHost(new URL(runtime.apiUrl).origin).origin;
  const receiver = inbox.resolveAsCell();
  const sent: SentOffer = {
    kind,
    id: offer.id,
    space,
    host,
    ownerOrigin: host,
    title: offer.title,
    from: actor,
    sharedAt: Date.now(),
    ...(await receiveTakesToProfile(runtime, receiver)
      ? {
        toProfile: destination.toProfile === null
          ? null
          : { space: profile.space },
      }
      : {}),
  };
  const delivery = await callVerb(
    runtime,
    receiver.getAsNormalizedFullLink(),
    "receive",
    sent,
  );
  if (!deliveredOrWithheld(delivery)) {
    return { ...outcome, error: "deliver", detail: delivery.message };
  }
  if (!await holdsOffer(inbox, sent)) {
    return { ...outcome, error: "unconfirmed" };
  }
  outcome.delivered = true;
  return outcome;
}

/**
 * What came of a removal: whether the access list named the principal, whose
 * entry it then no longer holds, or why the removal was refused, changing
 * nothing. Besides a {@link SocialSpaceRefusal}, a removal is refused as
 * `not-owner` when the acting principal holds no `OWNER` in the space, and as
 * `no-concrete-owner` when it would leave the space with no concrete `OWNER`.
 */
export type SocialSpaceRemoval =
  | { removed: boolean }
  | {
    refused:
      | SocialSpaceRefusal
      | Extract<AccessChangeRefusal, "not-owner" | "no-concrete-owner">;
  };

/**
 * Removes `principal`'s entry from the access list of `space`, as an `OWNER`
 * of the space, the principal `runtime` acts as. It is refused for a
 * principal `accessChangeRefusal()` refuses (`home-space`,
 * `principal-invalid`, `space-entry`, `actor-entry`), for a space this
 * runtime is refused (`recipient-access-refused`), and for one declaring a
 * kind the share intake does not admit (`space-not-social`), read from the
 * space's genesis commit alone. Nothing of the space's root is read, so a
 * social space whose root fails the checks an offer makes can still have
 * someone removed. The change is made through `ACLManager.change()`, which holds it to
 * the rules a handler's `revokeSpaceAccess()` is held to, `not-owner` and
 * `no-concrete-owner` among them. The roster is left as it is: a profile it
 * lists whose principal holds no access is no member.
 *
 * @throws When `runtime` acts for no principal of its own, as a serving
 *   runtime does; when reading the space's kind fails other than by a
 *   refusal of access; or when the change fails other than by a refusal.
 */
export async function removeFromSocialSpace(
  runtime: Runtime,
  space: DID,
  principal: DID,
): Promise<SocialSpaceRemoval> {
  const actor = actingPrincipalOf(runtime);
  const refusal = await removalRefusal(runtime, space, actor, principal);
  if (refusal !== undefined) return { refused: refusal };
  let removed = false;
  try {
    await new ACLManager(runtime, space).change(actor, (current) => {
      removed = principal in current;
      return removed ? [{ principal, level: undefined }] : [];
    });
  } catch (error) {
    if (
      error instanceof AccessChangeRefusedError &&
      (error.code === "not-owner" || error.code === "no-concrete-owner")
    ) return { refused: error.code };
    throw error;
  }
  return { removed };
}

/**
 * Why {@link profileAddressee} names no addressee:
 *
 * - `profile-unavailable`: this runtime is refused the profile's space, so
 *   whose profile it is is unknown;
 * - `not-a-profile`: the space has no root in it, or its root's label does
 *   not say it represents one principal alone.
 */
export type ProfileAddresseeRefusal = "profile-unavailable" | "not-a-profile";

/**
 * The addressee of an invitation for the profile that is the root of `space`:
 * the profile's space, and the one principal its label says it represents, as
 * `representedPrincipalsOf()` reads it for an offer. The invitation service
 * admits that principal alone to an invitation addressed to it, and takes the
 * pairing of the two as the issuer's claim, so an issuer reads it here rather
 * than naming a principal of its own.
 *
 * @throws When a read fails other than by a refusal of access, or the label
 *   is stored in a form this build cannot interpret.
 */
export async function profileAddressee(
  runtime: Runtime,
  space: DID,
): Promise<
  { addressee: InviteAddressee } | {
    refused: ProfileAddresseeRefusal;
  }
> {
  const found = await profileIn(runtime, space);
  return "refused" in found ? found : { addressee: found.addressee };
}

/**
 * Like {@link offerSocialSpace}, except that the destination is named by
 * `profile`, the space whose root is the profile: the offer is for the one
 * principal {@link profileAddressee} reads for it, through that profile, and
 * names it. A space that names no addressee is refused as
 * {@link profileAddressee} refuses it, changing nothing.
 *
 * @throws What {@link offerSocialSpace} and {@link profileAddressee} throw.
 */
export async function offerSocialSpaceToProfile(
  runtime: Runtime,
  space: DID,
  offer: SocialSpaceOffer,
  profile: DID,
): Promise<
  SocialSpaceOfferOutcome | { refused: ProfileAddresseeRefusal }
> {
  const found = await profileIn(runtime, profile);
  if ("refused" in found) return found;
  return await offerSocialSpace(runtime, space, offer, {
    principal: found.principal,
    profile: found.root,
  });
}

/**
 * Helper for {@link profileAddressee} and {@link offerSocialSpaceToProfile},
 * which returns the root of `space`, when it is a profile, with the principal
 * it represents and the addressee {@link profileAddressee} names for it, or
 * why it names none.
 */
async function profileIn(
  runtime: Runtime,
  space: DID,
): Promise<
  { addressee: InviteAddressee; principal: DID; root: Cell<unknown> } | {
    refused: ProfileAddresseeRefusal;
  }
> {
  const slot = runtime.getSpaceCell(space).key("defaultPattern");
  await slot.sync();
  if (accessRefused(runtime, space)) return { refused: "profile-unavailable" };
  const root = slot.getRaw() === undefined
    ? undefined
    : (slot.get() as Cell<unknown> | undefined)?.resolveAsCell();
  if (root === undefined || root.space !== space) {
    return { refused: "not-a-profile" };
  }
  await root.sync();
  const represented = await representedPrincipalsOf(runtime, root);
  if (accessRefused(runtime, space)) return { refused: "profile-unavailable" };
  if (represented?.length !== 1) return { refused: "not-a-profile" };
  const principal = represented[0];
  return { addressee: { principal, profile: space }, principal, root };
}

/**
 * The principal `runtime` acts as.
 *
 * @throws When it acts for none of its own, as a serving runtime does.
 */
function actingPrincipalOf(runtime: Runtime): DID {
  const actor = runtime.actingPrincipalFor();
  if (actor === undefined) {
    throw new Error(
      "A membership act on a social space needs a runtime acting as a " +
        "principal of its own",
    );
  }
  return actor;
}

/**
 * Helper for {@link removeFromSocialSpace}, which returns why `actor` may not
 * remove `principal`'s entry from the access list of `space`, before the list
 * itself is read, or `undefined` when nothing but the list can refuse it.
 */
async function removalRefusal(
  runtime: Runtime,
  space: DID,
  actor: DID,
  principal: DID,
): Promise<SocialSpaceRefusal | undefined> {
  const refusal = accessChangeRefusal(space, principal, actor);
  if (refusal !== undefined) return refusal;
  let declared;
  try {
    declared = await runtime.spaceKind(space);
  } catch (error) {
    if (accessRefused(runtime, space)) return "recipient-access-refused";
    throw error;
  }
  if (accessRefused(runtime, space)) return "recipient-access-refused";
  return declared === undefined || ADMITTED_SPACE_KINDS.has(declared)
    ? undefined
    : "space-not-social";
}

/**
 * Helper for {@link offerSocialSpace}, which returns what
 * {@link socialSpaceOf} returns for `space`, once the access-list entry of
 * `principal` is one `actor` may change there.
 */
async function vetSocialSpace(
  runtime: Runtime,
  space: DID,
  actor: DID,
  principal: DID,
): Promise<
  { root: Cell<unknown>; kind: SocialSpaceKind } | {
    refusal: SocialSpaceRefusal;
  }
> {
  const refusal = accessChangeRefusal(space, principal, actor);
  if (refusal !== undefined) return { refusal };
  return await socialSpaceOf(runtime, space, actor);
}

/** The kinds of social space, the kinds the share intake admits. */
export type SocialSpaceKind =
  | typeof CHAT_ROOM_SPACE_KIND
  | typeof LOOM_SPACE_KIND;

/**
 * Returns the root of `space` and the kind it declares, the kind an offer of
 * it names, when the space is a social space as `actor` reads it, or the
 * reason it is not one. The space is vetted as a `fabrichat-room`, and, when
 * it declares another kind or none, as a `loom`, whose contract admits a
 * space declaring none. The refusals are the space's own among those
 * {@link SocialSpaceRefusal} lists: `space-not-social`, and a refusal
 * `vetSpace()` gives the space as a space of its kind, such as
 * `recipient-access-refused` for an `actor` who cannot write there.
 *
 * @throws When reading what vetting needs fails other than by a refusal of
 *   access, or when the host cannot tell the space's kind.
 */
export async function socialSpaceOf(
  runtime: Runtime,
  space: DID,
  actor: DID,
): Promise<
  { root: Cell<unknown>; kind: SocialSpaceKind } | {
    refusal: "space-not-social" | SpaceRefusal;
  }
> {
  const room = await vetSpace(runtime, space, actor, CHAT_ROOM_SPACE_KIND);
  if (isCell(room)) return { root: room, kind: CHAT_ROOM_SPACE_KIND };
  if (room !== "space-kind-mismatch" && room !== "space-kind-undeclared") {
    return { refusal: room };
  }
  const loom = await vetSpace(runtime, space, actor, LOOM_SPACE_KIND);
  if (isCell(loom)) return { root: loom, kind: LOOM_SPACE_KIND };
  // A space declaring no kind is a social one only as a Loom, so a root that
  // is missing or no Loom's says it is not one.
  const notSocial = loom === "space-kind-mismatch" ||
    (room === "space-kind-undeclared" &&
      (loom === "space-root-missing" || loom === "space-root-mismatch"));
  return { refusal: notSocial ? "space-not-social" : loom };
}

/**
 * Whether `call`, the call of an inbox's `receive`, may have delivered the
 * offer: it settled, or it was handled with its outcome withheld from this
 * runtime, as the handling of a handler that reads data the space does not
 * admit is. A withheld handling may or may not have committed, so the
 * delivery is then confirmed, as any is, by reading the inbox's offers.
 */
function deliveredOrWithheld(
  call: VerbCall,
): call is Extract<VerbCall, { status: "settled" | "withheld" }> {
  return call.status === "settled" || call.status === "withheld";
}

/** The order of the access levels, by what each lets its holder do. */
const LEVEL_RANKS: ReadonlyMap<unknown, number> = new Map([
  ["READ", 1],
  ["WRITE", 2],
  ["OWNER", 3],
]);

/** The rank of `level`, an access-list entry, which is 0 for none. */
function rankOf(level: unknown): number {
  return LEVEL_RANKS.get(level) ?? 0;
}

/** The event an offer sends to an inbox's `receive`. */
interface SentOffer {
  kind: string;
  id: string;
  space: DID;
  host: string;
  ownerOrigin: string;
  title: string;
  from: DID;
  sharedAt: number;

  /** The profile the offer is for, `null` for none, absent for an inbox
   * whose `receive` takes no `toProfile`. */
  toProfile?: { space: DID } | null;
}

/**
 * Whether the `receive` of `inbox` takes a `toProfile`. An inbox still
 * running a program from before offers named a profile declares none, and is
 * sent its offer without one, as an offer naming no profile of the
 * recipient's; `docs/features/private-inbox.md` says how a reader takes such
 * an offer. An inbox whose verbs cannot be read, or that has no `receive`, is
 * taken to take one, so that the call to `receive` reports what is wrong with
 * it.
 */
async function receiveTakesToProfile(
  runtime: Runtime,
  inbox: Cell<unknown>,
): Promise<boolean> {
  let receive;
  try {
    receive = (await pieceVerbs(runtime, inbox)).find((verb) =>
      verb.name === "receive"
    );
  } catch {
    return true;
  }
  return receive === undefined ||
    verbEventTakesField(
      receive.inputSchema === true
        ? undefined
        : receive.inputSchema as JSONSchema,
      "toProfile",
    );
}

/**
 * Whether the offers `inbox` holds include `sent`: a row with its `id`, its
 * sender and its space, naming its `toProfile` when it was sent one.
 */
async function holdsOffer(
  inbox: Cell<unknown>,
  sent: SentOffer,
): Promise<boolean> {
  const offers = await inbox.key("offers").asSchema(OFFERS_SCHEMA).pull();
  return Array.isArray(offers) &&
    offers.some((row) =>
      isObjectNotArray(row) && row.id === sent.id && row.from === sent.from &&
      row.space === sent.space &&
      (sent.toProfile === undefined ||
        (sent.toProfile === null
          ? row.toProfile === null
          : isObjectNotArray(row.toProfile) &&
            row.toProfile.space === sent.toProfile.space))
    );
}

/** Every row of an inbox's offers, as stored. */
const OFFERS_SCHEMA = { type: "array", items: true } as const;
