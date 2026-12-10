/** Open a real seeded FabriChat room over the M0 browser transport. */

import { fromFileUrl, toFileUrl } from "@std/path";

import { Identity } from "@commonfabric/identity";
import {
  Browser,
  env,
  type ProbeApi,
  readWithProbe,
  waitForCondition,
} from "@commonfabric/integration";
import {
  disposePageRuntime,
  login,
  SHELL_VIEWPORT,
  waitForShellReady,
} from "@commonfabric/integration/shell-utils";
import {
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "@commonfabric/memory/v2/storage-path";
import { appViewToUrlPath } from "@commonfabric/navigation";
import {
  RemoteSessionFactory,
  storageAddressForHost,
} from "@commonfabric/runner/storage/v2";

import {
  clickTrustedAction,
  fillCfInput,
  waitForRuntimeIdle,
  waitForText,
} from "./cfc-browser-helpers.ts";
import {
  authorOf,
  type FabrichatRoomFixture,
  memberIdentity,
  messageBody,
  seedFabrichatRoomOutOfProcess,
} from "./fabrichat-room-fixture.ts";
import { observeMemoryRoute } from "./m0-browser-memory-route.ts";
import { startDelayProxy } from "./m0-delay-proxy.ts";
import { openDatabaseFiles } from "./m0-file-server.ts";

const roundTripMs = 50;

type ExpectedMessage = { body: string; author: string };

/** Verify each message body and its own author badge in display order. */
function firstScreen(probe: ProbeApi, expected: readonly ExpectedMessage[]) {
  const control = globalThis as typeof globalThis & {
    m0RoomObserverArmed?: boolean;
    m0RoomNavigation?: number;
  };
  if (!control.m0RoomObserverArmed) {
    control.m0RoomObserverArmed = true;
    control.dispatchEvent(new Event("m0-room-observer-ready"));
  }
  const start = control.m0RoomNavigation;
  if (start === undefined) return false;
  const bodies = probe.collect("#fabrichat-messages cf-cfc-authorship");
  if (bodies.length !== expected.length) return false;
  for (const [index, message] of expected.entries()) {
    const body = bodies[index];
    const text = body.querySelector('cf-text[variant="body"]');
    if (
      !text || !probe.isRendered(body) ||
      probe.deepText(text).trim() !== message.body
    ) {
      return false;
    }
    const author = body.closest("cf-hover-reveal")?.querySelector(
      "cf-profile-badge",
    );
    const name = author?.shadowRoot?.querySelector("[aria-label]")
      ?.getAttribute(
        "aria-label",
      );
    if (!author || !probe.isRendered(author) || name !== message.author) {
      return false;
    }
  }
  const composer = probe.collect('cf-submit-input[data-ui-action="ChatSend"]')
    .find((candidate) =>
      candidate.shadowRoot?.querySelector("#fabrichat-message")
    );
  const input = composer?.shadowRoot?.querySelector("#fabrichat-message");
  const button = composer?.shadowRoot?.querySelector(
    'cf-button[part="button"]',
  );
  if (
    !composer || !input || !button || probe.isDisabled(composer) ||
    probe.isDisabled(input) || probe.isDisabled(button) ||
    !probe.isVisible(input) || !probe.isVisible(button) ||
    !probe.isVisible(bodies.at(-1)!)
  ) return false;
  return { elapsedMs: performance.now() - start, messageRows: bodies.length };
}

/** Preserve the first-screen mismatch when the timed endpoint is absent. */
function roomProbe(probe: ProbeApi) {
  const rows = probe.collect("#fabrichat-messages cf-cfc-authorship");
  const last = rows.at(-1);
  const input = probe.collect("#fabrichat-message")[0];
  const composer = probe.collect('cf-submit-input[data-ui-action="ChatSend"]')
    .find((host) => input && host.shadowRoot?.contains(input));
  const submit = composer?.shadowRoot?.querySelector(
    'cf-button[part="button"]',
  );
  const position = (control: Element | undefined | null) =>
    control
      ? {
        rendered: probe.isRendered(control),
        visible: probe.isVisible(control),
        disabled: probe.isDisabled(control),
        top: control.getBoundingClientRect().top,
      }
      : null;
  return {
    roomMarkup: probe.collect("#fabrichat-messages").length,
    messageRows: rows.length,
    first: rows[0]?.textContent?.trim() ?? null,
    last: last?.textContent?.trim() ?? null,
    latest: position(last),
    composer: position(composer),
    composerInput: position(input),
    submit: position(submit),
    viewportHeight: globalThis.innerHeight,
    authorBadges: rows.slice(-3).map((row) =>
      row.closest("cf-hover-reveal")?.querySelector("cf-profile-badge")
        ?.shadowRoot?.querySelector("[aria-label]")?.getAttribute(
          "aria-label",
        ) ??
        null
    ),
  };
}

async function verifyAcl(
  proxy: URL,
  fixture: FabrichatRoomFixture,
): Promise<void> {
  const identity = await Identity.generate({ implementation: "noble" });
  const sessions = new RemoteSessionFactory(
    () => storageAddressForHost(proxy),
    identity,
  );
  try {
    const result = await sessions.create(fixture.roomSpace).then(
      async ({ client }) => {
        await client.close();
        return "Unexpected admission";
      },
      (error) => String(error),
    );
    if (!result.includes(`lacks READ on space ${fixture.roomSpace}`)) {
      throw new Error(
        `Expected the outsider's room ACL refusal, got: ${result}`,
      );
    }
  } finally {
    await sessions.close();
  }
}

/** Confirm the PID is the listener before relying on its file descriptors. */
async function verifyToolshedPid(pid: number, port: string): Promise<void> {
  const lsof = Deno.build.os === "darwin" ? "/usr/sbin/lsof" : "lsof";
  const result = await new Deno.Command(lsof, {
    args: [
      "-a",
      "-n",
      "-P",
      "-p",
      String(pid),
      `-iTCP:${port}`,
      "-sTCP:LISTEN",
      "-t",
    ],
  }).output();
  if (
    !result.success ||
    new TextDecoder().decode(result.stdout).trim() !== String(pid)
  ) {
    throw new Error(
      `PID ${pid} does not own the Toolshed listener on port ${port}`,
    );
  }
}

const count = Number(Deno.args[0]);
if (![30, 120].includes(count) || Deno.args.length !== 1) {
  throw new Error("Usage: m0-fabrichat-room.browser.ts 30|120");
}

const upstream = new URL(env.API_URL);
const store = Deno.env.get("CF_M0_MEMORY_DIR");
const processId = Number(Deno.env.get("CF_M0_TOOLSHED_PID"));
if (
  upstream.protocol !== "http:" || !upstream.port ||
  !["localhost", "127.0.0.1", "[::1]"].includes(upstream.hostname) ||
  !store?.startsWith("/") || !Number.isSafeInteger(processId) || processId <= 0
) {
  throw new Error("Use a disposable loopback Toolshed with its store and PID");
}
await verifyToolshedPid(processId, upstream.port);
const metaResponse = await fetch(new URL("api/meta", upstream));
const healthResponse = await fetch(new URL("api/health/stats", upstream));
if (!metaResponse.ok || !healthResponse.ok) {
  throw new Error("Could not verify the Toolshed posture");
}
const meta = await metaResponse.json();
const { servingLoop } = await healthResponse.json();
if (
  meta.experimental?.serverExecution !== true || !servingLoop ||
  meta.cfc?.enforcementMode?.rung !== "enforce-strict"
) throw new Error("Expected serving and strict CFC");
const published = meta.memoryUrl && new URL(meta.memoryUrl);
if (
  !published || published.hostname !== "127.0.0.1" ||
  published.protocol !== "http:" || !published.port ||
  published.port === upstream.port
) throw new Error("Set MEMORY_PUBLIC_URL to the proxy's unused loopback port");

const proxy = await startDelayProxy(
  upstream,
  roundTripMs,
  Number(published.port),
);
let phase = "seed";
try {
  const fixturePath = Deno.env.get("CF_M0_ROOM_FIXTURE");
  const fixture: FabrichatRoomFixture = fixturePath
    ? JSON.parse(await Deno.readTextFile(fixturePath))
    : await seedFabrichatRoomOutOfProcess({
      apiUrl: upstream,
      passphrase: crypto.randomUUID(),
      memberCount: 12,
      messageCount: count,
    });
  if (fixture.messageCount !== count || fixture.members.length !== 12) {
    throw new Error(
      "Expected a matching real room fixture with twelve members",
    );
  }

  phase = "disk and parking evidence";
  const database = fromFileUrl(resolveSpaceStoreUrl(
    resolveMemoryEngineStoreRootUrl(toFileUrl(store), {
      singleFileMode: false,
    }),
    fixture.roomSpace,
  ));
  const info = await Deno.stat(database);
  if (!info.isFile || info.size === 0) {
    throw new Error("Room database is empty");
  }
  const openFiles = await openDatabaseFiles(processId, database);
  console.log(JSON.stringify({
    measurement: "m0-fabrichat-room-setup",
    messages: count,
    databaseBytes: info.size,
    roomDatabaseHandlesBeforeNavigation: openFiles ?? null,
    unnamedMessagePatternSeeded: false,
  }));
  phase = "ACL";
  await verifyAcl(proxy.url, fixture);
  phase = "browser sign-in";
  const browser = await Browser.launch({ headless: env.HEADLESS });
  try {
    const page = await browser.newPage();
    await page.setViewportSize(SHELL_VIEWPORT);
    const memory = storageAddressForHost(proxy.url);
    memory.protocol = "ws:";
    const route = await observeMemoryRoute(browser.wsEndpoint(), memory);
    try {
      const [reader] = fixture.members;
      await page.goto(
        new URL(appViewToUrlPath({ spaceDid: reader.profileSpace }), proxy.url)
          .href,
      );
      await page.applyConsoleFormatter();
      await waitForShellReady(page);
      await login(page, await memberIdentity(fixture.passphrase, 0));
      await waitForRuntimeIdle(page);
      await route.verify();
      const expected = Array.from({ length: count }, (_, index) => ({
        body: messageBody(index),
        author:
          fixture.members[authorOf(index, count, fixture.members.length)].name,
      }));
      phase = "room first screen";
      const observed = waitForCondition(page, firstScreen, {
        args: [expected],
      });
      const navigate = async () => {
        await waitForCondition(
          page,
          () =>
            (globalThis as typeof globalThis & {
              m0RoomObserverArmed?: boolean;
            })
              .m0RoomObserverArmed === true,
          { events: ["m0-room-observer-ready"] },
        );
        await page.evaluate((spaceDid, pieceId) => {
          const control = globalThis as typeof globalThis & {
            m0RoomNavigation?: number;
          };
          control.m0RoomNavigation = performance.now();
          return globalThis.app.setView({ spaceDid, pieceId });
        }, { args: [fixture.roomSpace, fixture.roomId] });
      };
      const [sample] = await Promise.all([observed, navigate()]).catch(
        async (error) => {
          const dom = await readWithProbe(page, roomProbe).catch(() => null);
          const routeFailure = await route.verify().then(
            () => null,
            (cause) => String(cause),
          );
          console.error(JSON.stringify({
            measurement: "m0-fabrichat-room-dom",
            browserMemoryWebSocket: memory.href,
            routeFailure,
            dom,
          }));
          throw error;
        },
      );
      if (!sample) throw new Error("No room first-screen observation");
      phase = "composer send outside sample";
      const proofMessage = "M0 first-screen composer check";
      await fillCfInput(page, "#fabrichat-message", proofMessage);
      await clickTrustedAction(page, "ChatSend");
      await waitForText(page, "#fabrichat-messages", proofMessage);
      await route.verify();
      console.log(JSON.stringify({
        measurement: "m0-fabrichat-room-first-screen",
        gitSha: meta.gitSha,
        messages: count,
        roundTripMs,
        browserMemoryWebSocket: memory.href,
        aclRefusalVerified: true,
        fixedMessageWindow: false,
        composerSendVerifiedAfterSample: true,
        sample,
        eligibleForControl: false,
        missingConditions: [
          openFiles?.length
            ? "Room database handles were open before navigation"
            : "This run did not establish production parking",
          "The existing room fixture supplies ordinary message rows without an unnamed embedded pattern",
          "The room renders every main message, so the message window grows with history",
          "Stable-media confirmation and unrelated-history sweep are unverified",
          "A single smoke sample has no median or p95",
        ],
      }));
    } finally {
      route.close();
      await disposePageRuntime(page);
    }
  } finally {
    await browser.close();
  }
} catch (error) {
  console.error(
    JSON.stringify({ measurement: "m0-fabrichat-room-failure", phase, count }),
  );
  throw error;
} finally {
  await proxy.close();
}
