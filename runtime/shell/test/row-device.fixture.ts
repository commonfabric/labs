/** Reads a browser test device, checking the structured clone before crossing Playwright. */

/** What the page has stored, with bytes as text and without a held key. */
interface BrowserDevice {
  principal: string;

  /** The version of the page's database, which an older build must open. */
  version: number;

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
      const { version } = db;
      const store = db.transaction("records").objectStore("records");
      const [seed, read] = ["cf.row.device.v1", "cf.row.device.v2"].map(
        (key) => store.get(key),
      );
      db.close();
      read.onerror = () => reject(read.error);
      read.onsuccess = () => {
        // A device with a held key leaves an expired one for an older build.
        const { held: moved } = seed.result ?? {};
        if (!!moved !== !!read.result || seed.result?.deviceKey) {
          return reject(new Error("An older build would read this device"));
        }
        const device = moved ? read.result : seed.result;
        const key = device?.deviceKey;
        const held = key?.privateKey instanceof CryptoKey &&
          !key.privateKey.extractable && key.publicKey instanceof Uint8Array;
        if (
          !(held || device?.deviceSeed instanceof Uint8Array) ||
          !(device.chain?.[0] instanceof Uint8Array)
        ) return reject(new Error("Missing binary device"));
        resolve({
          principal: device.principal,
          version,
          ...(held && { publicKey: key.publicKey.toHex() }),
          ...(device.deviceSeed && { deviceSeed: device.deviceSeed.toHex() }),
          chain: device.chain.map((bytes: Uint8Array) => bytes.toBase64()),
        });
      };
    };
  });
}
