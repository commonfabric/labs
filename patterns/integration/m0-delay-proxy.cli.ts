/** Run the M0 TCP relay until its supervisor closes stdin. */
import { startDelayProxy } from "./m0-delay-proxy.ts";

const [upstream, roundTrip] = Deno.args;
if (!upstream || !roundTrip) {
  throw new Error("Expected an upstream URL and RTT");
}
const url = new URL(upstream);
if (url.hostname !== "127.0.0.1" || url.protocol !== "http:") {
  throw new Error("The diagnostic relay requires a loopback HTTP endpoint");
}
const proxy = await startDelayProxy(url, Number(roundTrip));
try {
  console.log(proxy.url.href);
  const input = new Uint8Array(1024);
  while (await Deno.stdin.read(input) !== null) {
    // The supervisor owns the relay for the lifetime of the pipe.
  }
} finally {
  await proxy.close();
}
