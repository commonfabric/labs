/**
 * Checks what a browser profile that is signed in sees when the program of its
 * deployment changes and changes back.
 *
 *   deno run -A device_back.ts OLD NEW DIR [--wants=back|invalid]
 *
 * OLD and NEW are two `cf` programs with the page built in. Chrome is the
 * program that `CHROME_PATH` names, or the installed one. DIR is created and
 * holds the deployment and the logs. `counter.tsx` lies beside this file.
 *
 * One browser profile signs in with OLD and opens the page again after each
 * change of program: OLD, NEW, OLD, NEW. A second profile signs in with NEW. A
 * third one signs in with OLD and does not open the page while NEW runs first.
 *
 * With NEW, a stored device has to open the page without a sign-in. Back in OLD,
 * a page has to show the pattern or the sign-in, and no error. Where it shows
 * the sign-in, the profile signs in there, once. With NEW again, the page has to open
 * without a sign-in, with the device that OLD used last.
 *
 * The lines `== BACK` say what OLD shows after the way back. `--wants=back`
 * makes a sign-in there a fault for a device that OLD stored. `--wants=invalid`
 * is for a NEW that stores a device that OLD cannot read: the check passes only
 * if OLD shows the error.
 *
 * Ends with 0 if there is no fault, and with 1 otherwise.
 */

/// <reference lib="dom" />

import {
  type BrowserContext,
  chromium,
  type Page,
} from "npm:playwright-core@1.66.1";

const DEADLINE = 60_000;
const paths = Deno.args.filter((arg) => !arg.startsWith("--"));
const wants = Deno.args.find((arg) => arg.startsWith("--wants="))
  ?.replace("--wants=", "");
if (
  paths.length !== 3 ||
  wants !== undefined && !["back", "invalid"].includes(wants)
) {
  console.error("device_back.ts OLD NEW DIR [--wants=back|invalid]");
  Deno.exit(2);
}
const [old, next] = await Promise.all(
  paths.slice(0, 2).map((path) => Deno.realPath(path)),
);
await Deno.mkdir(paths[2]); // Fails if the folder exists.
const dir = await Deno.realPath(paths[2]);
await Deno.copyFile(
  new URL("counter.tsx", import.meta.url),
  `${dir}/counter.tsx`,
);
await Deno.mkdir(`${dir}/home`);
// The person who owns the space. The key exists only for this run.
const seed = crypto.getRandomValues(new Uint8Array(32));
await Deno.writeFile(`${dir}/owner`, seed, { mode: 0o600 });
const link = `#k=${
  seed.toBase64({ alphabet: "base64url", omitPadding: true })
}`;

const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
const host = `127.0.0.1:${listener.addr.port}`;
listener.close();

// The programs get no setting and no token of the person who runs the check.
const env: Record<string, string> = Object.fromEntries(
  Object.entries(Deno.env.toObject()).filter(([name]) =>
    !name.startsWith("CF_") && !/TOKEN|SECRET/.test(name)
  ),
);
Object.assign(env, {
  HOME: `${dir}/home`,
  CF_KEY_FILE: `${dir}/owner`,
  CF_SERVER: `ws://${host}`,
  CF_JOURNAL: `${dir}/journal`,
});

const faults: string[] = [];
function expect(what: string, ok: boolean, seen = "") {
  console.log(`   ${ok ? "ok   " : "FAULT"} ${what}`);
  if (ok) return;
  if (seen) console.log(`         ${seen.slice(0, 1500)}`);
  faults.push(what);
}

/** Runs a command of OLD, whose failure ends the check. */
async function must(...args: string[]) {
  const { stdout, stderr } = await new Deno.Command(old, {
    args,
    env,
    clearEnv: true,
    cwd: dir,
    signal: AbortSignal.timeout(2 * DEADLINE),
  }).output();
  const out = new TextDecoder().decode(stdout).trim();
  const last = out.split("\n").at(-1)!;
  try {
    const reply = JSON.parse(last);
    if (reply.status === "committed") return reply;
  } catch { /* Reported below. */ }
  const error = new TextDecoder().decode(stderr);
  throw new Error(`cf ${args[0]}: ${last.slice(0, 1500)} ${error.slice(-500)}`);
}

let child: Deno.ChildProcess | undefined;
let starts = 0;

async function start(binary: string, name: string) {
  const log = `${dir}/${++starts}-${name}.log`;
  const file = await Deno.open(log, { createNew: true, append: true });
  child = new Deno.Command(binary, {
    args: ["serve", "deployment", "--listen", host].concat(
      ["--compile-mode", "in-process"],
    ),
    env,
    clearEnv: true,
    cwd: dir,
    stdin: "null",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  for (const stream of [child.stdout, child.stderr]) {
    stream.pipeTo(
      new WritableStream({
        async write(chunk) {
          await file.write(chunk);
        },
      }),
    ).catch(() => {});
  }
  let ended = false;
  child.status.then(() => ended = true);
  const end = Date.now() + DEADLINE;
  while (!(await Deno.readTextFile(log)).includes("listening on")) {
    if (ended || Date.now() > end) {
      const text = await Deno.readTextFile(log);
      throw new Error(`${name} does not listen: ${text.slice(-2000)}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  console.log(`== ${name} runs`);
}

async function stop() {
  if (!child) return;
  const mine = child;
  child = undefined;
  const kill = setTimeout(() => mine.kill("SIGKILL"), DEADLINE);
  try {
    mine.kill("SIGINT");
  } catch { /* It has ended already. */ }
  await mine.status;
  clearTimeout(kill);
}

/** What a page shows: the pattern, the sign-in, or neither in time. */
async function shown(page: Page) {
  const pattern = page.getByText(/^Total: \d+$/);
  const signIn = page.getByRole("heading", { name: "Sign in on this device" });
  const invalid = page.getByText("Invalid stored device");
  await pattern.or(signIn).or(invalid).first()
    .waitFor({ timeout: DEADLINE }).catch(() => {});
  if (await pattern.count()) return "pattern";
  if (await signIn.count()) return "sign-in";
  if (await invalid.count()) return "invalid";
  const text = await page.locator("body").innerText().catch(String);
  return `other: ${text.slice(0, 600)}`;
}

/**
 * Returns which records of a device the profile has, and the public names in
 * the delegation of the one that counts. No key leaves the page.
 */
function stored(page: Page) {
  return page.evaluate(() =>
    new Promise<{ records: string[]; names: string }>((resolve, reject) => {
      const open = indexedDB.open("cf.row");
      open.onerror = () => reject(open.error);
      open.onsuccess = () => {
        const store = open.result.transaction("records").objectStore("records");
        const [first, second] = ["cf.row.device.v1", "cf.row.device.v2"]
          .map((key) => store.get(key));
        open.result.close();
        second.onerror = () => reject(second.error);
        second.onsuccess = () => {
          const kind = (device: Record<string, unknown> | undefined) =>
            device === undefined
              ? "none"
              : device.held
              ? "expired link"
              : device.deviceKey
              ? "held key"
              : device.deviceSeed
              ? "seed"
              : "unknown";
          const device = first.result?.held ? second.result : first.result;
          const text = new TextDecoder("latin1").decode(device?.chain?.[0]);
          resolve({
            records: [kind(first.result), kind(second.result)],
            names: (text.match(/did:peer:[1-9A-HJ-NP-Za-km-z]{48}/g) ?? [])
              .join(" "),
          });
        };
      };
    })
  );
}

/** Opens the page in a new tab, and closes the tab after reading it. */
async function visit(
  who: string,
  context: BrowserContext,
  path: string,
  signIn = false,
) {
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("pageerror", ({ message }) => errors.push(message));
  await page.goto(`http://${host}${path}${signIn ? link : ""}`, {
    timeout: DEADLINE,
  });
  if (signIn) {
    await page.getByRole("button", { name: "Sign in", exact: true })
      .click({ timeout: DEADLINE });
  }
  const view = await shown(page);
  const device = await stored(page).catch((error) => ({
    records: [`not read: ${error}`],
    names: "",
  }));
  await page.close();
  console.log(
    `   ${who}${signIn ? " signs in" : " opens the page"}: ${view}; ` +
      `stored [${device.records.join(", ")}], names ${
        device.names.split(" ").map((name) => name.slice(-6)).join(" ") ||
        "none"
      }${errors.length ? `; errors ${errors.join(" | ").slice(0, 300)}` : ""}`,
  );
  return { view, ...device };
}

const chrome = Deno.env.get("CHROME_PATH") ?? "/opt/google/chrome/chrome";
const browser = await chromium.launch({
  executablePath: chrome,
  args: ["--use-mock-keychain", "--password-store=basic"],
});
const longest = setTimeout(async () => {
  console.log("== RESULT: FAULT, the run takes longer than 12 minutes");
  await stop();
  Deno.exit(1);
}, 12 * 60_000);

try {
  const deployment = await must(
    ...["init", "deployment", "--creator-key", "owner"],
    ...["--listen", "127.0.0.1:0"],
  );
  env.CF_DEPLOYMENT = deployment.deployment;
  await start(old, "OLD");
  const space = (await must("create")).address;
  const save = ["save", space, "counter.tsx", "--first", "--lock"];
  const { lineage } = await must(...save, "counter.lock");
  const { instance } = await must("instantiate", space, lineage);
  const path = instance.slice(`cf://${host}`.length);
  const [stays, later, away] = await Promise.all(
    [1, 2, 3].map(() => browser.newContext()),
  );
  const first = await visit("Profile 1", stays, path, true);
  expect("profile 1 signs in with OLD", first.view === "pattern", first.view);
  const absent = await visit("Profile 3", away, path, true);
  expect("profile 3 signs in with OLD", absent.view === "pattern", absent.view);
  await stop();

  await start(next, "NEW");
  for (const time of ["first", "second"]) {
    const updated = await visit("Profile 1", stays, path);
    expect(
      `with NEW, profile 1 needs no sign-in (${time} opening)`,
      updated.view === "pattern",
      updated.view,
    );
    expect(
      `with NEW, profile 1 has the device that OLD stored (${time} opening)`,
      updated.names !== "" && updated.names === first.names,
      `${updated.names} / ${first.names}`,
    );
  }
  const fresh = await visit("Profile 2", later, path, true);
  expect("profile 2 signs in with NEW", fresh.view === "pattern", fresh.view);
  await stop();

  await start(old, "OLD");
  const used = new Map<BrowserContext, string>();
  for (
    const [who, context, before] of [
      ["Profile 1", stays, first],
      ["Profile 2", later, fresh],
      ["Profile 3", away, absent],
    ] as const
  ) {
    const back = await visit(who, context, path);
    console.log(`== BACK ${who}: ${back.view}`);
    if (wants === "invalid") {
      if (context !== away) {
        expect(
          `${who} sees the error in OLD`,
          back.view === "invalid",
          back.view,
        );
      }
      continue;
    }
    expect(
      `back in OLD, ${who} sees the pattern or the sign-in`,
      ["pattern", "sign-in"].includes(back.view),
      back.view,
    );
    if (context === away || wants === "back" && context === stays) {
      expect(
        `back in OLD, ${who} needs no sign-in`,
        back.view === "pattern",
        back.view,
      );
    }
    let { names } = back;
    if (back.view !== "pattern") {
      const again = await visit(who, context, path, true);
      expect(`${who} signs in with OLD`, again.view === "pattern", again.view);
      expect(
        `${who} has a new device then`,
        again.names !== "" && again.names !== before.names,
        again.names,
      );
      const once = await visit(who, context, path);
      expect(
        `${who} signs in only once with OLD`,
        once.view === "pattern" && once.names === again.names,
        once.view,
      );
      names = again.names;
    }
    used.set(context, names);
  }
  await stop();

  if (wants !== "invalid") {
    await start(next, "NEW");
    for (
      const [who, context] of [
        ["Profile 1", stays],
        ["Profile 2", later],
        ["Profile 3", away],
      ] as const
    ) {
      const again = await visit(who, context, path);
      expect(
        `with NEW again, ${who} needs no sign-in`,
        again.view === "pattern",
        again.view,
      );
      expect(
        `with NEW again, ${who} has the device that OLD used last`,
        again.names !== "" && again.names === used.get(context),
        `${again.names} / ${used.get(context)}`,
      );
    }
  }
} catch (error) {
  // The address that signs a tab in has the key of this run.
  const text = String(error).replaceAll(/#k=[\w-]+/g, "#k=…");
  expect("the check runs to its end", false, text);
} finally {
  clearTimeout(longest);
  await browser.close();
  await stop();
}
for (const fault of faults) console.log(`  - ${fault}`);
console.log(
  `== RESULT: ${faults.length ? `${faults.length} faults` : "no fault"}`,
);
Deno.exit(faults.length ? 1 : 0);
