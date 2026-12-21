/** Private JSON lines on inherited pipes. No file, environment or network grants. */
import { Channel } from "./src/channel.ts";

const limit = 32 * 1024 * 1024;
const encoder = new TextEncoder();
const channel = new Channel((frame) => {
  const bytes = encoder.encode(JSON.stringify(frame) + "\n");
  if (bytes.length > limit) throw new Error("Frame too large");
  for (let offset = 0; offset < bytes.length;) {
    offset += Deno.stdout.writeSync(bytes.subarray(offset));
  }
});

try {
  let tail = "";
  for await (
    const chunk of Deno.stdin.readable.pipeThrough(
      new TextDecoderStream("utf-8", { fatal: true }),
    )
  ) {
    const lines = (tail + chunk).split("\n");
    tail = lines.pop()!;
    if (tail.length > limit) throw new Error("Frame too large");
    for (const line of lines) {
      if (line.length > limit || encoder.encode(line).length > limit) {
        throw new Error("Frame too large");
      }
      channel.receive(JSON.parse(line));
    }
  }
  if (tail) throw new Error("Incomplete frame");
} catch {
  console.error("The browsing channel refused a frame.");
  Deno.exitCode = 1;
} finally {
  channel.close();
}
