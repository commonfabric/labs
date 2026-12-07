import { Command, EnumType, ValidationError } from "@cliffy/command";
import {
  decodeDelegationChains,
  isCanonicalEd25519DID,
} from "@commonfabric/identity";
import {
  PATTERN_INDEX_ADMIT_ROLES,
  type PatternIndexAdmitRole,
} from "@commonfabric/pattern-index/roles";
import {
  type PatternIndexEmailAccessEntry,
  type PatternIndexEmailAccessStatus,
  PatternIndexError,
  type PatternIndexSetSharingSettingsRequest,
  type PatternIndexSharingSettings,
} from "@commonfabric/pattern-index/client";
import type { PatternIndexStore } from "@commonfabric/pattern-index/store";
import type { PatternIndexFetch } from "@commonfabric/pattern-index/http-fetch";

import { cliText } from "../lib/cli-name.ts";
import { loadIdentity } from "../lib/identity.ts";
import {
  openPatternIndexClient,
  resolvePatternIndexUrl,
} from "@commonfabric/pattern-index/access";
import {
  adoptIndexChain,
  joinPatternIndex,
  type JoinResult,
  moveMembershipRoot,
  parseInviteLink,
} from "@commonfabric/pattern-index/join";
import { render } from "../lib/render.ts";

/** What every `cf index` subcommand takes. */
interface IndexOptions {
  identity?: string;
  patternIndexUrl?: string;
  json?: boolean;
}

/**
 * What `cf index` reaches outside the process: the index's transport, the
 * local membership store, where an invite link is read from, and where the
 * result goes. Each defaults to the real one.
 */
export interface IndexDeps {
  fetchFn?: PatternIndexFetch;

  /** The membership store, in place of the user's own for the index. */
  store?: PatternIndexStore;

  stdin?: ReadableStream<Uint8Array>;
  render?: typeof render;
}

/** The identity keyfile, or a usage error saying how to name one. */
export const requireIdentityPath = (options: { identity?: string }): string => {
  if (options.identity === undefined || options.identity === "") {
    throw new ValidationError(
      "Name the identity cf signs with: pass --identity <keyfile>, or set CF_IDENTITY.",
    );
  }
  return options.identity;
};

/**
 * Rethrows an index refusal of the identity (401 or 403) as what to do about
 * it; anything else as it is.
 */
export const rethrowAsNotMember = (error: unknown): never => {
  if (
    error instanceof PatternIndexError &&
    (error.status === 401 || error.status === 403)
  ) {
    throw new Error(
      "The pattern index does not know this identity as a member, or its member's role may not do this (an admitter may only admit keys, remove the members it admitted, ask whoami and move its root). If it is not a member, join with your invite link (pipe it to cf index join), or adopt a chain from the machine that joined with cf index join --chain <file>.",
    );
  }
  throw error;
};

/** Reads the invite link from stdin, so it never reaches shell history. */
const readLinkFromStdin = async (
  stdin: ReadableStream<Uint8Array> = Deno.stdin.readable,
): Promise<string> => {
  const text = await new Response(stdin).text();
  if (text.trim() === "") {
    throw new ValidationError(
      "Pass the invite link, or pipe it on stdin (so it stays out of shell history).",
    );
  }
  return text;
};

/** What a join prints: who the person is now, and what to do with the root. */
export const joinReport = (result: JoinResult): string =>
  [
    result.joined
      ? `Joined the pattern index as ${result.handle}.`
      : `Already a member of the pattern index as ${result.handle}.`,
    result.rootKeptHere
      ? `Back up ${result.storeDir}: it holds the key your membership is rooted at, and with it your standing on the index.`
      : `This machine holds a chain from your membership's root, not the root itself; back up the root where it is kept.`,
    `Next: ${cliText("cf pattern publish <entry file>")}`,
  ].join("\n");

export async function join(
  options: IndexOptions & { chain?: string },
  link?: string,
  { stdin, render: out = render, ...access }: IndexDeps = {},
): Promise<void> {
  const signer = await loadIdentity(requireIdentityPath(options));
  const baseUrl = resolvePatternIndexUrl(options.patternIndexUrl);
  let result: JoinResult;
  if (options.chain !== undefined) {
    if (link !== undefined) {
      throw new ValidationError(
        "Join with an invite link or with --chain, not both.",
      );
    }
    // `-` is stdin, so a chain fetched from the service the identity's
    // membership is kept on pipes straight in, with no file to clean up.
    const chains = decodeDelegationChains(
      options.chain === "-"
        ? await new Response(stdin ?? Deno.stdin.readable).text()
        : await Deno.readTextFile(options.chain),
    );
    if (chains.length !== 1) {
      throw new ValidationError(
        `${options.chain} holds ${chains.length} chains; an index chain file holds one.`,
      );
    }
    result = await adoptIndexChain({
      baseUrl,
      signer,
      chain: chains[0],
      ...access,
    });
  } else {
    const invite = parseInviteLink(link ?? await readLinkFromStdin(stdin));
    result = await joinPatternIndex({ baseUrl, signer, invite, ...access });
  }
  out(options.json ? result : joinReport(result), { json: options.json });
}

export async function whoami(
  options: IndexOptions,
  { render: out = render, ...access }: IndexDeps = {},
): Promise<void> {
  const signer = await loadIdentity(requireIdentityPath(options));
  const client = await openPatternIndexClient({
    baseUrl: resolvePatternIndexUrl(options.patternIndexUrl),
    signer,
    ...access,
  });
  const member = await client.whoami().catch(rethrowAsNotMember);
  out(
    options.json
      ? { ...member, signer: signer.did() }
      : `${member.handle} (${member.role}${
        member.keys === undefined
          ? ""
          : `, ${member.keys} key${member.keys === 1 ? "" : "s"}`
      }), signing as ${signer.did()}`,
    { json: options.json },
  );
}

/** `on` or `off`, as `cf index sharing` takes them, as a boolean. */
const onOff = (value: string, what: string): boolean => {
  if (value === "on") return true;
  if (value === "off") return false;
  throw new ValidationError(`${what} is on or off, not "${value}".`);
};

/**
 * The change `cf index sharing [on|off] [--self-built on|off]` asks for:
 * only the switches named, or none, which reads the setting.
 *
 * @throws ValidationError for a value other than `on` or `off`.
 */
export const sharingChange = (
  state: string | undefined,
  selfBuilt: string | undefined,
): PatternIndexSetSharingSettingsRequest => ({
  ...(state === undefined ? {} : { enabled: onOff(state, "Sharing") }),
  ...(selfBuilt === undefined
    ? {}
    : { selfBuilt: onOff(selfBuilt, "--self-built") }),
});

/** The setting as lines for a person: what each switch means for them. */
export const sharingLines = (
  settings: PatternIndexSharingSettings,
): string[] => {
  if (!settings.enabled) {
    return [
      "Sharing: off. Nothing of yours is shared on its own (what you shared with cf pattern share stays shared until cf pattern unshare), and search and listings show you only patterns published under a name; a shared pattern you open by its id still works.",
      "Turn it on with cf index sharing on.",
    ];
  }
  return [
    "Sharing: on. Patterns agents make for you are shared anonymously once you have used them in your loom for a day with no newer version and they pass the privacy check, and you see what others share.",
    settings.selfBuilt
      ? "Patterns you build yourself (cf, Claude Code): shared the same way. Turn that off with cf index sharing --self-built off."
      : "Patterns you build yourself (cf, Claude Code): kept private unless you run cf pattern share. Share them by default with cf index sharing --self-built on.",
  ];
};

export async function sharing(
  options: IndexOptions & { selfBuilt?: string },
  state: string | undefined,
  { render: out = render, ...access }: IndexDeps = {},
): Promise<void> {
  const change = sharingChange(state, options.selfBuilt);
  const signer = await loadIdentity(requireIdentityPath(options));
  const client = await openPatternIndexClient({
    baseUrl: resolvePatternIndexUrl(options.patternIndexUrl),
    signer,
    ...access,
  });
  const settings =
    await (Object.keys(change).length === 0
      ? client.getSharingSettings()
      : client.setSharingSettings(change)).catch(rethrowAsNotMember);
  out(options.json ? settings : sharingLines(settings).join("\n"), {
    json: options.json,
  });
}

export async function admit(
  options: IndexOptions & { role?: PatternIndexAdmitRole },
  did: string,
  { render: out = render, ...access }: IndexDeps = {},
): Promise<void> {
  if (!isCanonicalEd25519DID(did)) {
    throw new ValidationError(`"${did}" is not an ed25519 did:key.`);
  }
  const signer = await loadIdentity(requireIdentityPath(options));
  const client = await openPatternIndexClient({
    baseUrl: resolvePatternIndexUrl(options.patternIndexUrl),
    signer,
    ...access,
  });
  const member = await client.admitKey({ did, role: options.role });
  out(
    options.json
      ? { ...member, did }
      : `Admitted ${did} as ${member.handle} (${member.role}).`,
    { json: options.json },
  );
}

/** The queue's entries as lines for a person, one address each. */
export const emailAccessLines = (
  status: PatternIndexEmailAccessStatus,
  entries: PatternIndexEmailAccessEntry[],
): string[] => {
  if (entries.length === 0) {
    return [
      status === "pending"
        ? "No address is waiting to enroll."
        : `No address is ${status}.`,
    ];
  }
  const since = status === "pending" ? "asked" : status;
  return [
    ...entries.map(({ email, at }) =>
      at === null ? email : `${email}  (${since} ${at})`
    ),
    ...(status === "pending"
      ? [`Let one in with ${cliText("cf index allow-email <address>")}.`]
      : []),
  ];
};

export async function emailQueue(
  options: IndexOptions & { status?: PatternIndexEmailAccessStatus },
  { render: out = render, ...access }: IndexDeps = {},
): Promise<void> {
  const status = options.status ?? "pending";
  const signer = await loadIdentity(requireIdentityPath(options));
  const client = await openPatternIndexClient({
    baseUrl: resolvePatternIndexUrl(options.patternIndexUrl),
    signer,
    ...access,
  });
  const { entries } = await client.listEmailAccess({ status });
  out(
    options.json ? { entries } : emailAccessLines(status, entries).join("\n"),
    { json: options.json },
  );
}

/** `cf index allow-email` and `reject-email`: one admin decision. */
const decideEmail = (allow: boolean) =>
async (
  options: IndexOptions,
  email: string,
  { render: out = render, ...access }: IndexDeps = {},
): Promise<void> => {
  if (!/^[^@\s]+@[^@\s]+$/.test(email)) {
    throw new ValidationError(`"${email}" is not an email address.`);
  }
  const signer = await loadIdentity(requireIdentityPath(options));
  const client = await openPatternIndexClient({
    baseUrl: resolvePatternIndexUrl(options.patternIndexUrl),
    signer,
    ...access,
  });
  const decided = await client.decideEmail({ email, allow });
  out(
    options.json
      ? decided
      : decided.status === "rejected"
      ? `Rejected ${decided.email}: signing in with it no longer enrolls a key.`
      : decided.enrolled === 0
      ? `Allowed ${decided.email}: no waiting key joined; signing in with it now enrolls the key presented.`
      : `Allowed ${decided.email} and enrolled the ${decided.enrolled} key${
        decided.enrolled === 1 ? "" : "s"
      } it was waiting with.`,
    { json: options.json },
  );
};

export const allowEmail = decideEmail(true);
export const rejectEmail = decideEmail(false);

export async function moveRoot(
  options: IndexOptions,
  file: string,
  { render: out = render, ...access }: IndexDeps = {},
): Promise<void> {
  const chains = decodeDelegationChains(await Deno.readTextFile(file));
  if (chains.length !== 1 || chains[0].length !== 1) {
    throw new ValidationError(
      `${file} does not hold one root-move delegation; cf delegation issue --index-root writes one.`,
    );
  }
  const signer = await loadIdentity(requireIdentityPath(options));
  const result = await moveMembershipRoot({
    baseUrl: resolvePatternIndexUrl(options.patternIndexUrl),
    signer,
    rootDelegation: chains[0][0],
    ...access,
  });
  out(
    options.json
      ? result
      : `${result.handle} is now rooted at ${result.root}. Chains issued from the old root no longer work; issue new ones with cf delegation issue --index.`,
    { json: options.json },
  );
}

/** The options every subcommand shares. */
// deno-lint-ignore no-explicit-any
export const indexAccessOptions = (cmd: Command<any>) =>
  cmd
    .env("CF_IDENTITY=<path:string>", "Path to an identity keyfile.", {
      prefix: "CF_",
    })
    .option("-i,--identity <path:string>", "Path to an identity keyfile.")
    .env(
      "CF_PATTERN_INDEX_URL=<url:string>",
      "Base URL of the pattern index.",
      { prefix: "CF_" },
    )
    .option(
      "--pattern-index-url <url:string>",
      "Base URL of the pattern index; the deployment's by default.",
    )
    .option("--json", "Print the result as JSON.");

export const index = new Command()
  .name("index")
  .description(
    "Join the pattern index, where patterns are kept, shared and found.",
  )
  .default("help")
  /* index join */
  .command(
    "join",
    indexAccessOptions(
      new Command()
        .description(
          "Join the pattern index with an invite link. Makes a key for the " +
            "index alone as your membership's root, redeems the invite with " +
            "it, and lets your cf identity act for you. With --chain, joins " +
            "this machine to a membership rooted on another one instead.",
        )
        .arguments("[link:string]")
        .option(
          "--chain <path:string>",
          "A chain file your root issued to this identity " +
            "(cf delegation issue --index on the machine holding the root), " +
            "or - to read it from stdin.",
        )
        .example(
          cliText("pbpaste | cf index join -i ~/.cf/me.key"),
          "Join with the invite link on the clipboard, keeping it out of shell history.",
        )
        .example(
          cliText("cf index join --chain laptop-index.json -i ./laptop.key"),
          "Join this machine to a membership rooted elsewhere.",
        )
        .action(join),
    ),
  )
  /* index admit */
  .command(
    "admit",
    indexAccessOptions(
      new Command()
        .description(
          "Admit a key as a new member, without an invite. Admins and " +
            "admitters only; an invite is the usual way in.",
        )
        .arguments("<did:string>")
        .type("admit-role", new EnumType(PATTERN_INDEX_ADMIT_ROLES))
        .option(
          "--role <role:admit-role>",
          "user (the default), or admitter, which only an admin may make: " +
            "a member the index lets only admit users, remove the members " +
            "it admitted, ask whoami and move its root, for a service that " +
            "admits people.",
        ),
    ).action(admit),
  )
  /* index email-queue */
  .command(
    "email-queue",
    indexAccessOptions(
      new Command()
        .description(
          "List the addresses waiting to enroll: people who signed in on the " +
            "enroll page with an address outside the always-allowed domain. " +
            "With --status, list those allowed or rejected instead. Admins only.",
        )
        .type("email-status", new EnumType(["pending", "allowed", "rejected"]))
        .option(
          "--status <status:email-status>",
          "pending (the default), allowed or rejected.",
        ),
    ).action(emailQueue),
  )
  /* index allow-email */
  .command(
    "allow-email",
    indexAccessOptions(
      new Command()
        .description(
          "Allow an address to enroll, whether or not it has asked yet. The " +
            "keys it was waiting with join at once, so the person has nothing " +
            "more to do. Admins only.",
        )
        .arguments("<address:string>"),
    ).action(allowEmail),
  )
  /* index reject-email */
  .command(
    "reject-email",
    indexAccessOptions(
      new Command()
        .description(
          "Reject an address: signing in with it no longer enrolls a key. A " +
            "member it already has keeps its keys. Admins only.",
        )
        .arguments("<address:string>"),
    ).action(rejectEmail),
  )
  /* index move-root */
  .command(
    "move-root",
    indexAccessOptions(
      new Command()
        .description(
          "Make your identity your membership's root, presenting the " +
            "single-use delegation the current root issued with " +
            "cf delegation issue --index-root --to <this identity's DID>.",
        )
        .arguments("<file:string>"),
    ).action(moveRoot),
  )
  /* index whoami */
  .command(
    "whoami",
    indexAccessOptions(
      new Command()
        .description("Who the pattern index sees your cf identity as."),
    ).action(whoami),
  )
  /* index sharing */
  .command(
    "sharing",
    indexAccessOptions(
      new Command()
        .description(
          "Show or change your give-to-get setting, the same one your " +
            "loom's settings change. On (the default), your patterns are " +
            "shared anonymously once you have used them in your loom " +
            "for a day with no newer version and they pass the privacy " +
            "check, and you see what others share; off, nothing of yours " +
            "is shared on its own (what you shared with cf pattern share " +
            "stays shared until cf pattern unshare), and search and " +
            "listings show you only patterns " +
            "published under a name (one opened by its id still works). " +
            "--self-built says whether that covers the patterns you build " +
            "yourself in cf and Claude Code.",
        )
        .type("on-off", new EnumType(["on", "off"]))
        .arguments("[state:on-off]")
        .option(
          "--self-built <state:on-off>",
          "on or off: whether patterns you build yourself are shared too.",
        )
        .example(cliText("cf index sharing"), "Show the setting.")
        .example(
          cliText("cf index sharing on --self-built off"),
          "Share and see others' patterns, keeping what you build private.",
        ),
    ).action(sharing),
  );
