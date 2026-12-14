/** Binds a batch prompt to the deployment and delegation its operator named. */

import { join, resolve } from "@std/path";

import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import { utf8Compare } from "@commonfabric/text/utf8";

import {
  decodeDelegation,
  parseDid,
  SigningKey,
} from "../../../row-client/src/identity/mod.ts";
import { connectRowAdapter } from "./mod.ts";
import { modelTools } from "./model-tools.ts";

/** Resolves a server address to a directory entry, allowing HTTP only on loopback. */
export function rowTarget(input: string) {
  const scheme = /^(https?|cf):\/\//i.exec(input)?.[1].toLowerCase();
  const canonical = scheme ? input.replace(/^[^:]+:/, "cf:") : "cf://" + input;
  let address;
  try {
    address = parseAddressStrict(canonical);
  } catch (cause) {
    throw new Error("Invalid row address in --fabric-space", { cause });
  }
  const { authority: { host, port }, space, entity, tokens } = address;
  if (!space || !entity || tokens.length) {
    throw new Error(
      "--fabric-space must end in a row instance, bound name, ~root or ~space",
    );
  }
  const local = ["127.0.0.1", "[::1]", "localhost"].includes(host);
  if (scheme === "http" && !local) {
    throw new Error("A row server requires HTTPS outside loopback");
  }
  const protocol = scheme === "http" || (local && port && scheme !== "https")
    ? "http"
    : "https";
  const authority = host + (port ? ":" + port : "");
  const base = protocol + "://" + authority;
  if (new URL(base).host !== authority) {
    throw new Error("Invalid row server authority in --fabric-space");
  }
  return {
    base,
    directory: {
      space,
      entity: canonical.slice(canonical.lastIndexOf("/") + 1),
    },
  };
}

/** Converts the two user clause forms to the canonical IDENT-17 DID set. */
function readBound(raw?: string) {
  const invalid = () =>
    new Error(
      "--max-confidentiality for a row session must be a JSON array of user DIDs or user atoms",
    );
  let clauses: unknown;
  try {
    clauses = raw === undefined ? [] : JSON.parse(raw);
  } catch {
    throw invalid();
  }
  if (!Array.isArray(clauses)) throw invalid();
  const subjects = new Set<string>();
  for (const clause of clauses) {
    const subject =
      isObjectNotArray(clause) && Object.keys(clause).length === 2 &&
        clause.type === CFC_ATOM_TYPE.User
        ? clause.subject
        : clause;
    if (typeof subject !== "string" || !parseDid(subject)) throw invalid();
    subjects.add(subject);
  }
  return [...subjects].sort(utf8Compare);
}

/** Returns no binding for a space name or legacy DID. Invalid row targets fail here. */
export function resolveRowRun(
  args: {
    "fabric-space"?: string;
    "fabric-api-url"?: string;
    "fabric-identity"?: string;
    "fabric-deployment"?: string;
    "fabric-delegation": readonly string[];
    "allow-tool": readonly string[];
    "max-confidentiality"?: string;
  },
  env: Readonly<Record<string, string | undefined>>,
  cwd: string,
) {
  const space = (args["fabric-space"] ?? env.CF_HARNESS_FABRIC_SPACE)?.trim();
  const links = args["fabric-delegation"];
  if (!space || !/^(?:cf:|https?:\/\/|[^/]+\/did:peer:)/i.test(space)) {
    if (args["fabric-deployment"] !== undefined || links.length) {
      throw new Error(
        "--fabric-deployment and --fabric-delegation require a row address in --fabric-space",
      );
    }
    return;
  }
  if (
    args["fabric-api-url"] !== undefined ||
    env.CF_HARNESS_FABRIC_API_URL?.trim()
  ) {
    throw new Error(
      "--fabric-api-url conflicts with a row address in --fabric-space",
    );
  }
  const deployment =
    (args["fabric-deployment"] ?? env.CF_HARNESS_FABRIC_DEPLOYMENT)?.trim();
  if (!deployment || !parseDid(deployment)) {
    throw new Error(
      "A row session requires --fabric-deployment with the deployment DID",
    );
  }
  const identity = (args["fabric-identity"] ?? env.CF_HARNESS_FABRIC_IDENTITY)
    ?.trim();
  if (!identity) throw new Error("A row session requires --fabric-identity");
  const files = links.length ? links : [env.CF_HARNESS_FABRIC_DELEGATION ?? ""];
  if (files.some((file) => !file.trim())) {
    throw new Error(
      "A row session requires --fabric-delegation with an acts-for chain",
    );
  }
  return {
    ...rowTarget(space),
    deployment,
    identity: resolve(cwd, identity),
    delegations: files.map((file) => resolve(cwd, file.trim())),
    readBound: readBound(args["max-confidentiality"]),
    allowed: args["allow-tool"],
  };
}

/** Host-owned configuration. Only the described interface reaches the model. */
export type RowRun = NonNullable<ReturnType<typeof resolveRowRun>>;

/** Opens a dedicated session from the binary files written by `cf-row`. */
export async function openRowRun(run: RowRun, home: string) {
  const seed = await Deno.readFile(run.identity);
  if (seed.length !== 32) {
    throw new Error(
      "--fabric-identity requires the 32-byte ML-DSA-65 seed from cf-row keygen. PKCS#8 keys cannot open a row session.",
    );
  }
  const delegationChain = await Promise.all(
    run.delegations.map(async (path) =>
      decodeDelegation(await Deno.readFile(path))
    ),
  );
  const ceiling = run.readBound;
  const client = await connectRowAdapter(
    run.base,
    {
      key: new SigningKey(seed),
      delegationChain,
      directory: run.directory,
      proposalDirectory: join(home, "row-proposals"),
      readBound: ceiling,
    },
    run.deployment,
    {
      ceiling,
      label: () => ({ confidentiality: ceiling }),
    },
  );
  try {
    return modelTools(client, run.allowed, run.deployment, ceiling);
  } catch (error) {
    await client.close();
    throw error;
  }
}
