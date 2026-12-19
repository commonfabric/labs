import { expect } from "@std/expect";
import { chromium } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

/** A model proposes a read whose provider waits for a person. */
function services() {
  const released = Promise.withResolvers<void>();
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (request) => {
      const path = new URL(request.url).pathname;
      if (path === "/tools") {
        return Response.json({
          tools: [{
            name: "review",
            title: "Review",
            description: "Request a review.",
            effect: "read",
            concurrent: false,
            runs_in: "service",
            input_schema: { type: "object" },
            label: { confidentiality: [], integrity: [] },
          }],
        });
      }
      if (path === "/health") return Response.json({ reachable: true });
      if (path === "/v1/chat/completions") {
        await request.text();
        return Response.json({
          id: "chat-1",
          model: "fixture",
          object: "chat.completion",
          created: 1,
          choices: [{
            index: 0,
            finish_reason: "tool_calls",
            message: {
              role: "assistant",
              content: null,
              tool_calls: [{
                id: "review-1",
                type: "function",
                function: { name: "review", arguments: '{"item":"loaves"}' },
              }],
            },
          }],
        });
      }
      if (request.method === "DELETE") {
        released.resolve();
        return new Response(null, { status: 204 });
      }
      if (request.method === "GET") await released.promise;
      return Response.json({ disposition: { state: "pending", on: "person" } });
    },
  );
  return {
    address: `127.0.0.1:${server.addr.port}`,
    async [Symbol.asyncDispose]() {
      released.resolve();
      await server.shutdown();
    },
  };
}

/** Starts the binary with a private home and no executable on its PATH. */
async function harness(home: string, address: string) {
  const binary = Deno.env.get("CF_HARNESS_BINARY");
  if (!binary) {
    throw new Error("Run deno task console-browser-test to build the harness.");
  }
  const ceiling = {
    confidentiality: [[{ user: "did:key:ada" }]],
    integrity: [],
  };
  const file = (name: string, body: object) =>
    Deno.writeTextFile(`${home}/${name}.json`, JSON.stringify(body), {
      mode: 0o600,
    });
  await file("configuration", {
    gateways: {
      local: {
        adapter: "openai-compatible",
        format: "chat-completions",
        address: "http://" + address,
        service: ceiling,
        credential: {
          kind: "api-key",
          variable: "MODEL_KEY",
          owner: "fixture",
        },
        models: { fixture: {} },
        stream: false,
      },
    },
    destinations: { open_internet: ceiling, tool_endpoint: ceiling },
    connections: {
      socket: { viewer: {}, private: { default_label: ceiling } },
    },
  });
  await file("profiles", {
    profiles: {
      main: {
        model: { gateway: "local", model: "fixture" },
        limits: {
          model_requests: 5,
          tool_calls: 5,
          elapsed_ms: 120000,
          output_bytes: 1048576,
          model_attempts: 1,
        },
        ceiling,
        enforcement: "enforce-strict",
        context_replacement: { when: "never" },
        mounts: [{ source: home, target: "/workspace", writable: false }],
        working_directory: "/workspace",
        network: { posture: "none" },
        providers: [{
          name: "bakery",
          source: {
            tool_endpoint: {
              connect: { loopback: address },
              secret: { value: "fixture" },
              caller: {},
            },
          },
          trust: "mediator",
          required: true,
          tools: ["review"],
        }],
      },
    },
  });
  const child = new Deno.Command(binary, {
    args: ["serve", "--console", "--home", home],
    clearEnv: true,
    env: { MODEL_KEY: "test", PATH: "" },
    stderr: "piped",
  }).spawn();
  let errors = "";
  for await (const chunk of child.stderr.pipeThrough(new TextDecoderStream())) {
    errors += chunk;
    const match = errors.match(
      /cf-harness: console (http:\/\/127\.0\.0\.1:\d+\/)\n/,
    );
    if (match) {
      return {
        url: match[1],
        async [Symbol.asyncDispose]() {
          child.kill("SIGTERM");
          await child.status;
        },
      };
    }
  }
  await child.status;
  throw new Error(errors || "Harness stopped before serving the console.");
}

describe("The console served by cf-harness", () => {
  it("T-RUN-10 shows live events, pending approval, cancellation and ceiling-filtered replay", async () => {
    const home = await Deno.makeTempDir({ dir: "/tmp", prefix: "h14-" });
    const browser = await chromium.launch({
      channel: "chrome",
      headless: true,
      args: ["--use-mock-keychain", "--password-store=basic"],
    });
    try {
      await using fixture = services();
      await using server = await harness(home, fixture.address);
      const page = await browser.newPage();
      const received: string[] = [];
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      page.on(
        "websocket",
        (socket) =>
          socket.on(
            "framereceived",
            ({ payload }) => received.push(String(payload)),
          ),
      );
      const button = (name: string) => page.getByRole("button", { name });
      const connect = async (entry: string, key = "", owner = "") => {
        await page.goto(server.url);
        await page.locator("#secret").fill(
          await Deno.readTextFile(`${home}/serve.sock.${entry}.secret`),
        );
        await page.locator("#keys").fill(key);
        await page.locator("#owner").fill(owner);
        await button("Connect").click();
        await button("Open session").waitFor();
      };
      const turn = async (text: string) => {
        await button("Open session").click();
        await page.getByText(/session-opened/).first().waitFor();
        await page.locator("#prompt").fill(text);
        await button("Start turn").click();
      };
      try {
        await connect("viewer");
        await turn("Read the <b>order</b>");
        await page.getByText("context · Read the <b>order</b>", { exact: true })
          .first().waitFor();
        await button("Approvals").click();
        await page.locator("#pending").getByText(/Needs approval/).waitFor();
        expect(await page.locator("#pending").innerText()).toContain("loaves");
        await page.locator("#prompt").fill("Also check the date");
        await button("Send message").click();
        await button("Prompts").click();
        await page.locator("#parts").getByText(/Also check the date/).waitFor();
        await button("Cancel run").click();
        await button("Timeline").click();
        await page.getByText(/run-cancelled/).first().waitFor();
        expect(await page.locator("#pending").textContent()).toBe("");
        await connect("private");
        await turn("private material");
        await page.getByText(/Content withheld/).first().waitFor();
        await button("Cancel run").click();
        await page.getByText(/run-cancelled/).first().waitFor();
        const key = await page.locator("#key").inputValue();
        await connect("viewer", key);
        await page.getByText(/Content withheld/).first().waitFor();
        expect(await page.locator("#sessions button").count()).toBe(1);
        expect(received.join("")).not.toContain("private material");
        await connect("viewer", key, "did:key:ada");
        await button("Prompts").click();
        await page.locator("#parts").getByText(/private material/).waitFor();
        expect(errors).toEqual([]);
      } catch (error) {
        console.error(await page.locator("body").innerText());
        throw error;
      }
    } finally {
      await browser.close();
      await Deno.remove(home, { recursive: true });
    }
  });
});
