/** Owns a disposable signed deployment and one loopback TCP relay per browser. */

// deno-lint-ignore no-external-import -- Relay the original HTTP upgrade and binary frames.
import { connect, createServer, type Socket } from "node:net";
// deno-lint-ignore no-external-import -- TCP backpressure keeps delayed chunks in order.
import { Transform } from "node:stream";

import { delay } from "@std/async/delay";
import { expect } from "@std/expect";
import { dirname, join, resolve } from "@std/path";

import { run, withServer } from "../../integration/browser.ts";
import { SigningKey } from "../../src/identity/mod.ts";
import { spaceAddress } from "./catalog.ts";

const host = "127.0.0.1";
const port = 8381;
const people = ["Ada", "Bea", "Cy", "Dan"];

/** Applies varying delay to transport only. Browser assertions use protocol and DOM events. */
async function proxy(resources: AsyncDisposableStack, index: number) {
  const sockets = new Set<Socket>();
  const samples: number[] = [];
  let delayed = false;
  let gate: PromiseWithResolvers<void> | undefined;
  const server = createServer((client) => {
    const upstream = connect(port, host);
    const close = () => {
      client.destroy();
      upstream.destroy();
    };
    for (const socket of [client, upstream]) {
      sockets.add(socket);
      socket.on("error", close);
      socket.on("close", () => {
        sockets.delete(socket);
        close();
      });
    }
    const outbound = new Transform({
      transform(chunk, _encoding, done) {
        const held = gate?.promise;
        if (!delayed && !held) return done(null, chunk);
        const ms = [30, 90, 60, 120][samples.length % 4];
        if (delayed) samples.push(ms);
        Promise.all([delayed ? delay(ms) : undefined, held]).then(
          () => done(null, chunk),
          done,
        );
      },
    });
    client.pipe(outbound).pipe(upstream).pipe(client);
  });
  const listen = port + 1 + index;
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(listen, host, resolve);
  });
  resources.defer(() =>
    new Promise<void>((resolve, reject) => {
      server.close((error) => error ? reject(error) : resolve());
      for (const socket of sockets) socket.destroy();
    })
  );
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const key = new SigningKey(seed);
  return {
    name: people[index],
    seed: seed.toHex(),
    key,
    origin: "http://" + host + ":" + listen,
    samples,
    slow() {
      delayed = true;
    },
    async hold(action: () => Promise<void>) {
      gate = Promise.withResolvers<void>();
      try {
        await action();
      } finally {
        gate.resolve();
        gate = undefined;
      }
    },
  };
}

/** One test identity and its dedicated network path. */
export type Person = Awaited<ReturnType<typeof proxy>>;

/** Grants a disposable writer using the test deployment's owner key. */
async function grant(
  cli: string,
  url: string,
  dir: string,
  space: string,
  person: Person,
) {
  const address = spaceAddress(new URL(url), space);
  const child = new Deno.Command(cli, {
    args: [
      "--server",
      url.replace("http:", "ws:"),
      "--key",
      join(dir, "owner.key"),
      "--journal-dir",
      join(dir, "journal"),
      "--confirm-stdin",
      "grant",
      address,
      person.key.did,
      "writer",
    ],
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const input = child.stdin.getWriter();
  await input.write(new TextEncoder().encode("yes\n"));
  await input.close();
  const output = await child.output();
  const reply = new TextDecoder().decode(output.stdout);
  if (!output.success) {
    throw new Error(reply + new TextDecoder().decode(output.stderr));
  }
  expect(JSON.parse(reply).status).toBe("committed");
}

/** Runs a prebuilt server with no build fallback and fails on new setting support. */
export async function deployment(
  enabled: boolean,
  visit: (
    url: string,
    identity: string,
    actors: Person[],
    grantWriter: (space: string, p: Person) => Promise<void>,
    wasm: string,
  ) => Promise<void>,
) {
  const release = resolve(
    Deno.env.get("CF_ROW_RELEASE_DIR") ??
      resolve(
        import.meta.dirname!,
        "../../../../../compiled-row-v2/runtime/core/target/debug",
      ),
  );
  const cli = join(release, "cf-row");
  const assets = join(dirname(release), "row-assets");
  await using resources = new AsyncDisposableStack();
  const dir = await Deno.makeTempDir();
  resources.defer(() => Deno.remove(dir, { recursive: true }));
  const actors: Person[] = [];
  for (const index of people.keys()) actors.push(await proxy(resources, index));
  const owner = join(dir, "owner.key");
  await Deno.writeFile(owner, Uint8Array.fromHex(actors[0].seed), {
    mode: 0o600,
  });
  const { deployment: identity } = JSON.parse(
    await run(cli, [
      "init",
      dir,
      "--listen",
      host + ":" + port,
      "--creator-key",
      owner,
    ]),
  );
  const config = JSON.parse(await Deno.readTextFile(join(dir, "server.json")));
  const settings = { release_by_gesture: enabled, skip_for_integrity: enabled };
  for (
    const fields of [settings, { release_by_gesture: enabled }, {
      skip_for_integrity: enabled,
    }]
  ) {
    const setting = Object.keys(fields)[0];
    const path = join(dir, "profile.json");
    await Deno.writeTextFile(
      path,
      JSON.stringify({ ...config, ...fields }),
    );
    const response = await new Deno.Command(cli, {
      args: ["serve", "--config", path, "--assets", assets],
      signal: AbortSignal.timeout(5000),
    }).output();
    expect(response.success).toBe(false);
    const reason = new TextDecoder().decode(response.stdout) +
      new TextDecoder().decode(response.stderr);
    expect(reason).toContain("unknown field `" + setting + "`");
  }
  const args = [
    "serve",
    dir,
    "--assets",
    assets,
    "--compile-mode",
    "in-process",
    ...actors.flatMap((p) => ["--dev-origin", p.origin]),
  ];
  await withServer(cli, args, async (address) => {
    expect(address).toBe(host + ":" + port);
    const url = "http://" + address;
    await visit(
      url,
      identity,
      actors,
      (space, p) => grant(cli, url, dir, space, p),
      join(assets, "commonfabric_core_wasm.wasm"),
    );
  });
}
