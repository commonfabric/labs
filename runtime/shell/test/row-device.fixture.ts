/** Reads a browser test device, checking the structured clone before crossing Playwright. */

/** What the page has stored, with bytes as text and without a held key. */
interface BrowserDevice {
  principal: string;

  /** The hex of the public key, where the browser holds the private one. */
  publicKey?: string;

  /** The hex of the seed, where the page stores one. */
  deviceSeed?: string;

  chain: string[];
}

export function readBrowserDevice() {
  return new Promise<BrowserDevice>((resolve, reject) => {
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
        const key = device?.deviceKey;
        const held = key?.privateKey instanceof CryptoKey &&
          !key.privateKey.extractable && key.publicKey instanceof Uint8Array;
        if (
          !(held || device?.deviceSeed instanceof Uint8Array) ||
          !(device.chain?.[0] instanceof Uint8Array)
        ) return reject(new Error("Missing binary device"));
        resolve({
          principal: device.principal,
          ...(held && { publicKey: key.publicKey.toHex() }),
          ...(device.deviceSeed && { deviceSeed: device.deviceSeed.toHex() }),
          chain: device.chain.map((bytes: Uint8Array) => bytes.toBase64()),
        });
      };
    };
  });
}
