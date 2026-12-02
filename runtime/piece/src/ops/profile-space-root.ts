/**
 * Makes an existing profile its space's root. A profile created in a space
 * whose genesis reserved no root is reached only through a link to it; once
 * the space cell's `defaultPattern` links it, a host holding only the space's
 * DID reaches it too. An operator runs this over a whole store, as an
 * identity of its own with no special privilege: a profile space grants every
 * principal `WRITE`, so the link is an ordinary commit. A person runs it over
 * the profiles their own Home lists, as the identity that owns them or holds
 * their delegation, and the owner's runtime worker runs it that way as part of
 * its housekeeping over Home, once per worker.
 *
 * A profile is one whose label represents a single principal, and that
 * principal either owns the profile's space or, where the space owns itself,
 * holds the delegation the space issued over itself. That delegation is
 * recorded in the principal's own Home (`docs/specs/profile-delegation.md`),
 * so a profile that owns itself is recognized only by a run whose identity's
 * Home records it: its owner's, and not an operator's.
 *
 * What it replaces is a root that only a space-root ensure created: at the
 * address the ensure derives, running the default app by the evidence of its
 * stored source, following the system default source or none, with nothing
 * registered in it. Any other root is reported as `occupied` and left alone. The genesis reservation a
 * space was created without cannot be added afterward, so a repaired profile
 * is not at the reserved root address.
 */

import { type FabricValue, hashStringOf } from "@commonfabric/data-model";
import { DelegationError, type DID } from "@commonfabric/identity";
import { hasConcreteOwner, isACL } from "@commonfabric/memory/acl";
import {
  ACLManager,
  attestedPrincipalsAt,
  type Cell,
  DEFAULT_APP_PATTERN_SOURCE,
  entityIdFrom,
  getPatternIdentityRef,
  getPatternSource,
  type JSONSchema,
  mainNamesPattern,
  type MemorySpace,
  type NormalizedFullLink,
  normalizePatternSource,
  resolveSpaceRootPattern,
  type Runtime,
  spaceRootPatternConfig,
} from "@commonfabric/runner";
import { DelegationStore } from "@commonfabric/runner/storage/delegation-store";

import type { PiecesController } from "./pieces-controller.ts";

/**
 * Where a profile's space stands:
 *
 * - `root`: the space cell already links the profile as the space's root.
 * - `unrooted`: the space has no root, and linking the profile makes it one.
 * - `junk-root`: the root is one a space-root ensure created and nothing was
 *   added to, which linking the profile replaces.
 * - `occupied`: some other root, which is left alone.
 * - `not-a-profile`: the piece does not read as a profile its space's owner,
 *   or the delegate of a space that owns itself, holds, so nothing is
 *   changed.
 */
export type ProfileSpaceRootStatus =
  | "root"
  | "unrooted"
  | "junk-root"
  | "occupied"
  | "not-a-profile";

/** What one profile's inspection found, and the receipt that pins it. */
export interface ProfileSpaceRootInspection {
  status: ProfileSpaceRootStatus;

  /** What a repair does for it: link, replace, or nothing. */
  action: "link" | "replace" | "none";

  /** The profile, resolved from the address it was named by. */
  profile: NormalizedFullLink;

  /** The principal the profile's label says it represents, when it says one. */
  owner?: DID;

  /** The root the space cell links, when it links one. */
  root?: NormalizedFullLink;

  /** Why the profile is `not-a-profile`. */
  reason?: string;

  /** A hash of everything above and of the facts it was decided from. */
  inspection: string;
}

interface ProfileSpaceRootPlan {
  report: ProfileSpaceRootInspection;
  profile: Cell<unknown>;
  root?: Cell<unknown>;
}

/**
 * The principals the label of `profile`, a loaded profile document, says it
 * represents, as `attestedPrincipalsAt()` reads its `represents-principal`
 * claims: one for a profile its owner set up, `[]` for one whose label names
 * none or that this runtime cannot read, and `undefined` for a label in a form
 * this build does not mint. Loads the document the profile's `name` resolves
 * to first, since whether the owner wrote a name decides which of the label's
 * entries name its owner.
 *
 * @throws If the label is stored in a form this build cannot interpret, or a
 *   read fails.
 */
export async function representedPrincipalsOf(
  runtime: Runtime,
  profile: Cell<unknown>,
): Promise<DID[] | undefined> {
  await profile.key("name").resolveAsCell().sync();
  const tx = runtime.edit();
  try {
    return attestedPrincipalsAt(
      runtime,
      tx,
      address(profile.getAsNormalizedFullLink()),
      "represents-principal",
    );
  } finally {
    tx.abort();
  }
}

/** Helper for the inspection, which drops a link's schema from what it reports. */
function address(link: NormalizedFullLink): NormalizedFullLink {
  return {
    space: link.space,
    id: link.id,
    scope: link.scope,
    path: [...link.path],
  };
}

/**
 * Reads where the profile named by `id` in the controller's space stands. The
 * reads are of the live store, through the controller's runtime.
 */
async function readPlan(
  controller: PiecesController,
  id: string,
): Promise<ProfileSpaceRootPlan> {
  const runtime = controller.runtime;
  const space = controller.getSpace();
  const named = runtime.getCellFromEntityId(space, entityIdFrom(id), []);
  await named.sync();
  const profile = named.resolveAsCell();
  await profile.sync();
  const profileLink = address(profile.getAsNormalizedFullLink());

  const slot = runtime.getSpaceCell(space).key("defaultPattern");
  await slot.sync();
  const root = slot.getRaw() === undefined
    ? undefined
    : slot.get() as Cell<unknown> | undefined;
  if (root !== undefined) await root.sync();
  const rootLink = root === undefined
    ? undefined
    : address(root.getAsNormalizedFullLink());

  const decide = (
    status: ProfileSpaceRootStatus,
    facts: { owner?: DID; reason?: string; evidence?: FabricValue } = {},
  ): ProfileSpaceRootPlan => {
    const report = {
      status,
      action: status === "unrooted"
        ? "link" as const
        : status === "junk-root"
        ? "replace" as const
        : "none" as const,
      profile: profileLink,
      ...(facts.owner === undefined ? {} : { owner: facts.owner }),
      ...(rootLink === undefined ? {} : { root: rootLink }),
      ...(facts.reason === undefined ? {} : { reason: facts.reason }),
    };
    return {
      report: {
        ...report,
        inspection: hashStringOf({
          report,
          evidence: facts.evidence ?? null,
        }),
      },
      profile,
      ...(root === undefined ? {} : { root }),
    };
  };

  if (
    profileLink.space !== space || profileLink.path.length !== 0 ||
    profile.getRaw() === undefined
  ) {
    return decide("not-a-profile", {
      reason: "the address names no piece in the profile's space",
    });
  }

  const acl = await new ACLManager(runtime, space).getStored();
  const represented = await representedPrincipalsOf(runtime, profile);
  const owners = isACL(acl) && hasConcreteOwner(acl)
    ? Object.entries(acl).flatMap(([principal, capability]) =>
      principal !== "*" && capability === "OWNER" ? [principal] : []
    )
    : [];
  if (represented?.length !== 1) {
    return decide("not-a-profile", {
      reason: `its label names no single principal it represents: it names ${
        represented === undefined || represented.length === 0
          ? "none"
          : represented.join(", ")
      }`,
      evidence: { owners, represented: represented ?? null },
    });
  }
  const owner = represented[0];
  if (
    !owners.includes(owner) &&
    !(owners.includes(space) && await delegatedBy(runtime, space, owner))
  ) {
    return decide("not-a-profile", {
      reason: `the principal its label represents, ${owner}, is neither an ` +
        "owner of its space nor, by a delegation the running identity's " +
        "Home records, the delegate of a space that owns itself; the " +
        `space's owners are ${
          owners.length === 0 ? "none" : owners.join(", ")
        }`,
      evidence: { owners, represented },
    });
  }

  if (root === undefined) return decide("unrooted", { owner });
  if (root.resolveAsCell().equalLinks(profile)) {
    return decide("root", { owner });
  }

  // The root a space-root ensure creates for a space that is not a Home: at
  // the address the ensure derives, running the default app, following its
  // system source or none, with nothing registered in it. Each fact is
  // established positively; a root the evidence does not reach is occupied.
  const ensured = runtime.getCell(space, spaceRootPatternConfig(false).cause);
  const origin = getPatternSource(root);
  const identity = getPatternIdentityRef(root);
  const program = identity === undefined
    ? undefined
    : await runtime.patternManager.getPatternSourceProgramByIdentity(
      identity.identity,
      space,
    );
  const registered = await registeredCount(root);
  const evidence = {
    origin: origin ?? null,
    identity: identity ?? null,
    main: program?.main ?? null,
    registered: registered ?? null,
  };
  return root.equalLinks(ensured) &&
      (origin === undefined ||
        normalizePatternSource(origin) === DEFAULT_APP_PATTERN_SOURCE) &&
      program !== undefined &&
      mainNamesPattern(program.main, DEFAULT_APP_KEY) &&
      registered === 0
    ? decide("junk-root", { owner, evidence })
    : decide("occupied", { owner, evidence });
}

/**
 * Whether `principal` holds the delegation `space` issued over itself: a
 * delegation the running identity's Home records for `space`, rooted at the
 * space, ending at `principal`, verified, and holding now, as the chain a
 * runtime presents to open the space under its grant.
 */
async function delegatedBy(
  runtime: Runtime,
  space: MemorySpace,
  principal: DID,
): Promise<boolean> {
  const store = new DelegationStore();
  for (const delegation of await runtime.recordedDelegations(space)) {
    // Each recorded delegation is a chain of its own. One that does not
    // decode or verify grants nothing, and the others are judged on theirs.
    try {
      await store.add([delegation]);
    } catch (error) {
      if (!(error instanceof DelegationError)) throw error;
    }
  }
  return store.chainFor(space, principal)?.[0].payload.iss === space;
}

/** The key the default app is served under. */
const DEFAULT_APP_KEY = "system/default-app/default-app.tsx";

/**
 * How many pieces `root`'s `pieceRegistry` holds, `0` when it has an empty
 * one, and `undefined` when its result has no list there, which a default app
 * always has.
 */
async function registeredCount(
  root: Cell<unknown>,
): Promise<number | undefined> {
  const registry = await root.key("pieceRegistry").asSchema({
    type: "array",
  }).pull();
  return Array.isArray(registry) ? registry.length : undefined;
}

/** Like {@link registeredCount}, except read through `root`'s transaction. */
function registeredCountNow(root: Cell<unknown>): number | undefined {
  const registry = root.key("pieceRegistry").asSchema({ type: "array" }).get();
  return Array.isArray(registry) ? registry.length : undefined;
}

/**
 * Returns where the profile named by `id`, in the controller's space, stands,
 * without changing anything.
 */
export async function inspectProfileSpaceRoot(
  controller: PiecesController,
  id: string,
): Promise<ProfileSpaceRootInspection> {
  return (await readPlan(controller, id)).report;
}

/**
 * Makes the profile named by `id` its space's root, as `expectedInspection`
 * found it, and returns the inspection made afterward. A profile whose
 * action is `none` is returned unchanged.
 *
 * @throws Error when the profile or its space's root changed since the
 *   inspection that produced `expectedInspection`, including a root another
 *   writer links while the repair commits, and when `signal` aborts before
 *   the link's commit starts, having committed nothing.
 */
export async function repairProfileSpaceRoot(
  controller: PiecesController,
  id: string,
  expectedInspection: string,
  signal?: AbortSignal,
): Promise<ProfileSpaceRootInspection> {
  const plan = await readPlan(controller, id);
  if (plan.report.inspection !== expectedInspection) {
    throw new Error(
      "The profile changed after inspection; inspect it again before applying",
    );
  }
  if (plan.report.action === "none") return plan.report;
  // A root replaced as junk must still be junk when the link is written:
  // running the pattern it was inspected running, with nothing registered.
  const inspected = plan.root === undefined
    ? undefined
    : getPatternIdentityRef(plan.root);
  await controller.linkDefaultPattern(plan.profile, {
    replacing: plan.root ?? null,
    ...(plan.report.action === "replace"
      ? {
        stillReplaceable: (root: Cell<unknown>) => {
          const now = getPatternIdentityRef(root);
          return now?.identity === inspected?.identity &&
            now?.symbol === inspected?.symbol &&
            registeredCountNow(root) === 0;
        },
      }
      : {}),
    ...(signal === undefined ? {} : { signal }),
  });
  await controller.runtime.storageManager.synced();
  return await inspectProfileSpaceRoot(controller, id);
}

/** A Home's `profiles` list, each entry read as the cell it links. */
const PROFILE_LIST_SCHEMA = {
  type: "array",
  items: { asCell: ["cell"] },
} as const satisfies JSONSchema;

/**
 * Returns the address of every profile the Home at the controller's space
 * lists in another space, each as the list stores it: the profile itself, for
 * one created as its space's root, or else the slot it was appended through,
 * which links on to it. The reads are of the live store, through the
 * controller's runtime, and write nothing.
 *
 * @throws Error when the space's root is not a Home, one with a `profiles`
 *   list.
 */
export async function listedProfiles(
  controller: PiecesController,
): Promise<{ space: string; id: string }[]> {
  const space = controller.getSpace();
  const root = await resolveSpaceRootPattern(controller.runtime, space);
  const listed = root === undefined ? undefined : await profilesListedBy(root);
  if (listed === undefined) {
    throw new Error(`The root of ${space} is not a Home with a profiles list`);
  }
  return listed;
}

/**
 * Helper for `listedProfiles()` and `repairProfileRootsOf()`, which returns
 * the address of every profile `home` lists in another space, as
 * `listedProfiles()` describes, or `undefined` when `home` has no `profiles`
 * list.
 */
async function profilesListedBy(
  home: Cell<unknown>,
): Promise<{ space: string; id: string }[] | undefined> {
  const list = home.key("profiles").asSchema(PROFILE_LIST_SCHEMA);
  await list.sync();
  const entries = list.get();
  if (!Array.isArray(entries)) return undefined;
  return entries.flatMap((entry) => {
    const link = (entry as Cell<unknown>).getAsNormalizedFullLink();
    return link.space === home.space
      ? []
      : [{ space: link.space, id: link.id }];
  });
}

/**
 * Makes each profile `home` lists, that `identity` owns, its space's root
 * where the space has no root or one only a space-root ensure created, as
 * `repairProfileSpaceRoot()` does, under the receipt of an inspection made
 * just before. `home` is a Home result, read as `listedProfiles()` reads one,
 * and one with no `profiles` list has nothing to repair. `controllerFor`
 * returns a controller over a profile's space, through the runtime that reads
 * and writes it. A profile already its space's root, one whose root is
 * occupied, and one that is not a profile `identity` owns are left as they
 * are, so running this again writes nothing.
 *
 * The profiles are taken one at a time, and each is tried whatever became of
 * the ones before it. Once `signal` aborts, or the runtime begins disposal, it
 * starts no further repair commit.
 *
 * @throws AggregateError, once every profile has been tried, holding why each
 *   profile whose inspection or repair failed did so; and whatever reading
 *   `home`'s list throws, before any profile is tried.
 */
export async function repairProfileRootsOf(
  home: Cell<unknown>,
  identity: DID,
  controllerFor: (space: MemorySpace) => PiecesController,
  signal?: AbortSignal,
): Promise<void> {
  const failures: unknown[] = [];
  for (const { space, id } of await profilesListedBy(home) ?? []) {
    try {
      const controller = controllerFor(space as MemorySpace);
      const stopped = () =>
        signal?.aborted === true ||
        controller.runtime.writeTeardownSignal.aborted;
      if (stopped()) return;
      const found = await inspectProfileSpaceRoot(controller, id);
      if (found.action === "none" || found.owner !== identity) continue;
      if (stopped()) return;
      await repairProfileSpaceRoot(controller, id, found.inspection, signal);
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length > 0) {
    throw new AggregateError(
      failures,
      `Making ${failures.length} of Home's profiles their space's root failed`,
    );
  }
}
