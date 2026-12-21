/** Private JSON lines on inherited pipes. No file, environment or network grants. */
import { Channel } from "./src/channel.ts";

/** Bound each frame including the newline. Decode only complete UTF-8 frames. */
export async function serve(
  input: ReadableStream<Uint8Array>,
  write: (bytes: Uint8Array) => number,
  limit = 32 * 1024 * 1024,
) {
  const reader = input.getReader();
  const encoder = new TextEncoder();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let failed = false;
  const channel = new Channel((frame) => {
    if (failed) return;
    try {
      const bytes = encoder.encode(JSON.stringify(frame) + "\n");
      if (bytes.length > limit) throw new Error("Frame too large");
      for (let offset = 0; offset < bytes.length;) {
        const count = write(bytes.subarray(offset));
        if (count <= 0) throw new Error("Disconnected");
        offset += count;
      }
    } catch {
      // Replies can settle asynchronously while the next read is blocked.
      failed = true;
      channel.close();
      reader.cancel().catch(() => {});
    }
  });

  let size = 0;
  let buffer = new Uint8Array(Math.min(8192, limit));
  try {
    while (!failed) {
      const { done, value } = await reader.read();
      if (done) break;
      for (let offset = 0; offset < value.length && !failed;) {
        const end = value.indexOf(10, offset);
        const part = value.subarray(offset, end < 0 ? value.length : end);
        const next = size + part.length;
        if (next >= limit) throw new Error("Frame too large");
        if (next > buffer.length) {
          const grown = new Uint8Array(
            Math.min(limit, Math.max(buffer.length * 2, next)),
          );
          grown.set(buffer);
          buffer = grown;
        }
        buffer.set(part, size);
        size = next;
        if (end < 0) break;
        channel.receive(JSON.parse(decoder.decode(buffer.subarray(0, size))));
        size = 0;
        offset = end + 1;
      }
    }
    if (failed || size) throw new Error("Incomplete frame");
  } finally {
    failed = true;
    channel.close();
    reader.releaseLock();
  }
}

if (import.meta.main) {
  try {
    await serve(Deno.stdin.readable, (bytes) => Deno.stdout.writeSync(bytes));
  } catch {
    console.error("The browsing channel refused a frame.");
    Deno.exitCode = 1;
  }
}
