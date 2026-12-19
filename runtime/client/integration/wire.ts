/** Captures loopback WebSockets below Chrome's compression layer. */

// deno-lint-ignore no-external-import -- Capture the raw browser stream before decoding.
import { Buffer } from "node:buffer";
// deno-lint-ignore no-external-import -- The test counts bytes on a loopback TCP proxy.
import { connect, createServer } from "node:net";

/** Returns the bytes already relayed on a navigation's live path. */
export type Wire = (live: string) => { inbound: Buffer; outbound: Buffer };

/** Relays browser connections and optionally removes the compression offer. */
export async function withProxy<T>(
  local: string,
  compression: boolean,
  visit: (resolver: string, wire: Wire) => Promise<T>,
) {
  const streams = new Map<string, { inbound: Buffer[]; outbound: Buffer[] }>();
  const proxy = createServer((browser) => {
    const shell = connect(Number(local.split(":")[1]), "127.0.0.1");
    browser.on("error", () => shell.destroy());
    shell.on("error", () => browser.destroy());
    browser.on("close", () => shell.destroy());
    let request = "";
    function headers(chunk: Buffer) {
      request += chunk.toString("latin1");
      if (!request.includes("\r\n\r\n")) return;
      browser.off("data", headers);
      if (/^GET \/(?:[^/ ]+\/[^/ ]+\/)?live\//.test(request)) {
        const inbound: Buffer[] = [];
        const outbound: Buffer[] = [];
        streams.set(request.split(" ")[1], { inbound, outbound });
        // Withhold the extension offer only on the baseline connection.
        if (!compression) {
          request = request.replace(/^Sec-WebSocket-Extensions:.*\r\n/im, "");
        }
        browser.on("data", (bytes: Buffer) => outbound.push(bytes));
        shell.on("data", (bytes: Buffer) => inbound.push(bytes));
      }
      shell.write(request, "latin1");
      browser.pipe(shell);
      shell.pipe(browser);
    }
    browser.on("data", headers);
  });
  await new Promise<void>((resolve) => proxy.listen(0, "127.0.0.1", resolve));
  try {
    const address = proxy.address();
    if (!address || typeof address === "string") {
      throw new Error("Missing proxy");
    }
    return await visit(
      "--host-resolver-rules=MAP demo.localhost 127.0.0.1:" + address.port,
      (live) => {
        const stream = streams.get(live);
        if (!stream) throw new Error("Missing live connection");
        return {
          inbound: Buffer.concat(stream.inbound),
          outbound: Buffer.concat(stream.outbound),
        };
      },
    );
  } finally {
    proxy.close();
  }
}
