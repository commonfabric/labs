/** Generic invitation commands use the same signed client as browser shells. */
import { dirname, resolve } from "@std/path";
import { Command, ValidationError } from "@cliffy/command";
import type { Identity } from "@commonfabric/identity";
import {
  hasPrincipalMethod,
  type PrincipalDID,
} from "@commonfabric/identity/did";
import { profileAddressee } from "@commonfabric/piece/ops";
import {
  buildInviteLink,
  createInviteCredentials,
  type InviteAccess,
  type InviteAddressee,
  inviteCodeVerifier,
  isInviteAccess,
  normalizeInviteHost,
  SPACE_INVITE_CAPABILITY,
  SpaceInviteClient,
  type SpaceInviteRedeemer,
  type SpaceInviteSession,
} from "@commonfabric/runner/space-invites";
import { settingsForDeployedClient } from "@commonfabric/runner/deployment-meta";
import { namesInstancesByDefault } from "@commonfabric/runner/instance-naming";
import { StorageManager } from "@commonfabric/runner/storage/cache";
import { loadIdentity } from "../lib/identity.ts";
import { loadPieces } from "../lib/piece.ts";
import { parseSpaceOptions } from "./piece.ts";

interface InviteRequestBinding {
  host: string;
  space: string;
  issuer: string;
  access: InviteAccess;
  ttlSeconds: number;
  maxUses: number;

  /** The principal of the profile the invitation is addressed to, if any. */
  addresseePrincipal: string | undefined;

  /** The space of the profile the invitation is addressed to, if any. */
  addresseeProfile: string | undefined;
}

interface PreparedInviteRequest extends InviteRequestBinding {
  version: 1;
  inviteId: string;
  code: string;
}

async function prepareInviteRequest(
  binding: InviteRequestBinding,
  requestedPath?: string,
): Promise<{ request: PreparedInviteRequest; requestFile: string }> {
  const request: PreparedInviteRequest = {
    version: 1,
    ...binding,
    ...createInviteCredentials(),
  };
  inviteCodeVerifier(request);
  let requestFile: string;
  if (requestedPath !== undefined) {
    requestFile = resolve(requestedPath);
    const parent = await Deno.lstat(dirname(requestFile));
    if (
      !parent.isDirectory || parent.isSymlink ||
      (parent.mode !== null && (parent.mode & 0o077) !== 0)
    ) {
      throw new ValidationError(
        "Invitation request parent must be a private directory (0700).",
      );
    }
  } else {
    const state = Deno.env.get("XDG_STATE_HOME");
    const home = Deno.env.get("HOME");
    if (!state && !home) {
      throw new ValidationError(
        "Specify --request-file when no user state directory is configured.",
      );
    }
    const directory = state
      ? resolve(state, "commonfabric", "space-invites")
      : resolve(home!, ".local", "state", "commonfabric", "space-invites");
    await Deno.mkdir(directory, { recursive: true, mode: 0o700 });
    const info = await Deno.lstat(directory);
    if (
      !info.isDirectory || info.isSymlink ||
      (info.mode !== null && (info.mode & 0o077) !== 0)
    ) {
      throw new ValidationError(
        "Invitation request directory must be a private directory (0700).",
      );
    }
    requestFile = resolve(directory, `${request.inviteId}.json`);
  }
  let file: Deno.FsFile;
  try {
    file = await Deno.open(requestFile, {
      createNew: true,
      write: true,
      mode: 0o600,
    });
  } catch (error) {
    if (
      !(error instanceof Deno.errors.AlreadyExists) ||
      requestedPath === undefined
    ) throw error;
    const info = await Deno.lstat(requestFile);
    if (
      !info.isFile || info.isSymlink ||
      (info.mode !== null && (info.mode & 0o077) !== 0)
    ) {
      throw new ValidationError(
        "Invitation request file must be a private regular file (0600).",
      );
    }
    using retainedFile = await Deno.open(requestFile, { read: true });
    const opened = await retainedFile.stat();
    if (
      !opened.isFile || info.ino === null ||
      opened.dev !== info.dev || opened.ino !== info.ino ||
      (opened.mode !== null && (opened.mode & 0o077) !== 0)
    ) {
      throw new ValidationError(
        "Invitation request file changed while opening.",
      );
    }
    let stored: unknown;
    try {
      stored = JSON.parse(await new Response(retainedFile.readable).text());
    } catch {
      throw new ValidationError("Invalid invitation request file.");
    }
    if (
      stored === null || typeof stored !== "object" || !("version" in stored) ||
      stored.version !== 1 ||
      !("inviteId" in stored) || typeof stored.inviteId !== "string" ||
      !("code" in stored) || typeof stored.code !== "string"
    ) {
      throw new ValidationError("Invalid invitation request file.");
    }
    for (const [key, value] of Object.entries(binding)) {
      if (Reflect.get(stored, key) !== value) {
        throw new ValidationError(
          "Invitation request file does not match the host, space, signing identity, or creation options.",
        );
      }
    }
    const retained: PreparedInviteRequest = {
      version: 1,
      ...binding,
      inviteId: stored.inviteId,
      code: stored.code,
    };
    try {
      inviteCodeVerifier(retained);
    } catch {
      throw new ValidationError("Invalid invitation request file.");
    }
    return { request: retained, requestFile };
  }
  using ownedFile = file;
  const bytes = new TextEncoder().encode(JSON.stringify(request) + "\n");
  let written = 0;
  while (written < bytes.length) {
    written += await ownedFile.write(bytes.subarray(written));
  }
  await ownedFile.sync();
  return { request, requestFile };
}

/** Usage line for a command that requires an invitation ID. */
const requiredInviteIdUsage = "<invite-id> | [options] -- <invite-id>";

/**
 * Returns the invitation ID a command names, written either as its argument or
 * as the one word after `--`, or `undefined` when it names none. Throws a
 * `ValidationError` when it names one in both places, or when more than one
 * word follows `--`.
 *
 * An invitation ID may begin with "-". The parser reads such a word in the
 * argument's place as an option, and sets every word after `--` aside unparsed,
 * so an ID beginning with "-" is written after `--`.
 */
function optionalInviteId(
  argument: string | undefined,
  literal: readonly string[],
): string | undefined {
  if (literal.length === 0) return argument;
  if (literal.length > 1) {
    throw new ValidationError(
      "Only the invitation ID may follow `--`; options go before it.",
    );
  }
  if (argument !== undefined) {
    throw new ValidationError(
      "Name the invitation ID either before or after `--`, not both.",
    );
  }
  return literal[0];
}

/**
 * Like {@link optionalInviteId}, except that naming no invitation ID throws a
 * `ValidationError`.
 */
function requiredInviteId(
  argument: string | undefined,
  literal: readonly string[],
): string {
  const inviteId = optionalInviteId(argument, literal);
  if (inviteId === undefined) {
    throw new ValidationError("Missing argument: `invite-id`.");
  }
  return inviteId;
}

/**
 * Opens what the commands send on: memory sessions on `space`, signing as
 * `as`, at the memory server the deployment behind `apiUrl` publishes, and
 * what closes them. A `session` left out sends administration over HTTP
 * alone, and a `redeemer` left out sends redemption over HTTP alone.
 */
export type InviteStorageOpener = (
  options: { as: Identity; apiUrl: URL; space: PrincipalDID },
) => Promise<{
  session?: SpaceInviteSession;
  redeemer?: SpaceInviteRedeemer;
  close(): Promise<void>;
}>;

/** The storage manager the invitation commands open their sessions on. */
type InviteStorageManager = ReturnType<typeof StorageManager.open>;

/** How {@link inviteStorageOpener} reaches a deployment, injectable for a test. */
export interface InviteStorageDeps {
  settings: typeof settingsForDeployedClient;

  /** Opens the storage manager the sessions are opened on. */
  open(options: { as: Identity; memoryHost: URL }):
    & Pick<InviteStorageManager, "setInstanceNames" | "close">
    & Partial<Pick<InviteStorageManager, "administerInvites" | "redeemInvite">>;
}

const defaultInviteStorageDeps: InviteStorageDeps = {
  settings: settingsForDeployedClient,
  open: (options) => StorageManager.open(options),
};

/**
 * Returns the default `InviteStorageOpener`, over a storage manager of its
 * own at the memory host the deployment's metadata names, as `loadPieces()`
 * opens one. Its sessions declare the naming mode a runtime given the
 * deployment's settings would. An effect `deps` leaves out is the default.
 */
export function inviteStorageOpener(
  deps: Partial<InviteStorageDeps> = {},
): InviteStorageOpener {
  const { settings, open } = { ...defaultInviteStorageDeps, ...deps };
  return async ({ as, apiUrl, space }) => {
    const { experimental, memoryHost } = await settings({
      apiUrl,
      env: Deno.env.get,
    });
    const manager = open({ as, memoryHost });
    // The server admits a session by the naming mode it declares (INV-16),
    // and no runtime is here to declare one.
    manager.setInstanceNames(namesInstancesByDefault(experimental));
    const administer = manager.administerInvites?.bind(manager);
    const redeem = manager.redeemInvite?.bind(manager);
    return {
      ...(administer === undefined
        ? {}
        : { session: (invite) => administer(space, invite) }),
      ...(redeem === undefined
        ? {}
        : { redeemer: (invite) => redeem(space, invite) }),
      close: () => manager.close(),
    };
  };
}

/**
 * Returns the addressee of an invitation for the profile that is the root of
 * `profile`, read as `identity` from the deployment behind `apiUrl`.
 *
 * @throws ValidationError when the space holds no profile that represents one
 *   principal, or the identity is refused it.
 */
export type InviteAddresseeResolver = (
  options: { apiUrl: string; identity: string; profile: PrincipalDID },
) => Promise<InviteAddressee>;

/**
 * The default {@link InviteAddresseeResolver}, which reads the profile's label
 * through a runtime of its own, as `profileAddressee()` does.
 */
const resolveProfileAddressee: InviteAddresseeResolver = async (
  { apiUrl, identity, profile },
) => {
  const pieces = await loadPieces({ apiUrl, identity, space: profile });
  try {
    const found = await profileAddressee(pieces.runtime, profile);
    if ("refused" in found) {
      throw new ValidationError(
        `--for-profile names no profile to address: ${found.refused}.`,
      );
    }
    return found.addressee;
  } finally {
    await pieces.runtime.dispose();
  }
};

/**
 * Builds the `cf space invite` command group, which sends on the storage
 * `openStorage` opens, and reads the addressee of an invitation addressed to a
 * profile through `resolveAddressee`.
 */
export function buildSpaceInviteCommand(
  openStorage: InviteStorageOpener = inviteStorageOpener(),
  resolveAddressee: InviteAddresseeResolver = resolveProfileAddressee,
) {
  // A client sends on memory sessions on the space as the identity, which
  // reach the process serving the space; they close when the returned value
  // is disposed.
  const client = async (
    options: { identity?: string; apiUrl?: string; space?: string },
  ) => {
    const config = parseSpaceOptions(options);
    if (!hasPrincipalMethod(config.space)) {
      throw new ValidationError("Invitations require an explicit space DID.");
    }
    const space = config.space;
    const signer = await loadIdentity(config.identity);
    const storage = await openStorage({
      as: signer,
      apiUrl: new URL(config.apiUrl),
      space,
    });
    return {
      config,
      issuer: signer.did(),
      client: new SpaceInviteClient({
        host: config.apiUrl,
        space,
        signer,
        ...(storage.session === undefined ? {} : { session: storage.session }),
        ...(storage.redeemer === undefined
          ? {}
          : { redeemer: storage.redeemer }),
      }),
      [Symbol.asyncDispose]: () => storage.close(),
    };
  };
  return new Command()
    .name("invite").description(
      "Create, redeem, and revoke generic space invitations.",
    ).default("help")
    .globalEnv("CF_API_URL=<url:string>", "URL of the fabric service.", {
      prefix: "CF_",
    })
    .globalOption("-a,--api-url <url:string>", "URL of the fabric service.")
    .globalEnv("CF_IDENTITY=<path:string>", "Path to an identity keyfile.", {
      prefix: "CF_",
    })
    .globalOption("-i,--identity <path:string>", "Path to an identity keyfile.")
    .globalEnv("CF_SPACE=<space:string>", "Target space DID.", {
      prefix: "CF_",
    })
    .globalOption("-s,--space <space:string>", "Target space DID.")
    .command("create", "Create an invitation; output contains the bearer code.")
    .option(
      "--access <access:string>",
      "READ, WRITE, or OWNER access. OWNER makes every holder of the link a full owner.",
    )
    .option(
      "--ttl <seconds:integer>",
      "Admission lifetime in seconds, at most 2592000.",
    )
    .option(
      "--max-uses <count:integer>",
      "Distinct identities admitted, at most 1000.",
      { default: 1 },
    )
    .option(
      "--request-file <path:string>",
      "Persist or reuse a private creation request for exact retries.",
    )
    .option(
      "--shell <origin:string>",
      "Shell origin for a fragment-secret join link.",
    )
    .option(
      "--for-profile <space:string>",
      "Address the invitation to the profile that is this space's root; only the principal it represents can redeem it.",
    )
    .action(async (options) => {
      if (!isInviteAccess(options.access)) {
        throw new ValidationError("--access must be READ, WRITE, or OWNER.");
      }
      if (options.ttl === undefined) {
        throw new ValidationError("--ttl is required.");
      }
      if (
        options.ttl < 1 || options.ttl > SPACE_INVITE_CAPABILITY.maxTtlSeconds
      ) {
        throw new ValidationError("--ttl must be between 1 and 2592000.");
      }
      if (
        options.maxUses < 1 || options.maxUses > SPACE_INVITE_CAPABILITY.maxUses
      ) {
        throw new ValidationError("--max-uses must be between 1 and 1000.");
      }
      if (options.forProfile !== undefined) {
        if (!hasPrincipalMethod(options.forProfile)) {
          throw new ValidationError("--for-profile must be a space DID.");
        }
        if (options.maxUses !== 1) {
          throw new ValidationError(
            "--for-profile admits one identity, so --max-uses must be 1.",
          );
        }
      }
      const shell = options.shell === undefined
        ? undefined
        : normalizeInviteHost(options.shell);
      await using opened = await client(options);
      const { client: api, config, issuer } = opened;
      const addressee = options.forProfile === undefined
        ? undefined
        : await resolveAddressee({
          apiUrl: config.apiUrl,
          identity: config.identity,
          profile: options.forProfile as PrincipalDID,
        });
      const { request, requestFile } = await prepareInviteRequest({
        host: normalizeInviteHost(config.apiUrl),
        space: config.space,
        issuer,
        access: options.access,
        ttlSeconds: options.ttl,
        maxUses: options.maxUses,
        addresseePrincipal: addressee?.principal,
        addresseeProfile: addressee?.profile,
      }, options.requestFile);
      console.error(
        `Invite request saved: ${requestFile} (reuse with --request-file)`,
      );
      const invite = await api.create({
        ...request,
        ...(addressee === undefined ? {} : { addressee }),
      });
      console.log(
        JSON.stringify({
          ...invite,
          requestFile,
          ...(shell
            ? {
              link: buildInviteLink(shell, {
                host: config.apiUrl,
                space: config.space,
                inviteId: invite.inviteId,
                code: invite.code,
              }),
            }
            : {}),
        }),
      );
    })
    .command(
      "redeem [invite-id:string]",
      "Redeem as the identity keyfile's DID.",
    )
    .usage(requiredInviteIdUsage)
    .option(
      "--code-file <path:string>",
      "File containing the bearer code; use - for stdin.",
    )
    .action(async function (options, argument) {
      const inviteId = requiredInviteId(argument, this.getLiteralArgs());
      if (!options.codeFile) {
        throw new ValidationError("--code-file is required.");
      }
      const code = (options.codeFile === "-"
        ? await new Response(Deno.stdin.readable).text()
        : await Deno.readTextFile(options.codeFile)).trim();
      await using opened = await client(options);
      console.log(
        JSON.stringify(await opened.client.redeem({ inviteId, code })),
      );
    })
    .command("list", "List active invitations without their verifiers.")
    .action(async (options) => {
      await using opened = await client(options);
      console.log(JSON.stringify(await opened.client.list()));
    })
    .command(
      "revoke [invite-id:string]",
      "Disable admission without removing existing access.",
    )
    .usage(requiredInviteIdUsage)
    .action(async function (options, argument) {
      const inviteId = requiredInviteId(argument, this.getLiteralArgs());
      await using opened = await client(options);
      console.log(JSON.stringify(await opened.client.revoke(inviteId)));
    })
    .command(
      "receipts [invite-id:string]",
      "List distinct invitation and identity receipt pairs.",
    )
    .usage("[invite-id] | [options] -- <invite-id>")
    .action(async function (options, argument) {
      const inviteId = optionalInviteId(argument, this.getLiteralArgs());
      await using opened = await client(options);
      console.log(JSON.stringify(await opened.client.receipts(inviteId)));
    });
}
