/** Reads a browser test device, checking the structured clone before crossing Playwright. */

export function readBrowserDevice() {
  return new Promise<
    { principal: string; deviceSeed: string; chain: string[] }
  >((resolve, reject) => {
    const open = indexedDB.open("cf.row");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result;
      const read = db.transaction("records").objectStore("records").get(
        "cf.row.device.v1",
      );
      db.close();
      read.onerror = () => reject(read.error);
      read.onsuccess = () => {
        const device = read.result;
        if (
          !(device?.deviceSeed instanceof Uint8Array) ||
          !(device.chain?.[0] instanceof Uint8Array)
        ) return reject(new Error("Missing binary device"));
        resolve({
          principal: device.principal,
          deviceSeed: device.deviceSeed.toHex(),
          chain: device.chain.map((bytes: Uint8Array) => bytes.toBase64()),
        });
      };
    };
  });
}
