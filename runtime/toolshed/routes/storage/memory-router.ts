/** Private Mode A endpoint policy, enabled only by tracked deployment configuration. */
import {
  hasEd25519DIDShape,
  isCanonicalEd25519DID,
} from "@commonfabric/identity";
import {
  parseUnlistedPlacement,
  type UnlistedPlacement,
  unlistedToolshed,
} from "@commonfabric/memory/v2/routed-directory";
import { RoutedEpochStore } from "@commonfabric/memory/v2/routed-epochs";
import {
  type RoutedHostLimits,
  routedHostLimitsFor,
  RoutedMemoryHost,
} from "@commonfabric/memory/v2/routed-host";
import { listenRoutedMemory } from "@commonfabric/memory/v2/routed-listener";
import {
  parseRoutedJson,
  ROUTED_DEFAULT_SLOT_LIMIT,
  routedObject,
} from "@commonfabric/memory/v2/routed-parser";
import { requireRouted } from "@commonfabric/memory/v2/routed-wire";
import type { Server } from "@commonfabric/memory/v2/server";
import { identity } from "@/lib/identity.ts";

/** Exact private-listener inputs; key values live in the managed secret files. */
interface RouterConfig {
  deployment: string;
  hostname: string;
  /** Port to bind; zero asks the system to assign one. */
  port: number;
  certificate: string;
  key: string;
  directory: string;
  epochLedger: string;
  routers: Map<string, Set<string>>;
  /** Capacity a toolshed admits from routers. */
  limits: RoutedHostLimits;
}

/** Canonical IPv4 private/loopback addresses, never a wildcard or DNS lookup. */
export function isPrivateMemoryAddress(value: unknown): value is string {
  if (typeof value !== "string" || !/^\d{1,3}(\.\d{1,3}){3}$/.test(value)) {
    return false;
  }
  const octets = value.split(".").map(Number);
  return octets.every((n) => n <= 255) && octets.join(".") === value &&
    (octets[0] === 10 || octets[0] === 127 ||
      (octets[0] === 172 && octets[1] >= 16 && octets[1] <= 31) ||
      (octets[0] === 192 && octets[1] === 168));
}

/** Denies malformed configuration before allocating a private listener. */
function load(path: string): RouterConfig {
  const value = routedObject(
    parseRoutedJson(Deno.readTextFileSync(path), ROUTED_DEFAULT_SLOT_LIMIT),
  );
  const { limits: configured, ...fields } = value;
  requireRouted(
    Object.keys(fields).sort().join(",") ===
      "certificate,deployment,directory,epochLedger,hostname,key,port,routers,version",
  );
  requireRouted(
    value.version === 1 && Number.isSafeInteger(value.port) &&
      typeof value.port === "number" && value.port >= 0 && value.port <= 65535,
  );
  for (
    const field of [
      "deployment",
      "hostname",
      "certificate",
      "key",
      "directory",
      "epochLedger",
    ]
  ) {
    requireRouted(
      typeof value[field] === "string" && value[field].length > 0 &&
        value[field].length <= 1024,
    );
  }
  requireRouted(
    typeof value.deployment === "string" &&
      /^[\x21-\x7e]{1,256}$/.test(value.deployment),
  );
  requireRouted(isPrivateMemoryAddress(value.hostname));
  const routers = new Map<string, Set<string>>();
  for (const [did, peers] of Object.entries(routedObject(value.routers))) {
    requireRouted(
      isCanonicalEd25519DID(did) && Array.isArray(peers) && peers.length > 0 &&
        peers.length <= 4 && peers.every(isPrivateMemoryAddress),
    );
    routers.set(did, new Set(peers as string[]));
  }
  requireRouted(routers.size > 0 && routers.size <= 16);
  // Absent quotas take defaults; explicit `null` disables one quota.
  const limits = routedHostLimitsFor(
    configured === undefined ? {} : configured,
    routers.size,
  );
  return { ...fields, routers, limits } as unknown as RouterConfig;
}

/** Calls `tick` every `ms` milliseconds until the returned function is called. */
export type Repeat = (tick: () => void, ms: number) => () => void;

const repeatOnInterval: Repeat = (tick, ms) => {
  const id = setInterval(tick, ms);
  return () => clearInterval(id);
};

/** Directory snapshot shared with the placement broker; no request supplies an address. */
export class MemoryRouterPolicy {
  readonly config: RouterConfig;
  #source: string | undefined;
  /** The directory file's identity, size and times when last read. */
  #stamp: string | undefined;
  /** Changes whenever ownership or availability changes. */
  #generation = 0;
  #available = true;
  #owners = new Map<string, number>();
  /** Every DID the directory lists, whichever toolshed it names. */
  #listed = new Set<string>();
  /**
   * The identity of each toolshed the directory lists, this one included,
   * except those it lists `delegating: false`.
   */
  #toolsheds = new Set<string>();
  /** This toolshed's index in the directory. */
  #here = -1;
  #unlisted: UnlistedPlacement | undefined;
  /**
   * The `unlisted` rule and this toolshed's index as first read. Changing
   * either would move spaces the rule placed without their stores, so a
   * snapshot that does is unavailable until a restart, as a changed rule or
   * toolshed list is to the router. Toolsheds added after this one change
   * nothing here.
   */
  #topology: string | undefined;

  /** Loads the private endpoint's allowlist and validates the first directory snapshot. */
  constructor(path: string) {
    this.config = load(path);
    this.#refresh();
  }

  /**
   * Rereads the directory only when it may have changed. Ownership is checked
   * on every protected engine turn, so reading the whole file each time costs
   * the event loop O(spaces) per message. File timestamps advance in coarse
   * ticks, so two same-size writes within one tick share a stamp. A stamp is
   * therefore recorded only from a read made after the file had been unchanged
   * for a second; until then every call compares bytes, so a later write in
   * the same tick cannot hide behind a recorded stamp.
   */
  #refresh(): void {
    const info = Deno.statSync(this.config.directory);
    const stamp = [
      info.dev,
      info.ino,
      info.size,
      info.mtime?.getTime(),
      info.ctime?.getTime(),
    ].join(":");
    const settled = info.ctime !== null &&
      Date.now() - info.ctime.getTime() > 1000;
    if (stamp === this.#stamp) return;
    const source = Deno.readTextFileSync(this.config.directory);
    const recorded = settled ? stamp : undefined;
    if (source === this.#source) {
      this.#stamp = recorded;
      return;
    }
    const directory = routedObject(
      parseRoutedJson(source, ROUTED_DEFAULT_SLOT_LIMIT),
    );
    requireRouted(
      Object.keys(directory).every((key) =>
        ["version", "deployment", "toolsheds", "spaces", "unlisted"].includes(
          key,
        )
      ),
    );
    requireRouted(
      directory.version === 1 &&
        directory.deployment === this.config.deployment &&
        Array.isArray(directory.toolsheds) && directory.toolsheds.length > 0 &&
        directory.toolsheds.length <= 32,
    );
    // A toolshed listed `delegating: false` holds spaces without joining the
    // delegating class here: a person's own toolshed, which the deployment
    // reaches for that person's spaces and trusts with nothing else.
    // A DID listed more than once is delegating only if no entry for it says
    // `delegating: false`.
    const withheld = new Set<string>();
    const sheds = directory.toolsheds.map((entry) => {
      const shed = routedObject(entry);
      requireRouted(
        isCanonicalEd25519DID(shed.did) &&
          (shed.delegating === undefined ||
            typeof shed.delegating === "boolean"),
      );
      if (shed.delegating === false) withheld.add(shed.did);
      return shed.did;
    });
    const delegating = new Set(sheds.filter((did) => !withheld.has(did)));
    requireRouted(sheds.filter((did) => did === identity.did()).length === 1);
    // A toolshed's identity is of the delegating class and a router's must
    // not be, so a directory that lists a router as a toolshed is refused.
    requireRouted(sheds.every((did) => !this.config.routers.has(did)));
    const here = sheds.indexOf(identity.did());
    const unlisted = parseUnlistedPlacement(directory.unlisted, sheds.length);
    // A space the `unlisted` rule places is created where it lands, and a
    // toolshed listed `delegating: false` holds only the spaces placed on it
    // by name, so the rule may not land on one.
    requireRouted(
      unlisted === undefined ||
        [...unlisted.lastCharacter.values()].every((index) =>
          delegating.has(sheds[index])
        ),
    );
    const topology = unlisted === undefined
      ? ""
      : `${here}|${unlisted.epoch}:${
        [...unlisted.lastCharacter.values()].join(",")
      }`;
    this.#topology ??= topology;
    requireRouted(topology === this.#topology);
    const spaces = Object.entries(routedObject(directory.spaces));
    requireRouted(spaces.length <= 10000);
    const owners = new Map<string, number>();
    const listed = new Set<string>();
    for (const [did, value] of spaces) {
      const placement = routedObject(value);
      // A DID validated in an earlier snapshot is still canonical, and
      // validating 10,000 again would empty the identity cache.
      requireRouted(
        (this.#listed.has(did) || isCanonicalEd25519DID(did)) &&
          Number.isSafeInteger(placement.toolshed) &&
          typeof placement.toolshed === "number" && placement.toolshed >= 0 &&
          placement.toolshed < sheds.length &&
          typeof placement.epoch === "number" &&
          Number.isSafeInteger(placement.epoch) && placement.epoch > 0,
      );
      listed.add(did);
      if (placement.toolshed === here) owners.set(did, placement.epoch);
    }
    // Placement changes for other toolsheds leave this one's contexts valid,
    // so only a change in its own ownership triggers the fence: a listed
    // placement here, or a DID the rule assigns here being listed or
    // unlisted. The rule and this index are fixed, so they assign the same.
    const claimed = (did: string) =>
      unlisted !== undefined && unlistedToolshed(unlisted, did) === here;
    const changed = owners.size !== this.#owners.size ||
      [...owners].some(([did, epoch]) => this.#owners.get(did) !== epoch) ||
      [...listed].some((did) => !this.#listed.has(did) && claimed(did)) ||
      [...this.#listed].some((did) => !listed.has(did) && claimed(did));
    this.#owners = owners;
    this.#listed = listed;
    this.#toolsheds = delegating;
    this.#here = here;
    this.#unlisted = unlisted;
    this.#source = source;
    this.#stamp = recorded;
    if (changed || !this.#available) this.#generation++;
    if (!this.#available) {
      console.error(
        JSON.stringify({
          event: "memory-directory-available",
          deployment: this.config.deployment,
        }),
      );
    }
    this.#available = true;
  }

  /** Separates an unavailable authoritative snapshot from a known unowned DID. */
  get available(): boolean {
    return this.#available;
  }

  /**
   * Changes whenever this toolshed's ownership or the snapshot's availability
   * changes; the private endpoint fences its contexts when it does.
   */
  get generation(): number {
    this.#current();
    return this.#generation;
  }

  /**
   * Synchronously fences an engine turn against the current owning epoch: a
   * listed space's own, or the `unlisted` rule's for a DID the directory does
   * not list. `space` must be a canonical DID, as the routed host validates
   * before asking; a caller that has not validated it uses `owns`.
   */
  ownership(space: string): number | undefined {
    this.#current();
    if (this.#listed.has(space) || this.#unlisted === undefined) {
      return this.#owners.get(space);
    }
    return unlistedToolshed(this.#unlisted, space) === this.#here
      ? this.#unlisted.epoch
      : undefined;
  }

  /**
   * Whether this toolshed owns `space`, which may be any string. A string
   * the rule places must have an Ed25519 `did:key`'s shape, so no other name,
   * such as an internal cell database's, opens as a space. That check needs
   * no point decompression, so it costs nothing per turn; `creates` checks
   * the point before a store is made.
   */
  owns(space: string): boolean {
    return this.ownership(space) !== undefined &&
      (this.#listed.has(space) || hasEd25519DIDShape(space));
  }

  /**
   * Whether a space with no store may be created here: only a canonical DID
   * the `unlisted` rule places here, since a listed space's store must
   * already be in place.
   */
  creates(space: string): boolean {
    return !this.#listed.has(space) && this.owns(space) &&
      isCanonicalEd25519DID(space);
  }

  /**
   * Whether the directory lists `did` as the identity of one of the
   * deployment's toolsheds, this one included, and does not list it
   * `delegating: false`. Each toolshed serves the spaces it owns and sends
   * its crossings into other spaces to their owners as itself, so the listed
   * identities are the ones a memory server here admits as delegating
   * principals. A toolshed listed `delegating: false`, a person's own, holds
   * spaces and is not one of them. Read from the current snapshot, so a
   * toolshed added to or removed from the directory, or marked, is admitted
   * or refused from the next decision. An unavailable snapshot lists none.
   */
  listsToolshed(did: string): boolean {
    this.#current();
    return this.#toolsheds.has(did);
  }

  /**
   * Refreshes ownership; an unreadable or invalid snapshot owns nothing and
   * lists no toolshed.
   */
  #current(): void {
    try {
      this.#refresh();
    } catch {
      this.#owners.clear();
      this.#listed.clear();
      this.#toolsheds.clear();
      this.#unlisted = undefined;
      this.#source = undefined;
      this.#stamp = undefined;
      if (this.#available) {
        this.#generation++;
        console.error(
          JSON.stringify({
            event: "memory-directory-unavailable",
            deployment: this.config.deployment,
          }),
        );
      }
      this.#available = false;
    }
  }

  /**
   * Starts only the private Memory link/data endpoints, with no HTTP routes.
   * Returns the bound port, including when configured with port zero.
   * `repeat` schedules the check that fences the host's contexts when this
   * toolshed's ownership changes.
   */
  async start(server: Server, repeat: Repeat = repeatOnInterval) {
    const c = this.config;
    const epochs = new RoutedEpochStore(c.epochLedger);
    const host = new RoutedMemoryHost({
      server,
      identity,
      deployment: c.deployment,
      epochs,
      routers: c.routers,
      ownership: (space) => this.ownership(space),
      limits: c.limits,
    });
    try {
      const listener = await listenRoutedMemory({
        host,
        hostname: c.hostname,
        port: c.port,
        certificate: Deno.readTextFileSync(c.certificate),
        key: Deno.readTextFileSync(c.key),
      });
      // Contexts record the epoch they were admitted under, so they can only
      // fall out of date when the directory changes or becomes unavailable.
      let fenced = this.#generation;
      const stopFencing = repeat(() => {
        this.#current();
        if (this.#generation === fenced) return;
        fenced = this.#generation;
        host.fenceOwnership();
      }, 500);
      return {
        port: listener.port,
        close: async () => {
          stopFencing();
          try {
            await listener.close();
          } finally {
            epochs.close();
          }
        },
      };
    } catch (error) {
      host.close();
      epochs.close();
      throw error;
    }
  }
}
