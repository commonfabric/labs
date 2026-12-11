import { hashOf } from "@commonfabric/data-model";
import { openSpace } from "@commonfabric/state-inspector";
import {
  type Candidate,
  type CarryMap,
  readCarrySource,
  type SourceSpace,
} from "./source.ts";

const verbs = {
  topic: { workload: "topics", action: "file", view: "topics" },
  chatMessage: { workload: "fabrichat", action: "send", view: "messages" },
} as const;

function parseConfig(value: unknown): SourceSpace {
  if (
    !value || typeof value !== "object" || !("space" in value) ||
    typeof value.space !== "string" || !value.space || !("maps" in value) ||
    !Array.isArray(value.maps)
  ) {
    throw new Error("Expected a source space and carry maps");
  }
  const maps: CarryMap[] = [];
  for (const map of value.maps) {
    if (
      !map || !Object.hasOwn(verbs, map.kind) ||
      ![map.identity, map.symbol, map.argumentSchema].every((s) =>
        typeof s === "string" && s.length > 0
      ) ||
      maps.some((m) =>
        m.identity === map.identity && m.symbol === map.symbol &&
        m.argumentSchema === map.argumentSchema
      )
    ) {
      throw new Error("Invalid or duplicate carry map");
    }
    maps.push({
      kind: map.kind,
      identity: map.identity,
      symbol: map.symbol,
      argumentSchema: map.argumentSchema,
    });
  }
  return { space: value.space, maps };
}

interface Attempt {
  retry: string;
  before: string[];
  destination?: string;
  refusal?: number;
}
interface Progress {
  version: 1;
  target: string;
  manifest: string;
  actor: string;
  cookie: string;
  attempts: Record<string, Attempt>;
}

function request(
  url: URL,
  options: RequestInit & { client?: Deno.HttpClient },
) {
  return fetch(url, options);
}

async function session(
  base: URL,
  client: Deno.HttpClient | undefined,
  cookie?: string,
  role = "writer",
) {
  const response = await request(new URL("session?role=" + role, base), {
    headers: cookie ? { Cookie: cookie } : {},
    client,
    redirect: "error",
  });
  if (!response.ok) throw new Error("Could not open transition session");
  const { actor } = await response.json();
  const token = response.headers.get("Set-Cookie")?.split(";")[0] ?? cookie;
  if (!token || !actor.id || actor.role !== role) {
    throw new Error("Unexpected session");
  }
  return { actor: String(actor.id), cookie: token };
}

async function view(
  base: URL,
  client: Deno.HttpClient | undefined,
  cookie: string,
  kind: Candidate["kind"],
) {
  const { workload, view } = verbs[kind];
  const response = await request(new URL("view?workload=" + workload, base), {
    headers: { Cookie: cookie },
    client,
    redirect: "error",
  });
  if (!response.ok) throw new Error("Could not read destination view");
  const result = (await response.json()).view[view];
  if (
    !Array.isArray(result) ||
    result.some((row) => typeof row?.$key !== "string")
  ) {
    throw new Error("Unexpected destination view");
  }
  return result as Record<string, string>[];
}

async function save(dir: string, progress: Progress) {
  const temp = await Deno.makeTempFile({ dir, prefix: "progress-" });
  try {
    using file = await Deno.open(temp, { write: true });
    const bytes = new TextEncoder().encode(JSON.stringify(progress));
    let offset = 0;
    while (offset < bytes.length) {
      offset += await file.write(bytes.subarray(offset));
    }
    await file.sync();
    await Deno.rename(temp, dir + "/progress.json");
    using parent = await Deno.open(dir, { read: true });
    await parent.sync();
  } catch (error) {
    await Deno.remove(temp).catch(() => {});
    throw error;
  }
}

async function run(
  dbPath: string,
  mapPath: string,
  target?: string,
  dir?: string,
  socket?: string,
) {
  const config = parseConfig(JSON.parse(await Deno.readTextFile(mapPath)));
  const db = openSpace(dbPath);
  try {
    const { candidates, omissions } = readCarrySource(db, config);
    if (!target || !dir) {
      return {
        eligible: candidates.map(({ args: _args, ...summary }) => summary),
        omissions,
      };
    }
    const base = new URL(target);
    if (
      base.protocol !== "http:" || base.hostname !== "127.0.0.1" ||
      base.username || base.password || base.search || base.hash ||
      !/^\/(?:spaces\/[a-z0-9-]+\/)?api\/$/.test(base.pathname)
    ) {
      throw new Error(
        "Rehearsal requires a loopback compiled server API directory",
      );
    }
    const socketPath = socket ? await Deno.realPath(socket) : undefined;
    using client = socketPath
      ? Deno.createHttpClient({
        proxy: { transport: "unix", path: socketPath },
      })
      : undefined;
    const destination = socketPath
      ? JSON.stringify([base.href, socketPath])
      : base.href;
    await Deno.mkdir(dir, { recursive: true, mode: 0o700 });
    using lock = await Deno.open(dir + "/writer.lock", {
      create: true,
      write: true,
      mode: 0o600,
    });
    await lock.lock(true);
    const manifest = hashOf([
      config.space,
      config.maps.map((m) => [m.kind, m.identity, m.symbol, m.argumentSchema]),
      candidates.map((c) => [c.kind, c.source, c.fingerprint]),
    ]).toString();
    let progress: Progress;
    try {
      progress = JSON.parse(await Deno.readTextFile(dir + "/progress.json"));
      progress.attempts = Object.assign(Object.create(null), progress.attempts);
      if (
        progress.version !== 1 || progress.target !== destination ||
        progress.manifest !== manifest
      ) {
        throw new Error("The recorded target or source snapshot has changed");
      }
      const reopened = await session(base, client, progress.cookie);
      if (reopened.actor !== progress.actor) {
        throw new Error("The transition principal changed");
      }
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
      const actor = await session(base, client);
      for (const kind of new Set(candidates.map((c) => c.kind))) {
        if ((await view(base, client, actor.cookie, kind)).length) {
          throw new Error("A new rehearsal needs an empty destination view");
        }
      }
      progress = {
        version: 1,
        target: destination,
        manifest,
        ...actor,
        attempts: Object.create(null),
      };
      await save(dir, progress);
    }
    const carried = [];
    const differences = [];
    const observer = await session(base, client, undefined, "reader");
    for (const item of candidates) {
      const { workload, action } = verbs[item.kind];
      let attempt = progress.attempts[item.source];
      if (!attempt) {
        const prior = await view(base, client, progress.cookie, item.kind);
        attempt = {
          retry: crypto.randomUUID(),
          before: prior.map((row) => row.$key),
        };
        progress.attempts[item.source] = attempt;
        await save(dir, progress);
      }
      if (!attempt.destination && !attempt.refusal) {
        const reply = await request(new URL("event", base), {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            Cookie: progress.cookie,
          },
          body: JSON.stringify({
            workload,
            action,
            id: attempt.retry,
            args: item.args,
          }),
          client,
          redirect: "error",
        });
        await reply.arrayBuffer();
        if (reply.status >= 500 || reply.status === 401) {
          throw new Error("Destination could not confirm admission");
        }
        if (!reply.ok) attempt.refusal = reply.status;
        else {
          const after = await view(base, client, progress.cookie, item.kind);
          const added = after.filter((row) =>
            !attempt.before.includes(row.$key)
          );
          if (added.length !== 1) {
            throw new Error(
              "Cannot identify a unique new entity in the exclusive destination",
            );
          }
          attempt.destination = added[0].$key;
          attempt.before = [];
        }
        await save(dir, progress);
      }
      if (attempt.refusal) {
        omissions.push({
          source: item.source,
          scope: "space",
          reason: "destination refused with HTTP " + attempt.refusal,
        });
        continue;
      }
      carried.push({
        source: item.source,
        kind: item.kind,
        destination: attempt.destination,
        fingerprint: item.fingerprint,
        omittedFields: item.omittedFields,
      });
      for (
        const [role, cookie] of [["transition", progress.cookie], [
          "reader",
          observer.cookie,
        ]]
      ) {
        const row = (await view(base, client, cookie, item.kind)).find((r) =>
          r.$key === attempt.destination
        );
        for (const [key, original] of Object.entries(item.args)) {
          if (row?.[key] !== original) {
            differences.push({ source: item.source, role, field: key });
          }
        }
      }
    }
    return { actor: progress.actor, carried, omissions, differences };
  } finally {
    db.close();
  }
}

if (import.meta.main) {
  const [mode, db, map, target, dir, socket] = Deno.args;
  if (
    !db || !map || !((mode === "inspect" && Deno.args.length === 3) ||
      (mode === "apply" && [5, 6].includes(Deno.args.length)))
  ) {
    throw new Error(
      "Usage: rehearse.ts inspect COPY MAP | apply COPY MAP LOOPBACK_API STATE_DIRECTORY [HTTP_SOCKET]",
    );
  }
  console.log(JSON.stringify(await run(db, map, target, dir, socket)));
}
