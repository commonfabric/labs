/** Inspects a test device in the non-browser structured clone store. */

import { binaryRecords, recordBytes } from "@commonfabric/row-client/host";
import { isPlainObject } from "@commonfabric/js-values/types";

/** Returns the persisted byte fields after checking their representation. */
export async function savedDevice(storage: object) {
  const data = await binaryRecords(storage).read("cf.row.device.v1");
  if (
    !isPlainObject(data) || !recordBytes(data.deviceSeed) ||
    typeof data.principal !== "string" || !Array.isArray(data.chain) ||
    data.chain.length !== 1 || !recordBytes(data.chain[0])
  ) throw new Error("Invalid device");
  return {
    principal: data.principal,
    deviceSeed: data.deviceSeed,
    chain: [data.chain[0]],
  };
}
