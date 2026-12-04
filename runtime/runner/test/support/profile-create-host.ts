/**
 * Creates profiles the way Home does, through the real `profile-create.tsx`,
 * for tests that need a profile in a space of its own, on a memory server that
 * enforces access-control lists. A test can instead create a profile of a
 * shape it names, its space's root or not, without depending on what the
 * create pattern currently does about roots, and can name what the profile's
 * space grants every principal in place of what the create pattern grants.
 */

import { fromFileUrl } from "@std/path";
import type { Signer } from "@commonfabric/memory/interface";
import * as MemoryV2Client from "@commonfabric/memory/v2/client";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";

import { namesInstancesByDefault } from "../../src/builder/instance-name.ts";
import { markRendererTrustedEvent } from "../../src/cfc/ui-contract.ts";
import type { RuntimeProgram } from "../../src/harness/types.ts";
import type { NormalizedFullLink } from "../../src/link-types.ts";
import type { Runtime } from "../../src/runtime.ts";
import { DelegationStore } from "../../src/storage/delegation-store.ts";
import type { MemorySpace } from "../../src/storage/interface.ts";
import { loopbackSessionOpenAuth } from "../../src/storage/v2-emulate.ts";
import type { SessionFactory } from "../../src/storage/v2.ts";

/**
 * Opens each session as the principal its signer is, over one server. Each
 * open presents the delegation chain held for the space and that principal,
 * so a space that owns itself opens under its own grant once its chain is
 * held, as it does for the storage manager that created it.
 */
export class PrincipalSessionFactory implements SessionFactory {
  /** Always `true`: the loopback server takes a genesis access list. */
  readonly supportsAclBootstrap = true;

  readonly #server: MemoryV2Server.Server;
  readonly #delegations = new DelegationStore();

  /** Constructs an instance which opens its sessions on `server`. */
  constructor(server: MemoryV2Server.Server) {
    this.#server = server;
  }

  /** @inheritDoc */
  async addDelegationChain(chain: readonly Uint8Array[]): Promise<void> {
    await this.#delegations.add(chain);
  }

  /** @inheritDoc */
  async create(
    space: MemorySpace,
    signer?: Signer,
    requested: MemoryV2Client.MountOptions = {},
  ) {
    const client = await MemoryV2Client.connect({
      instanceNames: namesInstancesByDefault(),
      transport: MemoryV2Client.loopback(this.#server),
    });
    try {
      const session = await client.mount(
        space,
        requested,
        loopbackSessionOpenAuth(this.#delegations, space, signer),
      );
      return { client, session };
    } catch (error) {
      await client.close();
      throw error;
    }
  }
}

const sysDir = fromFileUrl(
  new URL("../../../../patterns/", import.meta.url),
);
const read = (name: string) => Deno.readTextFileSync(sysDir + name);

/**
 * A host that owns a Home-like `profiles` list and embeds the real create
 * pattern.
 */
const CREATE_HOST = [
  "import ProfileCreate from './system/profile-create/profile-create.tsx';",
  "import { pattern, Writable } from 'commonfabric';",
  "import type { ProfileHomeOutput } from './system/profile-home/profile-home.tsx';",
  "",
  "export default pattern(() => {",
  "  const profiles = new Writable<ProfileHomeOutput[]>([]).for('profiles');",
  "  const created = ProfileCreate({ profiles });",
  "  return { profiles, createProfile: created.createProfile };",
  "});",
].join("\n");

/**
 * A host with the same list and stream that creates each profile with an
 * anonymous `inSpace()` granting every principal `WRITE`, passing
 * `SPACE_OPTIONS` in its place: `root: true` for a profile that is its space's
 * root, and `selfOwned: true` for one whose space owns itself.
 */
const SHAPED_HOST = [
  "import { handler, pattern, Writable } from 'commonfabric';",
  "import ProfileHome, { type ProfileHomeOutput } from './system/profile-home/profile-home.tsx';",
  "",
  "const create = handler<",
  "  { name: string },",
  "  { profiles: Writable<ProfileHomeOutput[]> }",
  ">((event, { profiles }) => {",
  "  profiles.push(",
  "    ProfileHome.inSpace(undefined, { grants: { '*': 'WRITE' }SPACE_OPTIONS })({",
  "      initialName: event.name,",
  "    }) as ProfileHomeOutput,",
  "  );",
  "});",
  "",
  "export default pattern(() => {",
  "  const profiles = new Writable<ProfileHomeOutput[]>([]).for('profiles');",
  "  return { profiles, createProfile: create({ profiles }) };",
  "});",
].join("\n");

/** How a profile is created: by the real create pattern, or in a shape named. */
export type ProfileShape = "create" | "root" | "not-root";

/** What a profile's space grants every principal. */
export type WildcardGrant = "READ" | "WRITE";

/**
 * The grant to every principal the create pattern writes, exactly as its
 * source writes it, which `hostProgram()` replaces to grant another level.
 */
const CREATE_WILDCARD = 'grants: { "*": "WRITE" }';

/**
 * The host program that creates a profile of `shape`, with the create
 * pattern granting every principal `wildcard` in place of its own grant when
 * `wildcard` is given, and, with `selfOwned`, in a space that owns itself.
 *
 * @throws Error when `wildcard` or `selfOwned` is given with a shape they do
 *   not apply to, or the create pattern does not write its grant to every
 *   principal exactly once, as `CREATE_WILDCARD`.
 */
function hostProgram(
  shape: ProfileShape,
  wildcard: WildcardGrant | undefined,
  selfOwned: boolean,
): RuntimeProgram {
  if (selfOwned && shape === "create") {
    throw new Error(
      "The `create` shape runs the create pattern, which decides who owns " +
        "the space, so it takes no `selfOwned`",
    );
  }
  const main = shape === "create" ? CREATE_HOST : SHAPED_HOST.replace(
    "SPACE_OPTIONS",
    (shape === "root" ? ", root: true" : "") +
      (selfOwned ? ", selfOwned: true" : ""),
  );
  let create = read("system/profile-create/profile-create.tsx");
  // The create pattern grants every principal WRITE, which is what a
  // deployed profile needs. A test of another grant still wants the real
  // pattern rather than a copy of it, so we compile its source with that one
  // grant replaced by `wildcard`. Should the source stop writing the grant
  // in exactly that form, the replacement would miss, and we throw rather
  // than hand the test a space granting WRITE.
  if (wildcard !== undefined) {
    if (shape !== "create") {
      throw new Error(
        `The \`${shape}\` shape does not run the create pattern, so it ` +
          "takes no `wildcard`",
      );
    }
    if (create.split(CREATE_WILDCARD).length !== 2) {
      throw new Error(
        `\`profile-create.tsx\` does not write \`${CREATE_WILDCARD}\` ` +
          "exactly once",
      );
    }
    create = create.replace(CREATE_WILDCARD, `grants: { "*": "${wildcard}" }`);
  }
  return {
    main: "/main.tsx",
    files: [
      { name: "/main.tsx", contents: main },
      {
        name: "/system/profile-create/profile-create.tsx",
        contents: create,
      },
      {
        name: "/system/profile-home/profile-home.tsx",
        contents: read("system/profile-home/profile-home.tsx"),
      },
    ],
  };
}

const profileLinkListSchema = {
  type: "array",
  items: { type: "unknown", asCell: ["cell"] },
  // deno-lint-ignore no-explicit-any
} as any;

/** The create event as the create surface's submit click sends it. */
function createEvent(name: string): { name: string } {
  const event = {
    name,
    provenance: {
      origin: "dom",
      trusted: true,
      ui: {
        pattern: "ProfileCreateSurface",
        eventIntegrity: ["ProfileCreateSurface"],
        uiContractDataset: { uiAction: "CreateProfile" },
      },
    },
  };
  markRendererTrustedEvent(event);
  return event;
}

/**
 * Creates a profile named `name` through the create pattern, run by `runtime`
 * in its user's home space, and returns the link the host's list holds, which
 * names the slot that links on to the profile. `shape` says how: `create`,
 * the default, through the real create pattern; `root`, as its space's root,
 * reserved in the space's genesis; `not-root`, in a space whose genesis
 * reserves no root. With `selfOwned`, which only `root` and `not-root` take,
 * the profile's space owns itself, and the home space records the delegation
 * its key issued to `runtime`'s user, as the create pattern's spaces do.
 * The host's root lives at `hostCause` in the home space, and with
 * `hostIsRoot` the home space cell links it as the space's root, as a real
 * Home is. With `wildcard`, which only `create` takes, the profile's space
 * grants every principal that and nothing more, in place of what the create
 * pattern grants.
 *
 * @throws Error when a commit fails or the list does not end up holding
 *   exactly one profile in a space other than the home space, or when
 *   `wildcard` is given with a shape other than `create` or the create
 *   pattern does not write its grant to every principal in the one form this
 *   replaces, or when `selfOwned` is given with the `create` shape.
 */
export async function createProfileThroughHome(
  runtime: Runtime,
  name: string,
  options: {
    shape?: ProfileShape;
    hostCause?: string;
    hostIsRoot?: boolean;
    wildcard?: WildcardGrant;
    selfOwned?: boolean;
  } = {},
): Promise<NormalizedFullLink> {
  const space = runtime.userIdentityDID as MemorySpace;
  const setupTx = runtime.edit();
  const host = await runtime.patternManager.compilePattern(
    hostProgram(
      options.shape ?? "create",
      options.wildcard,
      options.selfOwned ?? false,
    ),
    { space, tx: setupTx },
  );
  const result = runtime.run(
    setupTx,
    // deno-lint-ignore no-explicit-any
    host as any,
    {},
    runtime.getCell<Record<string, unknown>>(
      space,
      options.hostCause ?? "profile space access host",
      undefined,
      setupTx,
    ),
  );
  if (options.hostIsRoot) {
    runtime.getSpaceCell(space).withTx(setupTx).key("defaultPattern").set(
      result,
    );
  }
  runtime.prepareTxForCommit(setupTx);
  const setup = await setupTx.commit().settled;
  if (setup.error) throw new Error(setup.error.message);
  await result.pull();

  const createTx = runtime.edit();
  result.withTx(createTx).key("createProfile").send(createEvent(name));
  runtime.prepareTxForCommit(createTx);
  const created = await createTx.commit().settled;
  if (created.error) throw new Error(created.error.message);
  await result.pull();
  await runtime.idle();
  await result.pull();

  const links = result.key("profiles").asSchema(profileLinkListSchema)
    // deno-lint-ignore no-explicit-any
    .get() as any[];
  if (links.length !== 1) {
    throw new Error(`The host lists ${links.length} profiles, not one`);
  }
  const profileLink = links[0].getAsNormalizedFullLink() as NormalizedFullLink;
  if (profileLink.space === space) {
    throw new Error("The profile was created in the home space");
  }

  await runtime.patternManager.flushCompileCacheWrites();
  await runtime.storageManager.synced();
  await runtime.idle();
  await runtime.storageManager.synced();
  return profileLink;
}
