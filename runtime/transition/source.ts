import { isFabricPlainObject } from "@commonfabric/data-model";
import {
  isReadableStoredCfcEnvelope,
  storedCfcEnvelopeEntries,
} from "@commonfabric/memory/v2/cfc-stored-envelope";
import {
  decodedLinkOf,
  type EntityDocument,
  hashEntityValue,
  reconstructDocument,
  type SpaceDb,
  visibleEntityRowsByScope,
} from "@commonfabric/state-inspector";

export type CarryKind = "topic" | "chatMessage";

export interface CarryMap {
  kind: CarryKind;
  identity: string;
  symbol: string;
  argumentSchema: string;
}

export interface SourceSpace {
  space: string;
  maps: CarryMap[];
}

export type Candidate = {
  kind: CarryKind;
  source: string;
  fingerprint: string;
  args: Record<string, string>;
  omittedFields: string[];
};

export interface Omission {
  source: string;
  scope: string;
  reason: string;
}

const fields = { topic: ["title", "body"], chatMessage: ["body"] } as const;

/** A public carry map needs a declared public label at every field it copies. */
function explicitlyPublic(
  doc: EntityDocument,
  keys: readonly string[],
): boolean {
  if (!isReadableStoredCfcEnvelope(doc.cfc)) return false;
  const covered = new Set<string>();
  let root = false;
  for (const entry of storedCfcEnvelopeEntries(doc.cfc)) {
    // A reference or any other label member is outside this carry class.
    if (Object.keys(entry.label).length) return false;
    if (entry.origin !== "declared" || entry.observes !== undefined) continue;
    if (entry.path.length === 0) root = true;
    else if (entry.path.length === 1) covered.add(String(entry.path[0]));
  }
  return root || keys.every((key) => covered.has(key));
}

function project(
  arg: EntityDocument,
  map: CarryMap,
  source: string,
): Candidate | string {
  if (!explicitlyPublic(arg, fields[map.kind])) {
    return "unmapped or missing source label";
  }
  const value = arg.value;
  if (!isFabricPlainObject(value)) {
    return "source is not a plain argument record";
  }
  const digest = hashEntityValue(value);
  if ("error" in digest) return "canonical source fingerprint failed";
  const { title, body } = value;
  if (typeof body !== "string") {
    return "body needs resolution or has an unsupported type";
  }
  let args: Record<string, string>;
  if (map.kind === "topic") {
    if (typeof title !== "string" || !title.trim()) {
      return "no usable topic title";
    }
    args = { title, body };
  } else {
    if (!body.trim()) return "no usable message body";
    if (value.replyTo || value.parent || value.threadRoot) {
      return "unmapped parent reference";
    }
    args = { text: body };
  }
  return {
    source,
    kind: map.kind,
    fingerprint: digest.hash,
    args,
    omittedFields: Object.keys(value).filter((key) =>
      !fields[map.kind].some((copied) => copied === key)
    ).sort(),
  };
}

/** Enumerate the offline copy at its current main head, using the store's reader. */
export function readCarrySource(db: SpaceDb, config: SourceSpace) {
  const candidates: Candidate[] = [];
  const omissions: Omission[] = [];
  for (const [scope, rows] of visibleEntityRowsByScope(db)) {
    for (const { id } of rows) {
      const omit = (reason: string) =>
        omissions.push({ source: id, scope, reason });
      if (scope !== "space") {
        omit("personal or session state");
        continue;
      }
      try {
        const doc = reconstructDocument(db, { id, scope });
        const identity = doc?.patternIdentity;
        if (!doc || !isFabricPlainObject(identity)) {
          omit("outside authored piece inputs");
          continue;
        }
        const matching = config.maps.filter((m) =>
          m.identity === identity.identity && m.symbol === identity.symbol
        );
        if (!matching.length) {
          omit("pattern outside carry list");
          continue;
        }
        const link = decodedLinkOf(doc.argument);
        if (
          !link?.id || link.space ||
          (link.scope && link.scope !== "space") || link.path?.length
        ) {
          omit("argument crosses a space, path or identity boundary");
          continue;
        }
        const schema = link.schema;
        const map =
          isFabricPlainObject(schema) && Object.keys(schema).length === 1
            ? matching.find((m) => m.argumentSchema === schema.$ref)
            : undefined;
        if (!map) {
          omit("source argument schema differs from carry map");
          continue;
        }
        if (!explicitlyPublic(doc, ["argument", "patternIdentity"])) {
          omit("piece membership is outside the public carry class");
          continue;
        }
        const arg = reconstructDocument(db, { id: link.id, scope });
        const projected = arg ? project(arg, map, id) : "missing argument";
        if (typeof projected === "string") omit(projected);
        else candidates.push(projected);
      } catch {
        omit("source document could not be decoded");
      }
    }
  }
  return { candidates, omissions };
}
