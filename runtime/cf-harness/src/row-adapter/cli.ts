/** Runs a trusted batch of model tool calls on one delegated row session. */

import { parseAddressStrict } from "@commonfabric/row-client/address";
import type { LockMode } from "@commonfabric/row-client/protocol";

import { loadAgent } from "./delegation.ts";
import { connectRowAdapter } from "./mod.ts";

/** Run configuration is supplied by the host, outside the model's arguments. */
interface Run {
  address: string;
  server: string;
  seedFile: string;
  chain: string[];
  readBound: string[];
  proposalDirectory: string;
  timeoutMs?: number;
  rootViewId?: number;
  operations: Operation[];
}

/** Stable response coordinates accompany every operation that can commit. */
type Operation =
  | { kind: "discover" | "turn" }
  | { kind: "follow" | "read"; name: string; args?: unknown }
  | {
    kind: "call" | "outcome";
    name: string;
    args: unknown;
    target?: string;
    responseId: string;
    ordinal: number;
  }
  | {
    kind: "save";
    entry: string;
    modules: Record<string, string>;
    lock?: string;
    lockMode: LockMode;
    revision: string;
    responseId: string;
    ordinal: number;
  };

/** Prints one result per line. A following read runs until the session ends. */
export async function runRowHarness(path: string) {
  const run: Run = JSON.parse(await Deno.readTextFile(path));
  const { space, entity, authority, tokens } = parseAddressStrict(run.address);
  if (
    !space || !entity || tokens.length || !Array.isArray(run.readBound) ||
    !Array.isArray(run.chain) || !run.chain.length || !run.proposalDirectory
  ) {
    throw new Error(
      "Expected a delegated row target, review directory and read bound",
    );
  }
  const host = authority.host;
  const protocol =
    ["localhost", "127.0.0.1", "[::1]"].includes(host) && authority.port
      ? "http"
      : "https";
  const base = protocol + "://" + host +
    (authority.port ? ":" + authority.port : "");
  const agent = await loadAgent(run.seedFile, run.chain);
  // The host conservatively labels the whole output at the stated ceiling.
  const client = await connectRowAdapter(
    base,
    {
      ...agent,
      directory: {
        space,
        entity: run.address.split("/").at(-1)!,
        rootViewId: run.rootViewId,
      },
      readBound: run.readBound,
      proposalDirectory: run.proposalDirectory,
      timeoutMs: run.timeoutMs,
    },
    run.server,
    {
      ceiling: run.readBound,
      label: () => ({ confidentiality: run.readBound }),
    },
  );
  const print = (value: unknown) =>
    console.log(
      JSON.stringify(value, (_, v) =>
        typeof v === "bigint"
          ? String(v)
          : v instanceof Uint8Array
          ? [...v]
          : v),
    );
  try {
    for (const op of run.operations) {
      switch (op.kind) {
        case "discover":
          print(client.discover());
          break;
        case "turn":
          client.beginTurn();
          break;
        case "read":
          print(await client.readTool(op.name, op.args));
          break;
        case "follow":
          for await (const value of client.followTool(op.name, op.args)) {
            print(value);
          }
          break;
        case "call": {
          const result = await client.callTool(
            op.name,
            op.args,
            op.responseId,
            op.ordinal,
          );
          print(
            result.status === "ProposalRequired"
              ? { ...result, directory: client.proposalDirectory }
              : result,
          );
          break;
        }
        case "outcome":
          print(
            await client.outcome(op.name, op.responseId, op.ordinal, op.target),
          );
          break;
        case "save": {
          const encoder = new TextEncoder();
          const modules = new Map(
            Object.entries(op.modules).map((
              [name, text],
            ) => [name, encoder.encode(text)]),
          );
          print(
            await client.save(
              {
                entry: op.entry,
                modules,
                lock: op.lock === undefined
                  ? undefined
                  : encoder.encode(op.lock),
              },
              op.revision === "first"
                ? { kind: "first" }
                : { kind: "expectedRevision", revision: BigInt(op.revision) },
              op.responseId,
              op.ordinal,
              op.lockMode,
            ),
          );
          break;
        }
        default:
          throw new Error("Unknown row operation");
      }
    }
  } finally {
    await client.close();
  }
}
