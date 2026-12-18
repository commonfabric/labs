/** Transitions checkpointed spaces into a fresh, closed signed deployment. */

import { dirname, join, resolve } from "@std/path";

import { aclOwner } from "@commonfabric/memory/acl";
import {
  formatAddress,
  parseAddressLenient,
} from "@commonfabric/row-client/address";

import { SigningKey } from "../../row-client/src/identity/mod.ts";
import { boards } from "./boards.ts";
import {
  type Created,
  createProfileHome,
  directory,
  type Member,
} from "./directory.ts";
import { deploymentIdentities, type TransitionIdentity } from "./identity.ts";
import { carryMaps, encodeArguments } from "./maps.ts";
import { buildServer, serveDirectory } from "./native.ts";
import type { Session } from "./session.ts";
import {
  type Declaration,
  guarded,
  type Integrity,
  readCopies,
  snapshot,
  type SourceRow,
} from "./source.ts";
import {
  connect,
  destination,
  eventFor,
  type Installation,
  type Server,
  submit,
} from "./target.ts";
import { compareViews, type ViewerResult } from "./verify.ts";
import { write } from "./write.ts";

/** The Home service pins current document coordinates for its principal. */
export interface Space {
  legacy: string;
  catalog?: Declaration[];
  home?: { binding?: string; root?: string };
}

/** Frozen source inventory and the authority of the eventual deployment. */
export interface Inventory {
  spaces: Record<string, Space>;
  authority: string;
  controls?: string;
}

/** The complete set of proposed changes to a newly created space. */
export interface Review {
  file: string;
  space: string;
  members: Member[];
  temporary: Member[];
}

/** The server directory must be new. Closed input cancels all grants. */
export interface Options extends Inventory {
  source: string;
  target: string;
  carry: readonly string[];
  key: SigningKey;
  confirm: (review: readonly Review[]) => boolean | Promise<boolean>;
  rehearsal?: boolean;
  topicLimit?: number;
  compiled?: Awaited<ReturnType<typeof buildServer>>;
  onBusy?: (ms: number) => void;
  onStep?: (step: "read" | "write" | "verify") => void;
}

/** A source coordinate and the creation receipt or reason for omission. */
export type Item = Omit<SourceRow, "document" | "history"> & {
  status: "carried" | "refused" | "skipped";
  count: number;
  targetId?: string;
  clientEventId?: string;
  instance?: string;
  planHash?: string;
  recipient?: string;
};

interface Counts {
  carried: number;
  skipped: number;
  refused: number;
  explicit: number;
  spaceGoverned: number;
  missingCarryMap: number;
  unmappedLabels: number;
  incompatible: number;
  reasons: Record<string, number>;
}

type Admin = Awaited<ReturnType<typeof directory>>;
interface SpaceResult {
  file: string;
  reason?: string;
  omitted: { legacy: string; reason: string }[];
  created?: Created;
  installations: Record<string, Installation>;
  grants: Awaited<ReturnType<Admin["membership"]>>[];
  revoked: string[];
  left: boolean;
  address?: string;
  additionalBoards: { address: string; installation: Installation }[];
}

/** Report of the closed deployment, including each temporary viewer check. */
export interface Report {
  issuer: string;
  server: string;
  rehearsal: boolean;
  integrity: Integrity[];
  identities: TransitionIdentity[];
  principalMap: Record<string, string>;
  spaces: SpaceResult[];
  directory?: SpaceResult;
  items: Item[];
  counts: Record<string, Counts>;
  viewers: ViewerResult[];
}

function totals(items: Item[], carry: readonly string[]) {
  const counts: Record<string, Counts> = Object.create(null);
  const bucket = (kind: string) =>
    counts[kind] ??= {
      carried: 0,
      skipped: 0,
      refused: 0,
      explicit: 0,
      spaceGoverned: 0,
      missingCarryMap: 0,
      unmappedLabels: 0,
      incompatible: 0,
      reasons: Object.create(null),
    };
  carry.forEach(bucket);
  for (const item of items) {
    const c = bucket(item.kind);
    c[item.status] += item.count;
    if (item.status === "carried") {
      if (item.label === "space-governed") c.spaceGoverned++;
      else c.explicit++;
    }
    if (item.reason) {
      c.reasons[item.reason] = (c.reasons[item.reason] ?? 0) + item.count;
      if (item.reason === "missing-carry-map") c.missingCarryMap++;
      if (["unmapped-label", "missing-root-label"].includes(item.reason)) {
        c.unmappedLabels++;
      }
      if (item.reason === "incompatible") c.incompatible++;
    }
  }
  return counts;
}

function empty(file: string): SpaceResult {
  return {
    file,
    omitted: [],
    installations: Object.create(null),
    additionalBoards: [],
    grants: [],
    revoked: [],
    left: false,
  };
}

/** Drops unresolved subjects before testing for an owner. */
function members(
  config: Space,
  copy: ReturnType<typeof snapshot>,
  identities: Map<string, TransitionIdentity>,
  result: SpaceResult,
  issuer: string,
) {
  const members: Member[] = [];
  const { acl } = copy;
  if (config.home || acl && aclOwner(acl, config.legacy) === config.legacy) {
    result.reason = "home";
  } else if (!acl) result.reason = "missing-member-list";
  else {
    for (const [legacy, role] of Object.entries(acl)) {
      const person = identities.get(legacy);
      const did = legacy === "*" && role !== "OWNER"
        ? "*"
        : person && "did" in person
        ? person.did
        : undefined;
      if (!role || !did || did === issuer) {
        result.omitted.push({
          legacy,
          reason: person && "reason" in person
            ? person.reason
            : "invalid-member",
        });
        continue;
      }
      if (members.some((m) => m.did === did)) {
        result.reason = "conflicting-members";
        continue;
      }
      members.push({ did, role });
    }
    if (!members.some((m) => m.role === "OWNER")) {
      result.reason = "no-carried-owner";
    }
  }
  return members;
}

type Build = Awaited<ReturnType<typeof buildServer>>;

/** Formats a permanent address on the deployment named in the inventory. */
function instanceAddress(authority: string, space: string, instance: string) {
  return formatAddress({
    authority: parseAddressLenient("cf://" + authority).authority,
    space,
    entity: { kind: "row", id: Uint8Array.fromHex(instance) },
    tokens: [],
  });
}

interface Job {
  file: string;
  config: Space;
  path: string;
  copy: ReturnType<typeof snapshot>;
  result: SpaceResult;
  list: Member[];
  viewers: { key: SigningKey; member?: Member }[];
  groups: { items: Item[]; installations: Record<string, Installation> }[];
}

/** Creates and installs each selected application once in this space. */
async function install(admin: Admin, job: Job, build: Build, options: Options) {
  const { carry, authority } = options;
  const { result, file, list, viewers } = job;
  const created = result.created = await admin.create();
  for (const map of carryMaps) {
    if (
      !carry.includes(map.kind) ||
      result.installations[map.pattern]
    ) continue;
    result.installations[map.pattern] = await admin.install(
      created,
      build.patterns[map.pattern],
    );
  }
  result.address = instanceAddress(
    authority,
    created.did,
    Object.values(result.installations)[0].instance,
  );
  return {
    file,
    space: created.did,
    members: list,
    temporary: viewers.flatMap((v) =>
      v.member ? [{ did: v.key.did, role: v.member.role }] : []
    ),
  };
}

/** Only the independent directory survives under transition ownership. */
async function publishDirectory(
  admin: Admin,
  session: Session,
  jobs: Job[],
  build: Build,
  authority: string,
) {
  const index = empty("carried-spaces");
  const created = index.created = await admin.create();
  const installation = index.installations.directory = await admin
    .install(created, build.patterns.directory);
  index.address = instanceAddress(
    authority,
    created.did,
    installation.instance,
  );
  const target = destination(installation, {
    verb: "record",
    view: "spaces",
  });
  for (const { result, list } of jobs) {
    if (!result.created) continue;
    const space = result.created.did;
    for (
      const address of [
        ...Object.values(result.installations).map(({ instance }) =>
          instanceAddress(authority, space, instance)
        ),
        ...result.additionalBoards.map((b) => b.address),
      ]
    ) {
      for (const { did } of list) {
        if (did === "*") continue;
        const args = encodeArguments(
          [address, did],
          target.plan,
          target.verb!.argumentRowType,
        );
        const event = eventFor(
          {
            file: result.file,
            id: did,
            kind: "directory",
            history: 0,
            scope: "space",
          },
          created.space,
          target,
          args,
          Date.now(),
        );
        const outcome = await submit(session, event);
        if (
          outcome.kind !== "committed" ||
          outcome.minted.length !== 1
        ) throw new Error("Directory publication failed");
      }
    }
  }

  return index;
}

/** Checks fresh source projections while each generated principal has its role. */
async function checkSpace(
  admin: Admin,
  server: Server,
  job: Job,
  options: Options,
  identities: Map<string, TransitionIdentity>,
  checks: ViewerResult[],
) {
  const { key } = options;
  const { path, config, result, viewers, list } = job;
  const created = result.created;
  if (!created) return;
  for (const member of list) {
    result.grants.push(await admin.membership(created, member));
  }
  const current = snapshot(path, config.legacy, config.catalog);

  for (const viewer of viewers) {
    const temporary = viewer.member
      ? { role: viewer.member.role, did: viewer.key.did }
      : undefined;
    if (temporary) {
      result.grants.push(
        await admin.membership(created, temporary),
      );
    }
    try {
      let summary: ViewerResult | undefined;
      for (const group of job.groups) {
        const comparison = await compareViews(
          server,
          created.space,
          group.items,
          current.rows,
          identities,
          group.installations,
          key.did,
          viewer.key,
          viewer.member,
          current.acl,
        );
        if (!summary) {
          summary = comparison;
          checks.push(summary);
        } else {
          summary.matches += comparison.matches;
          for (const diff of comparison.differences) {
            summary.differences.push(diff);
          }
          for (const id of comparison.unchecked) summary.unchecked.push(id);
        }
      }
      options.onStep?.("verify");
    } finally {
      if (temporary) {
        await admin.membership(created, temporary, true);
        result.revoked.push(temporary.did);
      }
    }
  }
  await admin.leave(created);
  result.left = true;
}

/** Refuses an archive location even through a symlinked parent. */
function outsideArchive(dir: string) {
  if (
    Deno.realPathSync(dir).split("/").some((p) =>
      p.toLowerCase() === "cf-snapshots"
    )
  ) {
    throw new Error("Use a destination outside the archive");
  }
}

/** Finishes all application writes before asking for any membership change. */
async function populate(
  server: Server,
  target: string,
  build: Build,
  options: Options,
  jobs: Job[],
  identities: Map<string, TransitionIdentity>,
  people: Map<string, Member>,
) {
  const { authority, key } = options;
  // Keep the exact client plans after the temporary compiler directory is removed.
  const patterns: Build["patterns"] = Object.create(null);
  for (const [name, pattern] of Object.entries(build.patterns)) {
    const plan = join(target, name + ".plan");
    Deno.copyFileSync(pattern.plan, plan);
    patterns[name] = { ...pattern, plan };
  }
  const pinned = { ...build, patterns };
  const session = await connect(server, key);
  const items: Item[] = [];
  const checks: ViewerResult[] = [];
  const review: Review[] = [];
  let index: SpaceResult | undefined;
  try {
    const admin = await directory(session, key);
    try {
      for (const job of jobs) {
        const { copy, result } = job;
        if (!result.reason) {
          review.push(await install(admin, job, pinned, options));
        }
        const volumes = result.created && options.carry.includes("topics")
          ? boards(copy.rows, options.topicLimit)
          : [copy.rows];
        for (const [i, rows] of volumes.entries()) {
          let installations = result.installations;
          if (i > 0 && result.created) {
            const installation = await admin.instantiate(
              result.created,
              installations.topics,
            );
            const address = instanceAddress(
              authority,
              result.created.did,
              installation.instance,
            );
            result.additionalBoards.push({ address, installation });
            installations = { topics: installation };
          }
          const batch = await write(
            options,
            session,
            rows,
            identities,
            result.created?.space ?? "",
            installations,
            result.reason,
          );
          job.groups.push({ items: batch, installations });
          for (const item of batch) items.push(item);
        }
      }
      if (review.length) {
        index = await publishDirectory(
          admin,
          session,
          jobs,
          pinned,
          authority,
        );
        const created = index.created!;
        review.push({
          file: index.file,
          space: created.did,
          members: [...people.values()],
          temporary: [],
        });
        if (
          !await options.confirm(structuredClone(review))
        ) throw new Error("Membership review canceled");
        for (const member of people.values()) {
          index.grants.push(await admin.membership(created, member));
        }
      }
      for (const job of jobs) {
        await checkSpace(
          admin,
          server,
          job,
          options,
          identities,
          checks,
        );
      }
    } finally {
      await admin.close();
    }
  } finally {
    await session.close();
  }
  return { items, checks, index };
}

/** Runs the mandatory comparison before removing temporary roles and leaving. */
export async function runTransition(options: Options): Promise<Report> {
  const { source, key, carry, authority } = options;
  if (
    !carry.length || carry.some((k) => !carryMaps.some((m) => m.kind === k)) ||
    !authority ||
    authority.includes("/") ||
    parseAddressLenient("cf://" + authority + "/" + key.did).space !==
      key.did ||
    (options.topicLimit !== undefined &&
      (!options.rehearsal || !Number.isSafeInteger(options.topicLimit) ||
        options.topicLimit < 1))
  ) throw new Error("Invalid transition inventory");
  const target = resolve(options.target);
  outsideArchive(dirname(target));
  if (options.controls) outsideArchive(options.controls);
  const { result, integrity } = await guarded(source, async (paths) => {
    const { copies, bindings, profiles, principals } = readCopies(
      options,
      paths,
    );
    options.onStep?.("read");
    const { identities, profiles: profileKeys } = await deploymentIdentities({
      bindings,
      profiles,
      controls: options.controls,
    }, principals);
    const principalMap = Object.fromEntries(
      [...identities.values()].flatMap((p) =>
        "did" in p ? [[p.legacy, p.did]] : []
      ),
    );
    const people = new Map<string, Member>();
    const spaces: SpaceResult[] = [];
    const jobs: Job[] = [...copies].map(([file, copy], i) => {
      const result = empty(file);
      spaces.push(result);
      const config = options.spaces[file];
      const list = members(config, copy, identities, result, key.did);
      const viewers: { key: SigningKey; member?: Member }[] = [];
      if (!result.reason) {
        for (const member of list) {
          if (member.did !== "*") {
            people.set(member.did, { did: member.did, role: "READ" });
          }
          if (!viewers.some((v) => v.member?.role === member.role)) {
            viewers.push({ key: new SigningKey(), member });
          }
        }
        viewers.push({ key: new SigningKey() });
      }
      return {
        file,
        config,
        path: paths[i],
        copy,
        result,
        list,
        viewers,
        groups: [],
      };
    });
    const dir = Deno.makeTempDirSync();
    try {
      const build = options.compiled ?? await buildServer(dir, true);
      return await serveDirectory(
        target,
        build.binary,
        key.did,
        jobs.filter((j) => !j.result.reason).length + 1,
        async (server) => {
          while (profileKeys.length) {
            await createProfileHome(
              server.url,
              server.server,
              profileKeys.pop()!,
            );
          }
          const { items, checks, index } = await populate(
            server,
            target,
            build,
            options,
            jobs,
            identities,
            people,
          );
          return {
            issuer: key.did,
            server: server.server,
            rehearsal: !!options.rehearsal,
            identities: [...identities.values()],
            principalMap,
            spaces,
            directory: index,
            items,
            counts: totals(items, carry),
            viewers: checks,
          };
        },
        profileKeys.map((key) => key.did),
      );
    } finally {
      Deno.removeSync(dir, { recursive: true });
    }
  });
  // The owner decides whether to start this configuration after reading the report.
  Deno.renameSync(join(target, "server.json"), join(target, "open.json"));
  return { ...result, integrity };
}

/** Renders source integrity, omissions, grants, and parity evidence. */
export function formatReport(report: Report) {
  return JSON.stringify(report, null, 2);
}
