// Ten-voter compiled Lunch Poll through the M0 socket relay.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { randomUUID } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs/promises");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");

const [binary, output, count = "300"] = process.argv.slice(2);
const rounds = Number(count);
const warmup = 5;
assert.ok(binary && output && Number.isSafeInteger(rounds) && rounds >= 1);
const root = path.resolve(__dirname, "../../..");
const captions = { green: "Like Salad", red: "Rule out Salad" };

function launch(program, args, announce) {
  const process = spawn(program, args, {
    cwd: root,
    stdio: ["pipe", "pipe", "inherit"],
  });
  const exit = once(process, "exit");
  const ready = new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error("Diagnostic server did not open")),
      8000,
    );
    process.once("error", reject);
    process.once(
      "exit",
      () => reject(new Error("Diagnostic server exited during startup")),
    );
    let received = "";
    process.stdout.on("data", (chunk) => {
      received += chunk.toString();
      const match = received.match(announce);
      if (match) {
        clearTimeout(timer);
        resolve(new URL(match[1]));
      }
    });
  });
  return { process, exit, ready };
}

function forwarding(origin, delayed) {
  const observed = new Set();
  // Chrome keeps the original Host and Origin through this single-target test proxy.
  const proxy = http.createServer((request, response) => {
    let destination;
    try {
      destination = new URL(request.url);
    } catch {
      response.writeHead(400).end();
      return;
    }
    if (destination.origin !== origin.origin) {
      response.writeHead(403).end();
      return;
    }
    const forward = http.request({
      hostname: delayed.hostname,
      port: delayed.port,
      path: destination.pathname + destination.search,
      method: request.method,
      headers: request.headers,
    }, (reply) => {
      if (
        destination.pathname === "/api/subscribe" && reply.statusCode === 200
      ) {
        observed.add(request.headers.cookie);
      }
      response.writeHead(reply.statusCode, reply.headers);
      reply.pipe(response);
    });
    forward.on("error", () => {
      if (!response.headersSent) response.writeHead(502);
      response.end();
    });
    response.on("close", () => forward.destroy());
    request.pipe(forward);
  });
  return { proxy, observed };
}

function stats(values) {
  const ranked = values.toSorted((left, right) => left - right);
  return {
    count: values.length,
    ...(values.length >= 30
      ? {
        medianMs: (ranked[Math.floor((ranked.length - 1) / 2)] +
          ranked[Math.floor(ranked.length / 2)]) / 2,
      }
      : {}),
    ...(values.length >= 300
      ? { p95Ms: ranked[Math.ceil(ranked.length * .95) - 1] }
      : {}),
  };
}

async function arm(page, data) {
  await page.evaluate((desired) => {
    const expected = (view, pressed, tally, winner) => {
      const salad = view.querySelector('[data-option="salad"]');
      const choice = salad?.querySelector('[aria-pressed="true"]')
        ?.getAttribute("aria-label");
      return salad?.querySelector(".meta")?.textContent === tally &&
        view.querySelector(".option h3")?.textContent === winner &&
        choice === pressed;
    };
    const now = () => performance.timeOrigin + performance.now();
    const app = document.querySelector("#main");
    const view = document.querySelector("#content");
    const notice = document.querySelector("#notice");
    const clock = {};
    globalThis.rowGesture = new Promise((resolve) => {
      const updates = new MutationObserver(() => {
        const exact = Number(view.dataset.revision) === desired.revision;
        const same = expected(
          view,
          desired.pressed,
          desired.tally,
          desired.winner,
        );
        const confirmed = view.dataset.viewSource === "authoritative";
        if (
          desired.author && same && view.dataset.viewSource === "prediction" &&
          clock.gesture !== undefined
        ) {
          clock.local ??= now();
        }
        if (same && exact && confirmed) clock.visible ??= now();
        if (desired.author && shownSaved() && clock.gesture !== undefined) {
          clock.ack ??= now();
        }
        if (
          clock.visible !== undefined &&
          (!desired.author || clock.ack !== undefined)
        ) {
          updates.disconnect();
          resolve(clock);
        }
      });
      function shownSaved() {
        return notice.textContent === "Saved";
      }
      updates.observe(app, {
        attributes: true,
        childList: true,
        subtree: true,
        characterData: true,
      });
      if (desired.author) {
        document.addEventListener("click", (event) => {
          if (
            event.isTrusted &&
            event.target.closest("button")?.getAttribute("aria-label") ===
              desired.action
          ) {
            clock.gesture = now();
          }
        }, { once: true, capture: true });
      }
    });
  }, data);
}

async function main() {
  const scratch = await fs.mkdtemp(path.join(os.tmpdir(), "compiled-lunch-"));
  const host = launch(path.resolve(binary), [
    path.join(scratch, "runtime.sqlite"),
    "0",
  ], /listening on (http:\/\/127\.0\.0\.1:\d+\/)/);
  let delayed;
  let relay;
  const browsers = [];
  try {
    const origin = await host.ready;
    delayed = launch("deno", [
      "run",
      "--frozen",
      "-A",
      "patterns/integration/m0-delay-proxy.cli.ts",
      origin.href,
      "50",
    ], /(http:\/\/127\.0\.0\.1:\d+\/)/);
    relay = forwarding(origin, await delayed.ready);
    await new Promise((resolve) => relay.proxy.listen(0, "127.0.0.1", resolve));
    const gateway = `http://127.0.0.1:${relay.proxy.address().port}`;
    let revision = 0;
    const session = async (role = "writer") => {
      const response = await fetch(new URL(`api/session?role=${role}`, origin));
      assert.equal(response.status, 200);
      const actor = (await response.json()).actor;
      assert.equal(actor.role, role);
      return response.headers.get("Set-Cookie").split(";")[0];
    };
    const event = async (cookie, action, args) => {
      const response = await fetch(new URL("api/event", origin), {
        method: "POST",
        headers: { cookie, "Content-Type": "application/json" },
        body: JSON.stringify({
          id: randomUUID(),
          workload: "lunch_poll",
          action,
          args,
        }),
      });
      assert.equal(response.status, 200, action);
      const receipt = await response.json();
      assert.equal(receipt.revision, ++revision);
    };
    const authors = [];
    for (let index = 0; index < 10; index++) {
      const token = await session();
      authors.push(token);
      await event(token, "join", { name: "Voter " + (index + 1) });
    }
    const cookies = [
      authors[0],
      await session("reader"),
      await session("reader"),
    ];
    const views = await Promise.all(cookies.map(async (cookie) => {
      const browser = await chromium.launch({
        executablePath: process.env.CHROME_PATH,
        proxy: { server: gateway, bypass: "<-loopback>" },
        args: ["--use-mock-keychain", "--password-store=basic"],
      });
      browsers.push(browser);
      const context = await browser.newContext();
      const [name, ...parts] = cookie.split("=");
      await context.addCookies([{
        url: origin.href,
        name,
        value: parts.join("="),
      }]);
      const page = await context.newPage();
      page.setDefaultTimeout(8000);
      await page.goto(origin.href);
      await page.locator('#connection[data-transport="scoped"]').waitFor();
      assert.equal(
        Number(await page.locator("#content").getAttribute("data-revision")),
        revision,
      );
      return page;
    }));
    assert.equal(
      relay.observed.size,
      3,
      "all three scoped feeds must traverse the delay relay",
    );
    assert.ok(cookies.every((cookie) => relay.observed.has(cookie)));
    const templateModes = await Promise.all(
      views.map((page) =>
        page.locator("#content").getAttribute("data-template")
      ),
    );
    assert.deepEqual(templateModes, ["authored", "authored", "authored"]);
    assert.equal(await views[0].locator(".option").count(), 10);
    assert.equal(
      new Set(
        await Promise.all(
          views.map((page) =>
            page.evaluate(async () =>
              (await (await fetch("/api/session")).json()).actor.id
            )
          ),
        ),
      ).size,
      3,
    );
    const results = { cast: [], recast: [] };
    for (let sample = 0; sample < warmup + rounds; sample++) {
      for (const gesture of ["cast", "recast", "reset"]) {
        revision++;
        const red = gesture === "recast";
        const green = gesture === "cast";
        const tally = `${Number(green)} liked · 0 neutral · ${
          Number(red)
        } ruled out`;
        const action = captions[green ? "green" : "red"];
        const winner = green ? "Salad" : "Noodles";
        await Promise.all(views.map((page, index) =>
          arm(page, {
            revision,
            tally,
            action,
            winner,
            author: index === 0,
            pressed: index === 0 && gesture !== "reset" ? action : undefined,
          })
        ));
        await views[0].getByRole("button", { name: action, exact: true }).press(
          "Space",
        );
        const [author, viewerTwo, viewerThree] = await Promise.all(
          views.map((page) =>
            page.evaluate(() =>
              Promise.race([
                globalThis.rowGesture,
                new Promise((_, reject) =>
                  setTimeout(
                    () => reject(new Error("Timed state did not converge")),
                    8000,
                  )
                ),
              ])
            )
          ),
        );
        assert.ok(Number.isFinite(author.gesture));
        if (gesture !== "reset" && sample >= warmup) {
          results[gesture].push({
            revision,
            tally,
            winner,
            localFeedbackMs: author.local === undefined
              ? null
              : author.local - author.gesture,
            acknowledgedMs: author.ack - author.gesture,
            secondViewerMs: viewerTwo.visible - author.gesture,
            convergenceMs:
              Math.max(author.visible, viewerTwo.visible, viewerThree.visible) -
              author.gesture,
          });
        }
      }
    }
    const observed = {};
    for (const [kind, samples] of Object.entries(results)) {
      observed[kind] = {};
      for (
        const field of [
          "localFeedbackMs",
          "acknowledgedMs",
          "secondViewerMs",
          "convergenceMs",
        ]
      ) {
        const present = samples.map((sample) => sample[field]).filter((
          sample,
        ) => sample !== null);
        assert.ok(present.every((sample) => sample >= 0));
        observed[kind][field] = stats(present);
      }
    }
    const evidence = {
      eligibility:
        "local compiled diagnostic, product CFC and reference stable media unqualified",
      condition:
        "50 ms target TCP delay on proxy-to-server socket; file SQLite WAL FULL + fullfsync requested by server",
      scopes:
        "3 separate Chromium browser processes, one writer + two reader sessions, 10 joined voters and 10 options",
      acknowledgement:
        "Saved rendered after HTTP receipt confirmation and reconciliation; not a hardware sync observation",
      comparison: "No matched original current-runtime arm",
      checks: {
        distinctProxiedFeeds: 3,
        templateModes,
        warmup,
        verifiedTurns: 3 * (warmup + rounds),
        displayAssertions: 9 * (warmup + rounds),
      },
      results,
      observed,
    };
    await fs.writeFile(output, JSON.stringify(evidence, null, 2) + "\n");
    console.log(JSON.stringify({ observed, checks: evidence.checks }, null, 2));
  } finally {
    await Promise.all(browsers.map((browser) => browser.close()));
    relay?.proxy.closeAllConnections();
    if (relay) await new Promise((resolve) => relay.proxy.close(resolve));
    if (delayed) {
      delayed.process.stdin.end();
      await delayed.exit;
    }
    if (host.process.exitCode === null) host.process.kill();
    await host.exit;
    await fs.rm(scratch, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
