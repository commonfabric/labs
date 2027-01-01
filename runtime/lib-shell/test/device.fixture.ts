/** Inspects a test device in the non-browser structured clone store. */

import { binaryRecords, recordBytes } from "@commonfabric/client/host";
import {
  type Bytes,
  decodeControl,
  encodeControl,
  type Open,
  type Welcome,
} from "@commonfabric/client/protocol";
import { isPlainObject } from "@commonfabric/js-values/types";

import {
  attachSession,
  sessionAnchor,
} from "../../client/src/trusted/interaction.ts";
import { decodeDelegation, DeviceKey } from "../../client/src/identity/mod.ts";

/** Where a page stores a device with a seed, and one with a held key. */
export const deviceKeys = ["cf.row.device.v1", "cf.row.device.v2"] as const;

/**
 * Returns the persisted fields after checking that they hold no seed, and that
 * an older build finds an expired link in their place.
 */
export async function savedDevice(storage: object) {
  const [older, data] = await binaryRecords(storage).readAll(deviceKeys);
  if (
    !isPlainObject(older) || older.held !== true ||
    !Array.isArray(older.chain) || !recordBytes(older.chain[0]) ||
    decodeDelegation(older.chain[0]).expires !== 1n || !isPlainObject(data) ||
    "deviceSeed" in data ||
    typeof data.principal !== "string" || !Array.isArray(data.chain) ||
    data.chain.length !== 1 || !recordBytes(data.chain[0])
  ) throw new Error("Invalid device");
  return {
    principal: data.principal,
    deviceKey: DeviceKey.restore(data.deviceKey).record,
    chain: [data.chain[0]],
  };
}

/** Attaches the deployment's interaction limits to a device welcome. */
export function boundWelcome(
  welcome: Welcome,
  identity: string,
  nonce: Bytes,
  open: Open,
) {
  const bound = decodeControl(
    boundWelcomeBytes(
      { ...welcome, offers: ["base", "d52-compact"] },
      identity,
      nonce,
      open,
    ),
  );
  if (bound.kind !== "welcome") throw new Error("Expected welcome");
  return bound;
}

/**
 * Returns the bytes of `welcome` with the deployment's interaction limits
 * attached for the session it names, as a server sends them.
 */
export function boundWelcomeBytes(
  welcome: Welcome,
  identity: string,
  nonce: Bytes,
  open: Pick<Open, "clientNonce" | "signingKey">,
) {
  return attachSession(
    encodeControl(welcome),
    {
      sessionSlot: welcome.session ?? 0,
      sessionAnchor: sessionAnchor(
        identity,
        nonce,
        open.clientNonce,
        open.signingKey,
      ),
      welcome: {
        microMacKey: new Uint8Array(32),
        sealAgeMs: 500,
        maxUnsealedFrames: 32,
        maxUnsealedBytes: 65536,
        sealDeadlineMs: 1000,
        renderValidityMs: 60000n,
      },
    },
  );
}

/** An IndexedDB factory for `binaryRecords`, over the entries of `data`. */
export function recordStore(data: Map<string, unknown>) {
  const store = {
    get(key: string) {
      const request: { result: unknown; onsuccess?: () => void } = {
        result: structuredClone(data.get(key)),
      };
      queueMicrotask(() => request.onsuccess?.());
      return request;
    },
    put: (value: unknown, key: string) => data.set(key, structuredClone(value)),
    delete: (key: string) => data.delete(key),
  };
  return {
    open() {
      const open: { result: object; onsuccess?: () => void } = {
        result: {
          transaction() {
            const tx: { objectStore(): typeof store; oncomplete?: () => void } =
              { objectStore: () => store };
            queueMicrotask(() => queueMicrotask(() => tx.oncomplete?.()));
            return tx;
          },
          close() {},
        },
      };
      queueMicrotask(() => open.onsuccess?.());
      return open;
    },
  };
}
