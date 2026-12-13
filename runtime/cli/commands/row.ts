/** The compiled-row command group. Each invocation owns its socket. */

import { Command } from "@cliffy/command";

import type { SigningKey } from "../../row-client/src/identity/mod.ts";
import { deployment, type RowAddress, rowAddress } from "../lib/row/address.ts";
import {
  type CliRowSession,
  openCliRowSession,
  readKey,
} from "../lib/row/client.ts";
import { exitCode, rowJson } from "../lib/row/exit-codes.ts";
import { EventJournal, type JournalEntry } from "../lib/row/journal.ts";
import {
  deliver,
  describeInstance,
  parseBundle,
  prepareCall,
  read,
  resolve,
  save,
  source,
} from "../lib/row/operations.ts";
import { absPath } from "../lib/utils.ts";

/** Options inherited by all row commands. */
interface Options {
  /** Raw or hex ML-DSA-65 seed file. */
  identity?: string;

  /** Transport origin matching the address. */
  apiUrl?: string;

  /** Per-user event state. */
  journalDir?: string;

  /** Compact output for programs. */
  json?: boolean;
}

/** Outputs a single document, including for nonzero outcome statuses. */
function print(
  options: Options,
  result: { status: number; body: unknown },
  address?: RowAddress,
) {
  console.log(
    typeof result.body === "string" && !options.json
      ? result.body
      : rowJson(result.body, address, !options.json),
  );
  Deno.exitCode = result.status;
}

function journal(options: Options) {
  return new EventJournal(options.journalDir && absPath(options.journalDir));
}

/** Binds discovery to the address before authenticating. */
async function run(
  options: Options,
  input: string,
  operation: (
    session: CliRowSession,
    address: RowAddress,
    key: SigningKey,
  ) => Promise<{ status: number; body: unknown }>,
  retry?: JournalEntry,
) {
  const address = rowAddress(input);
  const origin = deployment(address, options.apiUrl);
  const key = await readKey(options.identity);
  if (retry && (retry.principal !== key.did || retry.origin !== origin)) {
    throw new Error(
      "The journal entry belongs to a different principal or origin",
    );
  }
  let session;
  try {
    session = await openCliRowSession(origin, key, retry?.server);
  } catch (error) {
    if (!retry) throw error;
    const kind = "unsettled";
    return print(options, {
      status: exitCode({ kind }),
      body: {
        kind,
        address: retry.target,
        journalId: retry.clientEventIdHex,
        message:
          "Cannot reconnect to the original server. The call remains pending.",
      },
    });
  }
  try {
    print(options, await operation(session, address, key), address);
  } finally {
    await session.close();
  }
}

/** Authenticated, plan-free commands for a compiled-row server. */
export const row = new Command()
  .name("row")
  .description("Resolve, read and invoke compiled rows.")
  .default("help")
  .globalOption(
    "-i, --identity <file:string>",
    "ML-DSA-65 seed file (CF_ROW_IDENTITY).",
  )
  .globalOption(
    "-a, --api-url <origin:string>",
    "Matching server origin (defaults to HTTPS).",
  )
  .globalOption(
    "--journal-dir <directory:string>",
    "Directory for pending calls.",
  )
  .globalOption("--json", "Print compact JSON.")
  .command(
    "resolve <address:string>",
    "Resolve an address without creating anything.",
  )
  .action((options, input) =>
    run(options, input, async (session, address) => {
      const result = await resolve(session, address);
      if (!options.json && result.body.kind === "found") {
        return { status: 0, body: result.body.canonical };
      }
      return result;
    })
  )
  .command(
    "describe <address:string>",
    "Show the instance's exports, types and callability.",
  )
  .action((options, input) =>
    run(options, input, async (session, address) => {
      if (address.tokens.length) {
        throw new TypeError("Expected an instance address");
      }
      const { address: canonical, description } = await describeInstance(
        session,
        address,
      );
      return { status: 0, body: { address: canonical, ...description } };
    })
  )
  .command(
    "read <address:string> [parameters:string]",
    "Read one window from a view or query, with optional JSON parameters.",
  )
  .option("--limit <count:integer>", "Maximum rows to return (default 50).")
  .option("--fields <names:string>", "Comma-separated export field names.")
  .action((options, input, parameters) =>
    run(options, input, async (session, address) => ({
      status: 0,
      body: await read(
        session,
        address,
        JSON.parse(parameters ?? "{}"),
        options.limit,
        options.fields,
      ),
    }))
  )
  .command(
    "call [address:string] [arguments:string]",
    "Invoke a verb address with a JSON record or redeliver a pending call.",
  )
  .option("--retry <id:string>", "Replay an existing journal ID.")
  .action(async (options, input, args) => {
    const log = journal(options);
    if (options.retry !== undefined) {
      if (input !== undefined || args !== undefined) {
        throw new Error("--retry takes no new address or arguments");
      }
      const entry = await log.recoverJournalEntry(options.retry);
      return await run(
        { ...options, apiUrl: options.apiUrl ?? entry.origin },
        entry.target,
        (session, _address, key) => deliver(session, key, log, entry),
        entry,
      );
    }
    if (!input) throw new Error("Expected a verb address or --retry");
    await run(options, input, async (session, address, key) => {
      const entry = await prepareCall(
        session,
        address,
        JSON.parse(args ?? "{}"),
        log,
      );
      return await deliver(session, key, log, entry);
    });
  })
  .command(
    "save <address:string> <bundle:string>",
    "Submit a JSON source bundle to a space.",
  )
  .option("--check", "Compile and report diagnostics without installing.")
  .action((options, input, bundle) =>
    run(options, input, async (session, address) => {
      const value = parseBundle(
        JSON.parse(await Deno.readTextFile(absPath(bundle))),
      );
      return await save(session, address, value, options.check);
    })
  )
  .command(
    "source <address:string> [hash:string]",
    "Fetch the source of an instance or a plan in a space.",
  )
  .action((options, input, hash) =>
    run(options, input, (session, address) => source(session, address, hash))
  )
  .command("journal", "List pending calls without their arguments.")
  .action(async (options) => {
    const entries = await journal(options).listPendingJournalEntries();
    print(options, {
      status: 0,
      body: entries.map((
        { clientEventIdHex, target, createdAtMs, principal, origin },
      ) => ({
        journalId: clientEventIdHex,
        target,
        createdAtMs,
        principal,
        origin,
      })),
    });
  });
