/** Closed message vocabularies for isolated guests and embedding hosts. */

import { isPlainObject } from "@commonfabric/js-values/types";
import { parseAddressStrict } from "@commonfabric/client/address";

import type {
  DeviceIdentity,
  RecordStatement,
  RootPrompt,
} from "./device-identity.ts";

const refused = { kind: "refused" } as const;
const accepted = { kind: "accepted" } as const;

/** Requires exactly the named own properties of a structured clone. */
function exact(value: Record<string, unknown>, ...fields: string[]) {
  return Object.keys(value).length === fields.length &&
    fields.every((f) => Object.hasOwn(value, f));
}

/** Guest-readable projection or event binding selected by the pattern. */
export interface GuestBindings {
  /** Text already cleared for delivery to this guest. */
  fields: ReadonlyMap<string, { text: string; requires: readonly string[] }>;

  /** Verbs and the labels their destinations admit. */
  verbs: ReadonlyMap<string, {
    reviewed: boolean;
    requires: readonly string[];
    send(event: { integrity: "guest"; label: string[]; value: string }): void;
  }>;
}

/** Keeps cumulative labels across all reads from a single guest. */
export function guestChannel({ fields, verbs }: GuestBindings) {
  const label = new Set<string>();
  return (message: unknown) => {
    try {
      if (!isPlainObject(message)) return refused;
      if (
        message.kind === "read" && exact(message, "kind", "field") &&
        typeof message.field === "string"
      ) {
        const field = fields.get(message.field);
        if (!field || typeof field.text !== "string") return refused;
        for (const atom of field.requires) label.add(atom);
        return { kind: "field" as const, value: field.text };
      }
      if (
        message.kind === "event" && exact(message, "kind", "verb", "value") &&
        typeof message.verb === "string" && typeof message.value === "string"
      ) {
        const verb = verbs.get(message.verb);
        if (
          verb?.reviewed !== false ||
          [...label].some((atom) => !verb.requires.includes(atom))
        ) return refused;
        verb.send({
          integrity: "guest",
          label: [...label],
          value: message.value,
        });
        return accepted;
      }
    } catch {
      // A binding's diagnostics belong to its shell.
    }
    return refused;
  };
}

/** Capabilities held on the shell side of one authenticated host port. */
export interface HostBindings {
  /** Shell-owned navigation, preserving the embedding mode. */
  navigate(address: string): void;

  /** Linked device authorized to ask for a new delegation. */
  device: DeviceIdentity;

  /** Transient authenticator callback. */
  prompt: RootPrompt;

  /** Issuer's private recording destination. */
  record: RecordStatement;

  /** Grant duration in milliseconds, starting at issuance. */
  lifetimeMs: bigint;
}

/** Accepts canonical navigation and a single proof of an external signing key. */
export function hostChannel(origin: string, bindings: HostBindings) {
  if (new URL(origin).origin !== origin) {
    throw new Error("Invalid embedding origin");
  }
  const challenge = crypto.randomUUID();
  let used = false;
  return {
    challenge,
    async receive(message: unknown) {
      try {
        if (!isPlainObject(message)) return refused;
        if (
          message.kind === "navigate" && exact(message, "kind", "address") &&
          typeof message.address === "string"
        ) {
          parseAddressStrict(message.address);
          bindings.navigate(message.address);
          return accepted;
        }
        if (
          !used && message.kind === "delegate" &&
          exact(message, "kind", "space", "key", "signature") &&
          typeof message.space === "string" &&
          message.key instanceof Uint8Array &&
          message.signature instanceof Uint8Array
        ) {
          used = true;
          const statement = await bindings.device.delegate(
            {
              origin,
              challenge,
              space: message.space,
              key: message.key.slice(),
              signature: message.signature.slice(),
              lifetimeMs: bindings.lifetimeMs,
            },
            bindings.prompt,
            bindings.record,
          );
          return { kind: "delegation" as const, statement };
        }
      } catch {
        // Even an authenticator failure is indistinguishable from refusal.
      }
      return refused;
    },
  };
}
