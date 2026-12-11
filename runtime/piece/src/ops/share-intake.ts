/**
 * The host's share intake: it follows the offers in the private inboxes Home
 * holds and retains, vets each one as the owner, and registers each offer that
 * passes in Home's shared-space catalog through Home's `registerSharedSpace`
 * stream, then has Home's chat manager accept each room it newly registers.
 * Neither writes in the offered space: a sender who offers it through one of
 * the owner's profiles lists that profile on its roster as they make the
 * offer, and a visit to the space lists an owner the roster misses. A notice
 * that a room the catalog lists changed has the chat manager read the room's
 * title again. Vetting reads the offered space's access list, the kind it
 * declares, and its root, which a Home handler cannot do;
 * `docs/features/private-inbox.md` describes the whole arrangement.
 */

import type { DID } from "@commonfabric/identity";
import { isWellFormedDID } from "@commonfabric/identity/did";
import {
  type Cancel,
  type Cell,
  isCell,
  type NormalizedFullLink,
  normalizeSpaceHost,
  type Runtime,
  sendEvent,
} from "@commonfabric/runner";
import { getLogger } from "@commonfabric/logger";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { sendVerbEvent } from "../verb-call.ts";
import { inboxPieceLinkSchema } from "./private-inbox.ts";
import {
  CHAT_ROOM_SPACE_KIND,
  followSpaceState,
  isWriter,
  LOOM_SPACE_KIND,
  type SpaceRefusal,
  vetSpace,
} from "./space-vetting.ts";

const logger = getLogger("piece.share-intake");

/**
 * The kinds of offer the intake admits, each a kind of space, as
 * `docs/features/space-kinds.md` lists them. An offer of a kind not here is
 * refused and left in its inbox, and so is one whose space declares another
 * kind. What each asks of the space's root is the kind's contract, which
 * `vetSpace()` holds the space to.
 *
 * - `fabrichat-room`, a standalone FabriChat room's own space, whose root is
 *   the room, at the address the space's genesis commit reserves for it.
 * - `loom`, a social Loom's own space, whose root is a Loom, wherever the
 *   space links it. A Loom space created before the kind was declared
 *   declares none, and is admitted by the same root check.
 */
export const ADMITTED_SPACE_KINDS: ReadonlySet<string> = new Set([
  CHAT_ROOM_SPACE_KIND,
  LOOM_SPACE_KIND,
]);

/** Why an offer is not registered. */
export type OfferRefusal =
  | "offer-malformed"
  | "offer-kind-unknown"
  | "offer-foreign-host"
  | "sender-not-member"
  | SpaceRefusal;

/**
 * What an instance decided about an offer: `sent` to Home's
 * `registerSharedSpace`, skipped as `received` because the catalog holds its
 * receipt, or refused, for the reason given. A notice that a room changed is
 * `sent` to Home's chat manager's `joinRoom`, skipped as `notice-handled`
 * because the catalog marks it handled, or `notice-ignored`.
 */
export type OfferDecision =
  | "sent"
  | "received"
  | "notice-handled"
  | "notice-ignored"
  | OfferRefusal;

/** An offer whose envelope is well formed, as the intake registers it. */
interface VettableOffer {
  kind: string;
  id: string;
  space: DID;
  host: string;
  title: string;
  from: DID;
  sharedAt: number;

  /** The space DID of the recipient's profile the offer names, if any. */
  profile?: DID;
}

const pointerSchema = {
  type: "object",
  properties: { piece: inboxPieceLinkSchema },
} as const;

const retainedSchema = {
  type: "array",
  items: inboxPieceLinkSchema,
} as const;

// Every row, as stored, so that a malformed field reaches the vetting rather
// than being projected away, and a row that is not a record is passed over
// rather than failing the list, which would hide every other row.
const offersSchema = { type: "array", items: true } as const;

const catalogSchema = {
  type: "object",
  properties: {
    entries: { type: "object", additionalProperties: true },
    offers: { type: "object", additionalProperties: true },
    notices: { type: "object", additionalProperties: true },
  },
} as const;

// Home's observation of its profile records, read loosely, since the intake
// only asks which spaces Home records no profile for and which profiles it
// can record.
const profilesSchema = {
  type: "object",
  properties: {
    status: { type: "string" },
    spaces: { type: "object", additionalProperties: true },
    live: { type: "array", items: { type: "string" } },
  },
} as const;

/**
 * What the intake reads of Home before deciding the rows of an inbox: the
 * offers its catalog holds receipts for, by {@link offerIdentity}, with the
 * `profileConflict` each receipt carries, if any, the spaces Home records no
 * profile for, the spaces of the profiles a registration can record, the
 * spaces of the rooms the catalog lists as saved, the notices it marks
 * handled, by {@link offerIdentity}, each with the `sharedAt` its mark holds,
 * and whether the catalog could be read at all.
 */
interface HomeReceipts {
  received: Map<string, unknown>;
  unrecorded: Set<string>;
  live: Set<string>;
  rooms: Set<string>;
  noticed: Map<string, unknown>;
  catalogRead: boolean;
}

/**
 * Starts following the offers in `home`'s private inboxes, the one it holds
 * and the ones it retains, and registers in its shared-space catalog each
 * offer that passes vetting, as {@link ShareIntake} describes. `home` is a
 * Home result, and `identity` the identity it belongs to. Returns `undefined`,
 * starting nothing, for a Home without a `registerSharedSpace` stream.
 */
export function startShareIntakeOf(
  runtime: Runtime,
  home: Cell<unknown>,
  identity: DID,
  signal?: AbortSignal,
): ShareIntake | undefined {
  if (home.key("registerSharedSpace").getRaw() === undefined) return undefined;
  return new ShareIntake(runtime, home, identity, signal);
}

/**
 * Follows the offers in a Home's private inboxes and registers the ones that
 * pass vetting in its shared-space catalog. It subscribes to Home's
 * `privateInbox` and `retainedPrivateInboxes` and to each inbox's `offers`, so
 * that an inbox Home comes to hold or retain, and an offer arriving in any of
 * them, is taken up as it lands.
 *
 * An offer is skipped, without being vetted, when the catalog already holds a
 * receipt for its sender and `id`, unless the offer names a `toProfile`,
 * Home's `sharedSpaces.profiles` says Home records no profile for its space,
 * as it does for a space registered by a registration that named none, and
 * the receipt either does not say Home refused the profile
 * (`profileConflict`) or says it was not one of the person's live profiles
 * (`unknown-profile`) and `sharedSpaces.profiles` now lists it as one
 * (`live`). The instance also subscribes to `sharedSpaces.profiles`, and a
 * change there has it consider again every row of every inbox it follows,
 * so an offer refused while its profile was not yet the person's own, or
 * while the profile was retired or not yet listed, is sent again once it is
 * one of the person's live profiles, and Home records it. While that view
 * cannot be read, the scan fails and its rows are taken up again at the
 * next change, or when a lost connection to the host comes back, as below.
 * Any other offer is registered, with its sender and `id`, its `kind`, `host` and
 * `title`, and as `profile` the space of the profile its `toProfile` names,
 * if it names one, when:
 *
 * - its envelope is well formed: `space` and `from` are well-formed DIDs,
 *   `host` and a nonempty `ownerOrigin` are each an origin, as
 *   `normalizeSpaceHost()` reads one, a `toProfile` other than `null`, which
 *   says the sender named no profile, names a well-formed DID as its
 *   `space`, and every string fits the bounds the inbox cuts to;
 * - its `kind` is one of {@link ADMITTED_SPACE_KINDS};
 * - its `host` is this runtime's own, compared as `normalizeSpaceHost()`
 *   normalizes both, since that is the host whose memory this one reads;
 * - `from` holds a `WRITE` or `OWNER` entry of its own in the space's access
 *   list, a grant to every principal (`"*"`) not counting;
 * - the identity can open the space, holding `WRITE` or `OWNER` there, its own
 *   or every principal's;
 * - the space declares `kind` as its own kind, as `Runtime.spaceKind()` reads
 *   it from the space's genesis commit, or, for a `loom` offer, declares no
 *   kind. That kind is what the space's creator declared, so it classifies
 *   the space by its creator's claim;
 * - the space has a root, a piece of the space itself, and the root is what
 *   the kind's contract asks for, as `vetSpace()` holds it: for a
 *   `fabrichat-room`, the document at the address the space's genesis commit
 *   reserves for an `inSpace(..., { root: true })` root, the address
 *   `inSpaceRootCause()` derives in the space, so that a root a member with
 *   `WRITE` has linked in place of that one is refused; for a `loom`, a piece
 *   whose stored result schema is a Loom's composition.
 *
 * No code of the space's is loaded or run to vet an offer.
 *
 * Each row of an inbox is decided by its whole content, so a row naming
 * another offer's sender and `id` decides nothing about that offer. A row
 * that is not a record is passed over, unlogged, and decides nothing about
 * the rows around it. A row
 * refused for something in the row itself (its envelope, its `kind` or its
 * `host`) or for the kind its space declares, which never changes, is decided
 * for the life of the instance, and so is one Home handled once sent, or
 * skipped for its receipt, unless it is sent again for its profile as above.
 * A row whose send fails is not decided, as below. A row refused
 * for the state of its space (its access list, its root, or the result schema
 * its root stores) is vetted again when that state changes, as the instance
 * follows it (`followSpaceState`) while an inbox it follows holds a row
 * waiting on it, when the host's verdict on this identity's access to the
 * space changes (`subscribeSpaceAccessChange`), and the next time its inbox's
 * offers change. A refusal is logged once per row, under
 * `piece.share-intake`, with its reason, and so is a `conflict` Home's handler
 * returns for a row it was sent. A failure to read what vetting needs, other
 * than a refusal of access, leaves the row undecided, and so does a space
 * whose kind the host cannot tell; such a row waits on its space's state as a
 * refused one does, vetted again as the instance begins following that state
 * and then each time the state changes. A send to Home that fails, whether
 * the send throws or Home's handling of it fails, leaves the row undecided
 * too, and so does a scan that fails before reaching the row. When a
 * lost connection to the host comes back (`subscribeConnectionRestored`), the
 * instance reads again which inboxes Home holds and retains and considers
 * every row of each, so each row left undecided while it was down is taken up
 * then, or when its inbox next changes. So a lone offer is taken up once what
 * kept it waiting changes, with no other offer, profile change or restart. A
 * row sent to Home is logged at info (`offer-sent`), so the logger's counts
 * tell a send from a scan that sent nothing, and a send that fails is logged
 * as a warning (`send-failed`). Nothing consumes an offer or deletes it.
 *
 * Registration is Home's handler's, so an offer already registered under
 * another sender or `id` leaves the entry as it is, archived or not, and adds
 * a receipt for this offer. Home records the offer's profile as the one
 * acting in the space when it records none for the space, and keeps the one
 * it records when the offer names that one or none. When the offer names
 * another, or a profile that is not one of the person's live profiles, Home
 * registers the offer all the same, records the conflict in its receipt as
 * `profileConflict`, and returns a `conflict`, which the intake logs. When
 * reading whether the profile is the person's fails, the registration fails
 * and writes no receipt, and the intake sends the offer again when its inbox
 * next changes, Home's profile records change, or a lost connection to the
 * host comes back.
 *
 * Once Home's handler returns `registered`, a new entry, or a `conflict`
 * over the offer's profile whose `registration` is `registered`, for a
 * `fabrichat-room` offer, the intake sends the space's root to Home's
 * `chatManager.accept`, when Home has one, with `keepArchived` set, so that
 * the manager records the room as an acceptance from the room itself would,
 * and an entry archived since it was registered stays archived. An entry
 * already there gets no acceptance, and neither does a `loom` entry, whose
 * registration is the whole of the Loom's arrival.
 *
 * A row carrying `changes` is a notice that a room changed, which is never
 * registered and carries no room data: it says only that the room's title,
 * as its `changes` says, is to be read again. The instance acts on one when:
 *
 * - its envelope is well formed, as an offer's must be, and its `host` is
 *   this runtime's own, as an offer's must be;
 * - its `kind` is `fabrichat-room`, its `id` is `changed:` followed by its
 *   `space`, and its `changes` is a record whose `title` is `true`;
 * - Home's catalog lists that space as a saved room;
 * - the catalog's mark for its sender and `id`, under `notices`, holds a
 *   `sharedAt` other than the row's, or none, and the instance has sent no
 *   other row holding the same sender, `id` and `sharedAt`;
 * - Home's chat manager has a `joinRoom`, and the space passes the vetting a
 *   room's space does, its sender holding a `WRITE` or `OWNER` entry of its
 *   own there, as an offer's must.
 *
 * Acting on it sends the space's root to that `joinRoom` with the notice's
 * sender, `id` and `sharedAt` as `notice`, and the manager brings the title
 * the catalog lists the room under up to the room's own and writes the mark.
 * So the catalog, not the instance, holds which notices were acted on, and an
 * instance started afterwards reads no room for them; a row a sender replaces
 * with a later one is acted on again. Any other notice is ignored, its room
 * unread, for the life of the instance. While Home's catalog cannot be read,
 * a notice is left undecided, to be taken up as an offer left undecided is.
 * One whose vetting fails other than by a refusal waits on its space's state,
 * and one whose send fails is left undecided, as an offer is.
 */
export class ShareIntake {
  #runtime: Runtime;
  #home: Cell<unknown>;
  #identity: DID;
  #signal: AbortSignal | undefined;
  #host: string;
  #holders: Cancel[] = [];
  #inboxes = new Map<string, Cancel>();
  #current = new Map<string, Cell<unknown>>();
  #settled = new Map<string, OfferDecision>();
  #latest = new Map<string, RowDecision>();
  /**
   * The rows refused for the state of their space, by the address of each
   * inbox holding one, each with that space, which a change to that state
   * takes up. A row two inboxes hold waits in both.
   */
  #waiting = new Map<string, Map<string, DID>>();
  /** What follows the state of each space a row of {@link #waiting} names. */
  #spaces = new Map<DID, Cancel>();
  #logged = new Set<string>();
  /**
   * The notices this instance has sent and not seen fail, each by its
   * sender, `id` and `sharedAt`, so that another row holding one is not sent
   * again.
   */
  #noticesSent = new Set<string>();
  #holdersChanged = false;
  #everyInbox = false;
  #changedInboxes = new Set<string>();
  #draining = false;
  /**
   * How many changes the instance has been told of, and how many it had when
   * the scan under way took up the changes it scans for, so that a send that
   * fails can tell whether a change came while Home handled it.
   */
  #changes = 0;
  #scannedThrough = 0;
  #drained: Promise<void> = Promise.resolve();
  #pending = new Set<Promise<void>>();
  #stopped = false;

  /**
   * Constructs an instance following `home`'s inboxes on `runtime`, as
   * `identity`, until {@link stop} is called or `signal` aborts.
   *
   * @throws When subscribing to Home fails, having stopped what it started.
   */
  constructor(
    runtime: Runtime,
    home: Cell<unknown>,
    identity: DID,
    signal?: AbortSignal,
  ) {
    this.#runtime = runtime;
    this.#home = home;
    this.#identity = identity;
    this.#signal = signal;
    this.#host = normalizeSpaceHost(new URL(runtime.apiUrl).origin).origin;
    signal?.addEventListener("abort", () => this.stop(), { once: true });
    if (signal?.aborted) {
      this.#stopped = true;
      return;
    }
    // A sink publishes the value it starts from at once, so the first one has
    // started a scan by the time the second is made. A failure to make the
    // second stops that scan with the rest.
    const poke = () => this.#poke();
    try {
      this.#holders.push(
        home.key("privateInbox").asSchema(pointerSchema).sink(poke),
      );
      this.#holders.push(
        home.key("retainedPrivateInboxes").asSchema(retainedSchema).sink(poke),
      );
      this.#holders.push(
        home.key("sharedSpaces").key("profiles").asSchema(profilesSchema).sink(
          () => this.#poke(EVERY_INBOX),
        ),
      );
      // A read that failed while the connection was down may succeed once it
      // is back, and nothing else says when to ask again. Which reads failed
      // is not kept: what Home holds is read again, and every row of every
      // inbox considered, a decided row costing no more than its key.
      const restored = runtime.storageManager.subscribeConnectionRestored?.(
        () => {
          this.#poke();
          this.#poke(EVERY_INBOX);
        },
      );
      if (restored !== undefined) this.#holders.push(restored);
      // A space refused to this identity reads nothing until access comes
      // back, which its followed state alone may not say.
      const access = runtime.storageManager.subscribeSpaceAccessChange?.(
        (space) => this.#pokeWaitingOn(space),
      );
      if (access !== undefined) this.#holders.push(access);
    } catch (error) {
      this.stop();
      throw error;
    }
  }

  /**
   * What the instance last decided about each row naming `from` and `id`, for
   * a test to tell one refusal from another, and how many inboxes it follows.
   */
  get accessForTestingOnly(): {
    decisionsFor(from: string, id: string): OfferDecision[];
    readonly followedInboxes: number;
    readonly followedSpaces: number;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      get followedInboxes() {
        return outerThis.#inboxes.size;
      },
      get followedSpaces() {
        return outerThis.#spaces.size;
      },
      decisionsFor: (from, id) =>
        [...this.#latest.values()]
          .filter((each) => each.from === from && each.id === id)
          .map((each) => each.decision),
    };
  }

  /**
   * Resolves once every change the instance has been told of so far has been
   * taken up: each offer then in an inbox decided or left for the next change,
   * and each registration sent to Home handled and its receipt read,
   * including what a failed send takes up again. A registration whose
   * handling never settles holds it, and so do changes that keep arriving.
   */
  async idle(): Promise<void> {
    // A send that settles can start another scan, which can send again.
    while (!this.isIdle()) {
      await this.#drained;
      await Promise.all(this.#pending);
    }
  }

  /**
   * Whether {@link idle} has nothing to wait for right now: no change is
   * being taken up and no registration is awaiting its handling. A caller
   * that awaits `idle()` and then something else checks this afterwards,
   * since a change arriving during the second wait is one the first had
   * stopped watching.
   */
  isIdle(): boolean {
    return !this.#draining && this.#pending.size === 0;
  }

  /** Stops following the inboxes; an offer being vetted is not sent. */
  stop(): void {
    this.#stopped = true;
    for (const cancel of this.#holders) cancel();
    for (const cancel of this.#inboxes.values()) cancel();
    for (const cancel of this.#spaces.values()) cancel();
    this.#holders = [];
    this.#inboxes.clear();
    this.#spaces.clear();
  }

  /** Whether this instance has stopped, or its runtime begun disposal. */
  get #halted(): boolean {
    return this.#stopped || this.#signal?.aborted === true ||
      this.#runtime.writeTeardownSignal.aborted;
  }

  /**
   * Notes that the offers of the inbox at `address` changed, or, with no
   * address, that which inboxes Home holds and retains may have, or, with
   * {@link EVERY_INBOX}, that every row of every inbox followed is to be
   * considered again, and takes it up once the scan under way, if any, is
   * done. Changes arriving during a scan are taken up by one more.
   */
  #poke(address?: string | typeof EVERY_INBOX): void {
    this.#changes++;
    this.#takeUp(address);
  }

  /**
   * Has the inbox at `address`, or what {@link #poke} says of no address or
   * {@link EVERY_INBOX}, scanned once the scan under way is done, without
   * counting a change: what {@link #afterSend} replays is a change already
   * counted.
   */
  #takeUp(address?: string | typeof EVERY_INBOX): void {
    if (address === undefined) this.#holdersChanged = true;
    else if (address === EVERY_INBOX) this.#everyInbox = true;
    else this.#changedInboxes.add(address);
    if (this.#draining) return;
    this.#draining = true;
    this.#drained = this.#drain();
  }

  /** {@link #poke}s each inbox at `addresses`, once each. */
  #pokeEach(addresses: Iterable<string>): void {
    for (const address of new Set(addresses)) this.#poke(address);
  }

  /** Helper for {@link #poke}, which scans until nothing has changed since. */
  async #drain(): Promise<void> {
    try {
      while (
        (this.#holdersChanged || this.#everyInbox ||
          this.#changedInboxes.size > 0) &&
        !this.#halted
      ) {
        this.#scannedThrough = this.#changes;
        const holdersChanged = this.#holdersChanged;
        const everyInbox = this.#everyInbox;
        const changed = [...this.#changedInboxes];
        this.#holdersChanged = false;
        this.#everyInbox = false;
        this.#changedInboxes.clear();
        try {
          await this.#scan(holdersChanged, everyInbox, changed);
        } catch (error) {
          if (this.#halted) return;
          logger.warn("scan-failed", () => [
            "Reading Home's private inboxes for offers:",
            error,
          ]);
        }
      }
    } finally {
      this.#draining = false;
    }
  }

  /**
   * Follows the inboxes Home holds and retains, when `holdersChanged`, and
   * decides each row not yet decided in the inboxes at `changed`, or in every
   * inbox followed, when `everyInbox`. An inbox newly followed reports its
   * offers through its own subscription. A row waiting in a scanned inbox
   * that the inbox no longer holds waits there no more.
   */
  async #scan(
    holdersChanged: boolean,
    everyInbox: boolean,
    changed: string[],
  ): Promise<void> {
    if (holdersChanged) {
      const inboxes = await this.#currentInboxes();
      if (this.#halted) return;
      this.#current = inboxes;
      this.#follow(inboxes);
    }
    const addresses = everyInbox ? [...this.#current.keys()] : changed;
    const inboxes = addresses.flatMap((address) => {
      const inbox = this.#current.get(address);
      return inbox === undefined ? [] : [{ address, inbox }];
    });
    if (inboxes.length === 0) return;
    const receipts = await this.#homeReceipts();
    for (const { address, inbox } of inboxes) {
      const offers = await inbox.key("offers").asSchema(offersSchema).pull();
      if (this.#halted) return;
      const rows = Array.isArray(offers) ? offers : [];
      this.#keepWaiting(
        address,
        new Set(rows.filter(isObjectNotArray).map(rowKey)),
      );
      for (const raw of rows) {
        if (this.#halted) return;
        await this.#consider(raw, receipts, address);
      }
    }
  }

  /**
   * The inboxes Home holds and retains, by the address of the document each
   * names, read as typed links.
   */
  async #currentInboxes(): Promise<Map<string, Cell<unknown>>> {
    const held = await this.#home.key("privateInbox").asSchema(pointerSchema)
      .pull();
    const retained = await this.#home.key("retainedPrivateInboxes").asSchema(
      retainedSchema,
    ).pull();
    const links = [
      held?.piece,
      ...(Array.isArray(retained) ? retained : []),
    ].filter(isCell);
    const inboxes = new Map<string, Cell<unknown>>();
    for (const link of links) {
      const inbox = link.resolveAsCell();
      const { space, id } = inbox.getAsNormalizedFullLink();
      inboxes.set(`${space}/${id}`, inbox);
    }
    return inboxes;
  }

  /**
   * Subscribes to the offers of each of `inboxes` not yet followed, and stops
   * following any inbox no longer among them.
   */
  #follow(inboxes: Map<string, Cell<unknown>>): void {
    for (const [address, cancel] of this.#inboxes) {
      if (inboxes.has(address)) continue;
      cancel();
      this.#inboxes.delete(address);
      this.#forgetInbox(address);
    }
    for (const [address, inbox] of inboxes) {
      if (this.#inboxes.has(address)) continue;
      this.#inboxes.set(
        address,
        inbox.key("offers").asSchema(offersSchema).sink(() =>
          this.#poke(address)
        ),
      );
    }
  }

  /**
   * The offers Home's catalog holds receipts for, the spaces Home records no
   * profile for, the profiles it can record, the rooms the catalog lists and
   * the notices it marks handled, as {@link HomeReceipts} holds them.
   */
  async #homeReceipts(): Promise<HomeReceipts> {
    return {
      ...await this.#catalogRecords(),
      ...await this.#profileRecords(),
    };
  }

  /**
   * The spaces Home's `sharedSpaces.profiles` says Home records no profile
   * for, and those of the profiles it says a registration can record, or
   * none of either while that observation is unavailable or absent, since
   * then there is nothing to tell an offer's registration from one that
   * recorded its profile.
   *
   * @throws When the observation cannot be read, which fails the scan, so
   *   that its inboxes are taken up again when they or the observation next
   *   change rather than decided as if Home recorded nothing.
   */
  async #profileRecords(): Promise<Pick<HomeReceipts, "unrecorded" | "live">> {
    const view = await this.#home.key("sharedSpaces").key("profiles")
      .asSchema(profilesSchema).pull();
    const unrecorded = new Set<string>();
    if (view?.status !== "ready" || !isObjectNotArray(view.spaces)) {
      return { unrecorded, live: new Set() };
    }
    for (const [space, profile] of Object.entries(view.spaces)) {
      if (isObjectNotArray(profile) && profile.status === "unrecorded") {
        unrecorded.add(space);
      }
    }
    return { unrecorded, live: new Set(view.live ?? []) };
  }

  /**
   * What Home's catalog holds that the intake decides by, or none of it
   * while the catalog cannot be read: the offers it holds receipts for, the
   * rooms it lists as saved, and the notices it marks handled, as
   * {@link HomeReceipts} holds them. Reading none of the receipts registers
   * offers that Home's handler refuses as duplicates in any case, and a
   * catalog that cannot be read leaves every notice undecided. Each receipt
   * is read from
   * the `from` and `id` it stores, whatever the key the catalog files it
   * under, and a receipt that stores no such pair is passed over. A room is
   * one whose entry is filed under the space it names, as a `fabrichat-room`
   * whose `state` is `saved`.
   */
  async #catalogRecords(): Promise<
    Pick<HomeReceipts, "received" | "rooms" | "noticed" | "catalogRead">
  > {
    const records = {
      received: new Map<string, unknown>(),
      rooms: new Set<string>(),
      noticed: new Map<string, unknown>(),
      catalogRead: false,
    };
    let catalog;
    try {
      catalog = await this.#home.key("sharedSpaceCatalog").asSchema(
        catalogSchema,
      ).pull();
    } catch (error) {
      if (!this.#halted) {
        logger.warn("catalog-unreadable", () => [
          "Reading the receipts in Home's catalog:",
          error,
        ]);
      }
      return records;
    }
    records.catalogRead = true;
    if (isObjectNotArray(catalog?.offers)) {
      for (const receipt of Object.values(catalog.offers)) {
        if (
          !isObjectNotArray(receipt) || typeof receipt.from !== "string" ||
          typeof receipt.id !== "string"
        ) continue;
        records.received.set(
          offerIdentity(receipt.from, receipt.id),
          receipt.profileConflict,
        );
      }
    }
    if (isObjectNotArray(catalog?.entries)) {
      for (const [space, entry] of Object.entries(catalog.entries)) {
        if (
          isObjectNotArray(entry) && entry.space === space &&
          entry.kind === CHAT_ROOM_SPACE_KIND && entry.state === "saved"
        ) records.rooms.add(space);
      }
    }
    if (isObjectNotArray(catalog?.notices)) {
      for (const [key, sharedAt] of Object.entries(catalog.notices)) {
        records.noticed.set(key, sharedAt);
      }
    }
    return records;
  }

  /** Decides `raw`, a row of an inbox's offers, unless it is decided already. */
  async #consider(
    raw: unknown,
    receipts: HomeReceipts,
    address: string,
  ): Promise<void> {
    if (!isObjectNotArray(raw)) return;
    const row = rowKey(raw);
    if (raw.changes !== undefined) {
      await this.#considerNotice(row, raw, receipts, address);
      return;
    }
    const receipt = offerIdentity(raw.from, raw.id);
    const offer = wellFormedOffer(raw);
    const conflict = receipts.received.get(receipt);
    const received = receipts.received.has(receipt);
    // A receipt for an offer naming a profile Home has not recorded for its
    // space, and has not refused or can record now, leaves it to be sent.
    const resend = received && offer?.profile !== undefined &&
      receipts.unrecorded.has(offer.space) &&
      (conflict === undefined ||
        (conflict === "unknown-profile" && receipts.live.has(offer.profile)));
    const settled = this.#settled.get(row);
    if (
      settled !== undefined &&
      !(resend && (settled === "sent" || settled === "received"))
    ) return;
    if (received && !resend) {
      this.#decide(row, raw, "received", address);
      return;
    }
    let refusal: OfferRefusal | undefined;
    let root: Cell<unknown> | undefined;
    try {
      const vetted = offer === undefined
        ? "offer-malformed"
        : await this.#refusalOf(offer);
      if (isCell(vetted)) root = vetted;
      else refusal = vetted;
    } catch (error) {
      if (this.#halted) return;
      logger.warn("vetting-failed", () => [
        `Vetting the offer ${receipt}:`,
        error,
      ]);
      // Left undecided, the row waits on its space's state as a row refused
      // for that state does: vetted again at once, as following the state
      // begins, and then each time the state changes. A read that keeps
      // failing is tried at those times and no others.
      if (offer !== undefined) this.#waitOn(row, offer.space, address);
      return;
    }
    if (this.#halted) return;
    if (refusal !== undefined || offer === undefined) {
      this.#decide(row, raw, refusal ?? "offer-malformed", address);
      this.#logOnce(row, () => {
        logger.warn("offer-refused", () => [
          `Not registering the offer ${receipt} (${refusal}) of`,
          raw.space,
          "at",
          raw.host,
        ]);
      });
      return;
    }
    // The row is decided as sent while Home handles it, so that no later
    // scan sends it again meanwhile, and the handling is tracked from the
    // send, so that `idle()` waits for it however soon the send settles.
    const sending = sendVerbEvent(this.#home.key("registerSharedSpace"), {
      space: offer.space,
      host: offer.host,
      kind: offer.kind,
      ...(offer.title === "" ? {} : { title: offer.title }),
      offer: { from: offer.from, id: offer.id },
      ...(offer.profile === undefined ? {} : { profile: offer.profile }),
    });
    logger.info("offer-sent", () => [`Sent Home the offer ${receipt}`]);
    this.#decide(row, raw, "sent", address);
    const room = offer.kind === CHAT_ROOM_SPACE_KIND ? root : undefined;
    this.#track(this.#afterSend(
      row,
      receipt,
      address,
      this.#scannedThrough,
      sending,
      (link) => this.#afterRegistration(row, receipt, link, room),
    ));
  }

  /**
   * Helper for {@link #consider}, which decides `raw`, a row of the inbox at
   * `address` keyed `row` that carries `changes`, as a notice that a room
   * changed, as {@link ShareIntake} says, unless it is decided already.
   */
  async #considerNotice(
    row: string,
    raw: Record<string, unknown>,
    receipts: HomeReceipts,
    address: string,
  ): Promise<void> {
    if (this.#settled.has(row)) return;
    // Which rooms the catalog lists, and which notices it marks, is what
    // decides a notice, so one is left for the next scan while the catalog
    // cannot be read.
    if (!receipts.catalogRead) return;
    const notice = roomNoticeOf(raw);
    if (
      notice === undefined || notice.host !== this.#host ||
      !receipts.rooms.has(notice.space)
    ) {
      this.#decide(row, raw, "notice-ignored", address);
      return;
    }
    const identity = offerIdentity(notice.from, notice.id);
    // A row holding a notice this instance has already sent is one more
    // row for that same notice, which the send's mark will cover.
    const sent = JSON.stringify([identity, notice.sharedAt]);
    if (
      receipts.noticed.get(identity) === notice.sharedAt ||
      this.#noticesSent.has(sent)
    ) {
      this.#decide(row, raw, "notice-handled", address);
      return;
    }
    const joinRoom = this.#home.key("chatManager").key("joinRoom");
    if (joinRoom.getRaw() === undefined) {
      this.#decide(row, raw, "notice-ignored", address);
      return;
    }
    let vetted;
    try {
      vetted = await vetSpace(
        this.#runtime,
        notice.space,
        this.#identity,
        CHAT_ROOM_SPACE_KIND,
        (acl) => isWriter(acl?.[notice.from]) ? undefined : "sender-not-member",
      );
    } catch (error) {
      if (this.#halted) return;
      logger.warn("vetting-failed", () => [
        `Vetting the room of the notice ${identity}:`,
        error,
      ]);
      this.#waitOn(row, notice.space, address);
      return;
    }
    if (this.#halted) return;
    if (!isCell(vetted)) {
      this.#decide(row, raw, "notice-ignored", address);
      return;
    }
    const sending = sendVerbEvent(joinRoom, {
      room: vetted,
      notice: { from: notice.from, id: notice.id, sharedAt: notice.sharedAt },
    });
    logger.info("notice-sent", () => [
      `Sent Home's chat manager the notice ${identity}`,
    ]);
    this.#decide(row, raw, "sent", address);
    this.#noticesSent.add(sent);
    this.#track(
      this.#afterSend(row, identity, address, this.#scannedThrough, sending)
        .finally(() => {
          // A send that failed left its row undecided, to be sent again.
          if (this.#settled.get(row) !== "sent") this.#noticesSent.delete(sent);
        }),
    );
  }

  /** Has {@link idle} wait for `pending`, the handling of a send. */
  #track(pending: Promise<void>): void {
    this.#pending.add(pending);
    void pending.finally(() => this.#pending.delete(pending));
  }

  /**
   * Waits for Home's handling of the row keyed `row`, in the inbox at
   * `address`, which `sending` sent, and passes its receipt to `handled`, if
   * given. A send that failed, at once or in Home's handling, did nothing,
   * so the row is left undecided again, to be vetted
   * again when its inbox next changes, Home's profile records change, or a
   * lost connection to the host comes back. Its space, which vetting passed,
   * keeps it waiting no longer. A change that came after the scan that sent
   * it took up its changes, `scannedThrough` of them, found the row decided
   * while Home handled it, so its inbox is scanned again at once. A failure
   * with no such change is not, so a send that keeps failing is not retried
   * in a loop.
   */
  async #afterSend(
    row: string,
    receipt: string,
    address: string,
    scannedThrough: number,
    sending: ReturnType<typeof sendVerbEvent>,
    handled?: (link: NormalizedFullLink) => Promise<void>,
  ): Promise<void> {
    let failed: { error: unknown } | undefined;
    let link: NormalizedFullLink | undefined;
    try {
      const sent = await sending;
      const handled = sent.status === "committed" ? await sent.handled() : sent;
      if (handled.status === "failed") failed = { error: handled.error };
      // A withheld registration may have committed, and its receipt is read
      // as any other's; one that didn't left none, which reads as no outcome.
      else if (sent.status === "committed") link = sent.receipt;
    } catch (error) {
      failed = { error };
    }
    if (failed === undefined) {
      if (link !== undefined) await handled?.(link);
      return;
    }
    if (this.#settled.get(row) === "sent") {
      this.#settled.delete(row);
      this.#latest.delete(row);
    }
    if (this.#halted) return;
    logger.warn("send-failed", () => [
      `Sending Home the offer ${receipt}:`,
      failed.error,
    ]);
    if (this.#changes !== scannedThrough) this.#takeUp(address);
  }

  /**
   * Records `decision` for the row keyed `row`, in the inbox at `address`,
   * and settles it for the life of the instance, unless it is a refusal for
   * the state of the row's space, which leaves it waiting on a change to that
   * state (`followSpaceState`).
   */
  #decide(
    row: string,
    raw: Record<string, unknown>,
    decision: OfferDecision,
    address: string,
  ): void {
    this.#latest.set(row, { from: raw.from, id: raw.id, decision });
    if (STATE_REFUSALS.has(decision)) {
      // A refusal for a space's state is only ever made of a well-formed
      // offer, whose space is a DID.
      if (isWellFormedDID(raw.space)) this.#waitOn(row, raw.space, address);
      return;
    }
    this.#settled.set(row, decision);
    this.#stopWaiting(row);
  }

  /**
   * Has the row keyed `row`, in the inbox at `address`, taken up again when
   * the state of `space` changes, following that state if nothing yet does.
   */
  #waitOn(row: string, space: DID, address: string): void {
    const rows = this.#waiting.get(address) ?? new Map<string, DID>();
    rows.set(row, space);
    this.#waiting.set(address, rows);
    if (this.#spaces.has(space)) return;
    // The sinks call back at once; that pokes the row's inbox, which the scan
    // under way takes up after it.
    this.#spaces.set(
      space,
      followSpaceState(this.#runtime, space, () => this.#pokeWaitingOn(space)),
    );
  }

  /** {@link #poke}s each inbox a row of {@link #waiting} naming `space` waits in. */
  #pokeWaitingOn(space: string): void {
    this.#pokeEach(
      [...this.#waiting]
        .filter(([, rows]) => [...rows.values()].some((each) => each === space))
        .map(([address]) => address),
    );
  }

  /** Takes the row keyed `row`, decided, out of every inbox it waits in. */
  #stopWaiting(row: string): void {
    for (const rows of this.#waiting.values()) rows.delete(row);
    this.#releaseSpaces();
  }

  /**
   * Keeps waiting in the inbox at `address` only the rows whose keys `held`
   * holds, those its offers hold now.
   */
  #keepWaiting(address: string, held: Set<string>): void {
    const rows = this.#waiting.get(address);
    if (rows === undefined) return;
    for (const row of rows.keys()) {
      if (!held.has(row)) rows.delete(row);
    }
    this.#releaseSpaces();
  }

  /** Forgets every row waiting in the inbox at `address`, no longer followed. */
  #forgetInbox(address: string): void {
    this.#waiting.delete(address);
    this.#releaseSpaces();
  }

  /**
   * Stops following the state of each space no row of {@link #waiting} names
   * any longer, and drops each inbox no row waits in.
   */
  #releaseSpaces(): void {
    const named = new Set<DID>();
    for (const [address, rows] of this.#waiting) {
      if (rows.size === 0) this.#waiting.delete(address);
      for (const space of rows.values()) named.add(space);
    }
    for (const [space, cancel] of this.#spaces) {
      if (named.has(space)) continue;
      cancel();
      this.#spaces.delete(space);
    }
  }

  /** Calls `log` the first time it is asked to for the row keyed `row`. */
  #logOnce(row: string, log: () => void): void {
    if (this.#logged.has(row)) return;
    this.#logged.add(row);
    log();
  }

  /**
   * Acts on the result of Home's handling of the row keyed `row`, in the
   * receipt at `link`: has Home's chat manager accept `room`, the vetted root
   * of the row's space when that space is a room's, when the handler
   * registered a new entry, and logs, once for the row, a `conflict` the
   * handler returned. A receipt that cannot be read is left unreported, and
   * leads to no acceptance, since the handling it describes has committed
   * either way.
   */
  async #afterRegistration(
    row: string,
    receipt: string,
    link: NormalizedFullLink,
    room: Cell<unknown> | undefined,
  ): Promise<void> {
    let result: unknown;
    try {
      result = await this.#runtime.getCellFromLink(link).pull();
    } catch {
      return;
    }
    if (this.#halted || !isObjectNotArray(result)) return;
    // A conflict over the profile the offer named registered the space all
    // the same, saying whether that admitted a new entry.
    const admitted = result.status === "registered" ||
      (result.status === "conflict" && result.registration === "registered");
    if (admitted && room !== undefined) {
      try {
        acceptRoom(this.#home, room, { keepArchived: true });
      } catch (error) {
        logger.warn("accept-failed", () => [
          `Sending the chat manager the offer ${receipt}:`,
          error,
        ]);
      }
    }
    if (result.status !== "conflict") return;
    const reason = result.reason;
    this.#logOnce(`conflict:${row}`, () => {
      logger.warn("registration-conflict", () => [
        `Home's catalog refused the offer ${receipt} (${reason})`,
      ]);
    });
  }

  /**
   * Why `offer` is not registered, or, when it is, its space's root, as
   * {@link ShareIntake} lists the checks.
   *
   * @throws When reading the space's access list or root fails other than by
   *   a refusal of access, or when the host cannot tell the space's kind.
   */
  async #refusalOf(
    offer: VettableOffer,
  ): Promise<OfferRefusal | Cell<unknown>> {
    if (!ADMITTED_SPACE_KINDS.has(offer.kind)) return "offer-kind-unknown";
    if (offer.host !== this.#host) return "offer-foreign-host";
    return await vetSpace(
      this.#runtime,
      offer.space,
      this.#identity,
      offer.kind,
      (acl) => isWriter(acl?.[offer.from]) ? undefined : "sender-not-member",
    );
  }
}

/**
 * Has the chat manager of `home`, a Home result, accept `room`, a vetted room
 * Home has registered, so that the manager records the room as an acceptance
 * from the room itself would. With `keepArchived`, an entry the person
 * archived stays archived, as for a room offered to them; without it, the
 * acceptance restores such an entry, as for a room the person chose to join.
 * Returns whether the event was sent, which it is not for a Home whose chat
 * manager has no `accept`.
 *
 * @throws When the event cannot be sent.
 */
export function acceptRoom(
  home: Cell<unknown>,
  room: Cell<unknown>,
  { keepArchived }: { keepArchived: boolean },
): boolean {
  const accept = home.key("chatManager").key("accept");
  if (accept.getRaw() === undefined) return false;
  sendEvent(accept, { room, keepArchived });
  return true;
}

/**
 * What {@link ShareIntake}'s `#poke` is passed to have every row of every
 * inbox followed considered again: when Home's profile records observation
 * changes, and when a lost connection to the host comes back.
 */
const EVERY_INBOX: unique symbol = Symbol("every inbox");

/** What an instance last decided about one row, and the offer it names. */
interface RowDecision {
  /** The row's `from`, as stored. */
  from: unknown;

  /** The row's `id`, as stored. */
  id: unknown;

  /** What was decided. */
  decision: OfferDecision;
}

/**
 * The refusals that turn on state of an offer's space that can change, rather
 * than on the row itself or on the kind its space declares, which a row is
 * vetted for again when its inbox changes.
 */
const STATE_REFUSALS: ReadonlySet<OfferDecision> = new Set([
  "sender-not-member",
  "recipient-access-refused",
  "space-root-missing",
  "space-root-misplaced",
  "space-root-mismatch",
]);

/**
 * The intake's own key for the offer a sender named `from` keyed `id`, by
 * which a row is matched against the receipts in Home's catalog, and named in
 * a log.
 */
function offerIdentity(from: unknown, id: unknown): string {
  return JSON.stringify([from ?? null, id ?? null]);
}

/**
 * The key a row is decided by: its whole content, with its fields in a fixed
 * order, so two rows differing in any field are decided apart.
 */
function rowKey(raw: Record<string, unknown>): string {
  return JSON.stringify(
    Object.keys(raw).sort().map((field) => [field, raw[field]]),
  );
}

/**
 * The longest `kind` an offer may carry, as the inbox cuts it: the inbox's
 * `OFFER_KIND_MAX_LENGTH`, in `patterns/system/private-inbox/private-inbox.tsx`,
 * which host code cannot import, so the two are kept in step by hand.
 */
const KIND_MAX_LENGTH = 32;

/**
 * The longest `id` an offer may carry, as the inbox cuts it: the inbox's
 * `OFFER_ID_MAX_LENGTH`, kept in step as {@link KIND_MAX_LENGTH} is.
 */
const ID_MAX_LENGTH = 320;

/**
 * The longest `title` an offer may carry, as the inbox cuts it: the inbox's
 * `OFFER_TITLE_MAX_LENGTH`, kept in step as {@link KIND_MAX_LENGTH} is.
 */
const TITLE_MAX_LENGTH = 200;

/**
 * The longest address an offer may carry, as the inbox cuts it: the inbox's
 * `OFFER_ADDRESS_MAX_LENGTH`, kept in step as {@link KIND_MAX_LENGTH} is.
 */
const ADDRESS_MAX_LENGTH = 256;

/**
 * `raw` as an offer the intake can vet, or `undefined` when its envelope is
 * malformed, as {@link ShareIntake} says.
 */
function wellFormedOffer(
  raw: Record<string, unknown>,
): VettableOffer | undefined {
  const { kind, id, space, host, ownerOrigin, title, from, sharedAt } = raw;
  const origin = boundedString(host, ADDRESS_MAX_LENGTH)
    ? originOf(host)
    : undefined;
  // A `toProfile` of `null` is the inbox saying the sender named no profile,
  // so the offer is to the person, as it is with no `toProfile` at all.
  const profile = raw.toProfile === undefined || raw.toProfile === null
    ? undefined
    : isObjectNotArray(raw.toProfile)
    ? raw.toProfile.space ?? null
    : null;
  if (
    origin === undefined ||
    !boundedString(kind, KIND_MAX_LENGTH) ||
    !boundedString(id, ID_MAX_LENGTH) ||
    !boundedString(title, TITLE_MAX_LENGTH, true) ||
    !boundedString(space, ADDRESS_MAX_LENGTH) || !isWellFormedDID(space) ||
    !boundedString(from, ADDRESS_MAX_LENGTH) || !isWellFormedDID(from) ||
    !boundedString(ownerOrigin, ADDRESS_MAX_LENGTH, true) ||
    (ownerOrigin !== "" && originOf(ownerOrigin) === undefined) ||
    typeof sharedAt !== "number" || !Number.isSafeInteger(sharedAt) ||
    sharedAt < 0 ||
    (profile !== undefined &&
      !(boundedString(profile, ADDRESS_MAX_LENGTH) && isWellFormedDID(profile)))
  ) return undefined;
  return {
    kind,
    id,
    space,
    host: origin,
    title,
    from,
    sharedAt,
    ...(profile === undefined ? {} : { profile }),
  };
}

/** A notice that a room changed, as {@link roomNoticeOf} reads one. */
interface RoomNotice {
  /** The space of the room. */
  space: DID;

  /** The notice's sender. */
  from: DID;

  /** The notice's `id`, `changed:` followed by the room's space. */
  id: string;

  /** The origin of the host serving the room, as the notice names it. */
  host: string;

  /** When the sender shared the notice, by the sender's clock. */
  sharedAt: number;
}

/**
 * `raw`, a row carrying `changes`, as a notice that the room in its `space`
 * changed its title, or `undefined` when it is not one the intake acts on, as
 * `#considerNotice` says.
 */
function roomNoticeOf(raw: Record<string, unknown>): RoomNotice | undefined {
  const offer = wellFormedOffer(raw);
  if (
    offer === undefined || offer.kind !== CHAT_ROOM_SPACE_KIND ||
    offer.id !== `changed:${offer.space}` ||
    !isObjectNotArray(raw.changes) || raw.changes.title !== true
  ) return undefined;
  return {
    space: offer.space,
    from: offer.from,
    id: offer.id,
    host: offer.host,
    sharedAt: offer.sharedAt,
  };
}

/** Whether `value` is a string no longer than `max`, and nonempty unless `empty`. */
function boundedString(
  value: unknown,
  max: number,
  empty = false,
): value is string {
  return typeof value === "string" && (empty || value.length > 0) &&
    value.length <= max;
}

/**
 * The origin `value` names, as `normalizeSpaceHost()` normalizes it, or
 * `undefined` when it refuses `value`, as one holding a path, a query, a
 * fragment or credentials.
 */
function originOf(value: string): string | undefined {
  // Throwing is how `normalizeSpaceHost()` refuses a value, and the refusal is
  // the answer here.
  try {
    return normalizeSpaceHost(value).origin;
  } catch {
    return undefined;
  }
}
