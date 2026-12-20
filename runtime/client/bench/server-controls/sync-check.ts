/** Times stable-media flush requests on a file on the selected filesystem. */

import { join } from "@std/path";

import { report, sampleCount, summarize } from "./report.ts";

const F_FULLFSYNC = 51; // Darwin <sys/fcntl.h>
const O_RDWR = 2;
const PAGE_BYTES = 4096;

function darwinSync(path: string): Disposable & { sync(): void } {
  // fcntl is variadic. These parameters are its two fixed arguments.
  const libc = Deno.dlopen("/usr/lib/libSystem.B.dylib", {
    open: { parameters: ["buffer", "i32"], result: "i32" },
    fcntl: { parameters: ["i32", "i32"], result: "i32" },
    close: { parameters: ["i32"], result: "i32" },
  });
  const fd = libc.symbols.open(new TextEncoder().encode(path + "\0"), O_RDWR);
  if (fd < 0) {
    libc.close();
    throw new Error("Could not open the probe file for F_FULLFSYNC");
  }
  return {
    sync() {
      if (libc.symbols.fcntl(fd, F_FULLFSYNC) !== 0) {
        throw new Error("F_FULLFSYNC failed on the selected filesystem");
      }
    },
    [Symbol.dispose]() {
      const result = libc.symbols.close(fd);
      libc.close();
      if (result !== 0) throw new Error("Could not close the probe file");
    },
  };
}

export async function syncCheck(directory: string, samples: number) {
  if (!Number.isSafeInteger(samples) || samples < 1) {
    throw new RangeError("The probe needs a positive sample count");
  }
  if (Deno.build.os !== "darwin" && Deno.build.os !== "linux") {
    throw new Error("The probe supports macOS and Linux");
  }
  const path = await Deno.makeTempFile({ dir: directory, prefix: "cf-sync-" });
  const times: number[] = [];
  let syncCalls = 0;
  try {
    {
      using file = Deno.openSync(path, { read: true, write: true });
      using darwin = Deno.build.os === "darwin" ? darwinSync(path) : undefined;
      for (let i = 0; i < samples; i++) {
        const data = new Uint8Array(PAGE_BYTES);
        new DataView(data.buffer).setBigUint64(0, BigInt(i + 1));
        let offset = 0;
        while (offset < data.length) {
          offset += file.writeSync(data.subarray(offset));
        }
        const start = performance.now();
        if (darwin) darwin.sync();
        else file.syncDataSync();
        times.push(performance.now() - start);
        syncCalls++;
      }
    }
    const data = await Deno.readFile(path);
    const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
    if (data.length !== samples * PAGE_BYTES) {
      throw new Error("Probe file length changed after reopening");
    }
    for (let i = 0; i < samples; i++) {
      if (view.getBigUint64(i * PAGE_BYTES) !== BigInt(i + 1)) {
        throw new Error("Missing probe sequence after reopening");
      }
    }
  } finally {
    await Deno.remove(path);
  }
  return {
    call: Deno.build.os === "darwin" ? "fcntl(F_FULLFSYNC)" : "fdatasync",
    directory,
    times,
    syncCalls,
    powerLossVerified: false,
  };
}

if (import.meta.main) {
  const result = await syncCheck(
    await Deno.realPath(Deno.env.get("CF_SYNC_CHECK_DIR") ?? join(Deno.cwd())),
    sampleCount(Deno.args),
  );
  console.log(JSON.stringify({
    ...await report([{
      target: "stable-media-sync-probe",
      status: "ok",
      ...summarize(result.times),
      counts: { syncCalls: result.syncCalls },
      missingCounts: [],
      exercises: [
        `${result.call} on ${result.directory}`,
        "Reopen and check each sequence",
      ],
      leavesOut: ["Device-level trace", "Power-loss verification", "SQLite"],
      warmupSamples: 0,
    }]),
    call: result.call,
    powerLossVerified: result.powerLossVerified,
  }));
}
