/** Completion reads the local journal or the named instance's interface. */

import { formatAddress } from "@commonfabric/row-client/address";

import type { CompletionLine } from "../completion/line.ts";
import { absPath } from "../utils.ts";
import { deployment, rowAddress } from "./address.ts";
import { openCliRowSession, readKey } from "./client.ts";
import { EventJournal } from "./journal.ts";
import { describeInstance } from "./operations.ts";

/** Local completions use public target metadata only. */
export async function pendingValues(line: CompletionLine, retry: boolean) {
  const directory = line.options.get("journal-dir");
  const entries = await new EventJournal(directory && absPath(directory))
    .listPendingJournalEntries();
  if (retry) {
    return entries.map((e) => ({
      value: e.clientEventIdHex,
      description: e.target,
    }));
  }
  const addresses = new Set(entries.map((e) => {
    const address = rowAddress(e.target);
    if (line.path[1] === "call") return e.target;
    return formatAddress({
      ...address,
      entity: line.path[1] === "save" ? null : address.entity,
      tokens: [],
    });
  }));
  return [...addresses].map((value) => ({ value }));
}

/** Offers field names, a parameter skeleton, or the current executable hash. */
export async function interfaceValues(line: CompletionLine) {
  if (!line.positionals[0]) return [];
  const address = rowAddress(line.positionals[0]);
  if (!address.entity) return [];
  const origin = deployment(address, line.options.get("api-url"));
  const session = await openCliRowSession(
    origin,
    await readKey(line.options.get("identity")),
  );
  try {
    const { description, view } = await describeInstance(session, address);
    if (line.path[1] === "source") return [{ value: description.planHash }];
    const entry = description.exports.find((e) =>
      (e.kind === "verb") === (line.path[1] === "call") &&
      (address.tokens.length ? e.name === address.tokens[0] : e.id === view)
    );
    if (!entry) return [];
    if (line.slot?.kind === "option-value") {
      if (entry.kind === "verb" || entry.rows.kind !== "record") return [];
      return entry.rows.fields.map((f) => ({ value: f.name }));
    }
    const fields = entry.kind !== "verb"
      ? entry.parameters
      : entry.event.kind === "record"
      ? entry.event.fields
      : [];
    return [{
      value: JSON.stringify(
        Object.fromEntries(fields.map((f) => [f.name, null])),
      ),
    }];
  } finally {
    await session.close();
  }
}
