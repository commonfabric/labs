import { savedDevice } from "../../lib-shell/test/device.fixture.ts";
import { expect } from "@std/expect";

import {
  DeviceIdentity,
  hostChannel,
  hostProofBytes,
} from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  decodeSpaceMessage,
  encodeSpaceMessage,
  spaceReviewSigningBytes,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  decodeDelegation,
  SigningKey,
  verifyChain,
  verifyPrincipalSignature,
} from "../../row-client/src/identity/mod.ts";
import { openExternalUrl } from "../src/row/location.ts";
import {
  bootRowShell,
  consumeRowJoin,
  type InvitationClient,
  readLocation,
  rowLocation,
  showUnconfirmed,
} from "../src/row/mod.ts";
import { installGlobals } from "./browser-globals.ts";

const space = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";
const address = "cf://server.invalid/" + space + "/~space";
const origin = "https://host.invalid";
const invitationId = "05".repeat(16);
const link = "https://shell.invalid/join?address=" +
  encodeURIComponent(address) + "&invite=" + invitationId;
const secret = new Uint8Array(24).fill(0xab);
const fragment = secret.toBase64({ alphabet: "base64url", omitPadding: true });

/** A browser control with independent trusted and synthetic click paths. */
class Control {
  textContent = "";
  open = false;
  style = {};
  children: Control[] = [];
  parentNode?: Control;
  disabled = false;
  onclick?: (e: { isTrusted: boolean }) => void;

  append(...children: Control[]) {
    for (const child of children) {
      child.parentNode = this;
      this.children.push(child);
    }
  }

  replaceChildren(...children: Control[]) {
    this.children = [];
    this.append(...children);
  }

  showModal() {
    this.open = true;
  }

  close() {
    this.open = false;
  }

  remove() {
    this.parentNode = undefined;
  }

  querySelector() {
    return null;
  }
}

/** Installs a top-level shell document and a single replaceable history entry. */
function browser(href = "https://shell.invalid/") {
  const body = new Control();
  const location = new URL(href);
  const entries = [location.href];
  const writes: unknown[] = [];
  const requests: unknown[] = [];
  const logs: unknown[] = [];
  const shown = Promise.withResolvers<Control>();
  const activation = { isActive: true };
  const view = {
    navigator: { userActivation: activation },
    addEventListener() {},
    removeEventListener() {},
  };
  const observe = class {
    observe(dialog: Control) {
      shown.resolve(dialog);
    }
    disconnect() {}
    takeRecords() {
      return [];
    }
  };
  const restore = installGlobals({
    self: view,
    top: view,
    location,
    MutationObserver: observe,
    navigator: view.navigator,
    document: {
      body,
      hasFocus: () => true,
      createElement: () => new Control(),
      defaultView: view,
    },
    history: {
      replaceState(state: unknown, _title: string, url: string) {
        writes.push(state, url);
        location.href = url;
        entries[0] = location.href;
      },
    },
    localStorage: { setItem: (...args: unknown[]) => writes.push(args) },
    sessionStorage: { setItem: (...args: unknown[]) => writes.push(args) },
    console: {
      log: (...args: unknown[]) => logs.push(args),
      error: (...args: unknown[]) => logs.push(args),
      warn: (...args: unknown[]) => logs.push(args),
    },
    fetch: (...args: unknown[]) => requests.push(args),
    WebSocket: class {
      constructor(...args: unknown[]) {
        requests.push(args);
      }
    },
  });
  return {
    body,
    location,
    entries,
    writes,
    requests,
    logs,
    activation,
    shown: shown.promise,
    [Symbol.dispose]: restore,
  };
}

/** Links the shell and exposes only the authenticator prompt count and public records. */
async function linked(now = () => BigInt(Date.now())) {
  const root = new SigningKey(new Uint8Array(32).fill(67));
  let prompts = 0;
  const storage = { getItem: () => null, removeItem: () => {} };
  const records: Bytes[] = [];
  const prompt = () => {
    prompts++;
    return Promise.resolve(root);
  };
  const record = (_verb: string, statement: Bytes) => {
    records.push(statement);
    return Promise.resolve();
  };
  const expires = now() + 60_000n;
  const device = await DeviceIdentity.link(
    storage,
    prompt,
    expires,
    record,
    now,
  );
  return {
    device,
    prompt,
    record,
    expires,
    records,
    get prompts() {
      return prompts;
    },
    seed: (await savedDevice(storage)).deviceSeed.toHex(),
  };
}

/** Records argument copies at the transport boundary before the shell clears them. */
function invitations() {
  const wire: unknown[] = [];
  const buffers: Bytes[] = [];
  const terms = {
    note: "Welcome",
    role: "reader",
    issuer: space,
    expires: 1234n,
    rootLineage: "abcd",
  };
  const client: InvitationClient = {
    preview(request) {
      buffers.push(request.arguments.secret);
      wire.push(structuredClone(request));
      return Promise.resolve(terms);
    },
    join(request) {
      buffers.push(request.arguments.secret);
      wire.push(structuredClone(request));
      return Promise.resolve();
    },
  };
  return { wire, buffers, terms, client };
}

describe("Row shell browser", () => {
  it("hands mail and telephone links to the device and opens web links in isolated tabs", () => {
    const tabs: string[][] = [];
    const device: string[] = [];
    const browser = {
      open: (...args: string[]) => tabs.push(args),
      location: { assign: (url: string | URL) => device.push(String(url)) },
    };
    for (
      const url of [
        "mailto:team@example.org",
        "TEL:+15550123",
        "http://example.org/",
        "https://example.org/",
        "file:///bad",
      ]
    ) openExternalUrl(url, browser);
    expect(device).toEqual(["mailto:team@example.org", "TEL:+15550123"]);
    expect(tabs).toEqual([
      ["http://example.org/", "_blank", "noopener,noreferrer"],
      ["https://example.org/", "_blank", "noopener,noreferrer"],
    ]);
  });

  it("accepts navigation and returns only a confirmed, scoped delegation to a proven host key (T-IDENT-9)", async () => {
    let now = BigInt(Date.now());
    const identity = await linked(() => now);
    using page = browser();
    const visits: string[] = [];
    const bindings = {
      ...identity,
      lifetimeMs: 10_000n,
      navigate: (value: string) => visits.push(value),
    };
    const host = hostChannel(origin, bindings);
    const navigate = { kind: "navigate", address };
    expect(await host.receive(navigate)).toEqual({ kind: "accepted" });
    const external = new SigningKey();
    const request = {
      kind: "delegate",
      space,
      delegate: external.did,
      proof: external.sign(hostProofBytes(host.challenge, origin, space)),
    };
    for (
      const message of [
        null,
        { kind: "read", field: "deviceSeed" },
        { ...navigate, address: address + "#secret" },
        { ...navigate, evidence: "fake" },
        { ...request, confirmed: true },
        { ...request, privateKey: "x" },
        ...[
          "review",
          "nonce",
          "confirm",
          "key",
          "token",
          "session",
          "root",
          "sign",
          "event",
          "credential",
        ].map((kind) => ({ kind })),
      ]
    ) expect(await host.receive(message)).toEqual({ kind: "refused" });
    expect(visits).toEqual([address]);
    expect(await hostChannel(origin, bindings).receive(request)).toEqual({
      kind: "refused",
    });
    now += 15_000n;
    const pending = host.receive(request);
    const modal = await page.shown;
    expect(modal.children[1].textContent).toContain(origin);
    expect(modal.children[1].textContent).toContain(space.slice(-10));
    expect(modal.children[1].textContent).toContain("10 seconds");
    expect(modal.children[1].textContent).not.toContain("did:peer:");
    const confirm = modal.children[3];
    confirm.onclick!({ isTrusted: false });
    page.activation.isActive = false;
    confirm.onclick!({ isTrusted: true });
    expect(modal.open).toBe(true);
    expect(identity.prompts).toBe(1);
    expect(identity.records).toHaveLength(1);
    page.activation.isActive = true;
    now += 15_000n;
    confirm.onclick!({ isTrusted: true });
    const reply = await pending;
    if (reply.kind !== "delegation") throw new Error("Expected a delegation");
    expect(reply).toEqual({
      kind: "delegation",
      statement: identity.records[1],
    });
    expect(reply.statement.toHex().includes(identity.seed)).toBe(false);
    expect(reply.statement.toHex().includes("43".repeat(32))).toBe(false);
    const link = decodeDelegation(reply.statement);
    expect(link.issuer).toBe(identity.device.principal);
    expect(link.notBefore).toBe(now);
    expect(link.expires).toBe(now + 10_000n);
    const checked = verifyChain(
      [link],
      external.did,
      undefined,
      now,
      () => false,
    );
    expect(checked.actsFor).toBe(true);
    expect(checked.scope).toEqual({
      spaces: [space],
      role: "reader",
      verbs: [],
      reads: undefined,
      further: false,
    });
    expect(identity.prompts).toBe(2);
    expect(await host.receive(request)).toEqual({ kind: "refused" });
  });

  it("binds a trusted shell gesture to the original space arguments and nonce (SPACE-25)", async () => {
    const identity = await linked();
    using page = browser();
    const args = Uint8Array.of(3, 4, 5);
    const action = {
      space: "12".repeat(32),
      verbId: 2 as const,
      arguments: args,
      requestId: 17,
    };
    const reply = {
      kind: "nonce" as const,
      requestId: 17,
      seq: 1n,
      nonce: "ab".repeat(32),
      expiresAtMs: identity.expires,
    };
    const review = identity.device.reviewSpace(
      action,
      (_verb, bytes) => "Revoke " + bytes.toHex(),
      (request) => {
        expect(decodeSpaceMessage(encodeSpaceMessage(request))).toEqual({
          kind: "review",
          space: action.space,
          verbId: 2,
          requestId: 17,
        });
        return Promise.resolve(reply);
      },
    );
    args.fill(0);
    const modal = await page.shown;
    expect(modal.children[1].textContent).toContain("Revoke 030405");
    modal.children[3].onclick!({ isTrusted: false });
    expect(modal.open).toBe(true);
    modal.children[3].onclick!({ isTrusted: true });
    const result = await review;
    expect(result.arguments.toHex()).toBe("030405");
    const signed = result.evidence.slice(0, -5261);
    const gestureTimeMs = new DataView(signed.buffer).getBigUint64(
      signed.length - 9,
      true,
    );
    expect(signed).toEqual(
      spaceReviewSigningBytes({
        ...action,
        arguments: result.arguments,
        nonce: reply.nonce,
        gestureTimeMs,
        surface: "shell",
      }),
    );
    expect(
      verifyPrincipalSignature(
        decodeDelegation(identity.records[0]).delegate,
        signed,
        result.evidence.slice(-5261),
      ),
    ).toBe(true);
    expect(identity.prompts).toBe(1);
    for (
      const invalid of [{ ...reply, requestId: 1 }, {
        ...reply,
        expiresAtMs: 0n,
      }]
    ) {
      await expect(
        identity.device.reviewSpace(
          action,
          () => "Revoke",
          () => Promise.resolve(invalid),
        ),
      ).rejects.toThrow("Invalid review");
    }
  });

  it("signs template evidence only after the shell confirmation (CLIENT-65)", async () => {
    const { device, records } = await linked();
    using page = browser();
    const pending = device.reviewPattern(() =>
      Promise.resolve({
        plan_hash: "plan",
        template_hash: "template",
        action_node: "Publish",
        instance: "item",
        owning_row: "row",
        positions: { space: 1 },
        disclosed_bindings: { title: "Report" },
        inputs: [],
        nonce: "single-use",
      })
    );
    const modal = await page.shown;
    const approve = modal.children[2];
    approve.onclick!({ isTrusted: false });
    expect(modal.open).toBe(true);
    approve.onclick!({ isTrusted: true });
    const { payload, signature } = await pending;
    expect(JSON.parse(payload).nonce).toBe("single-use");
    expect(
      verifyPrincipalSignature(
        decodeDelegation(records[0]).delegate,
        new TextEncoder().encode("cf-gesture\n" + payload),
        Uint8Array.from(signature),
      ),
    ).toBe(true);
  });

  it("scrubs the fragment before startup and sends nothing until a trusted click (T-SHARE-5)", async () => {
    using page = browser(link + "#" + fragment);
    const { client, wire, buffers } = invitations();
    const boot = bootRowShell(client, () => {
      throw new Error("Unexpected runtime startup");
    });
    expect(page.location.hash).toBe("");
    expect(page.entries).toEqual(["https://shell.invalid/join"]);
    expect(page.location.href).toBe(page.entries[0]);
    await boot;
    const join = page.body.children[3];
    await join.onclick!({ isTrusted: false });
    expect(wire).toEqual([]);
    expect(page.requests).toEqual([]);
    await join.onclick!({ isTrusted: true });
    expect(wire).toEqual([{
      address,
      arguments: { invitationId, secret },
    }]);
    expect(buffers[0]).toEqual(new Uint8Array(secret.length));
    expect(page.logs).toEqual([]);
    expect(page.writes).toEqual([null, page.location.href]);
    expect(page.requests).toEqual([]);
  });

  it("previews explicitly and clears the secret even if redemption fails (T-SHARE-5)", async () => {
    using page = browser(link + "#" + fragment);
    const { client, wire, buffers, terms } = invitations();
    const join = consumeRowJoin({
      ...client,
      join: () => Promise.reject(new Error(fragment)),
    })!;
    expect(page.location.hash).toBe("");
    expect(await join.preview()).toEqual(terms);
    expect(wire).toEqual([{
      view: "invitation",
      address,
      arguments: { invitationId, secret },
    }]);
    await expect(join.join()).rejects.toThrow("Invitation unavailable");
    expect(buffers[0]).toEqual(new Uint8Array(secret.length));
    await expect(join.join()).rejects.toThrow("Invitation unavailable");
    expect(page.logs).toEqual([]);
  });

  it("refuses path, query, duplicate and short secrets without starting a session", () => {
    for (
      const url of [
        link + "&secret=" + fragment,
        link + "&secret=" + fragment + "#" + fragment,
        link + "#AAAA",
        link.replace("/join?", "/join/" + fragment + "?"),
      ]
    ) {
      using page = browser(url);
      const { wire, client } = invitations();
      expect(() => consumeRowJoin(client)).toThrow();
      expect(page.location.href).toBe("https://shell.invalid/join");
      expect(wire).toEqual([]);
      expect(page.location.hash).toBe("");
    }
  });

  it("round-trips one canonical address beside panel and embedding state (ADDR-21)", () => {
    const state = {
      address: address + "/a%2Fb",
      panel: "history" as const,
      embed: true,
    };
    const url = rowLocation(new URL(link + "#" + fragment), state);
    expect(url.pathname).toBe(
      "/.embed/" + encodeURIComponent(state.address),
    );
    const direct = rowLocation(url, { ...state, embed: false });
    expect(direct.pathname).toBe("/" + encodeURIComponent(state.address));
    expect(readLocation(direct)).toEqual({ ...state, embed: false });
    expect(url.search).toBe("?panel=history");
    expect(url.hash).toBe("");
    expect(readLocation(url)).toEqual(state);
    expect(() => readLocation(new URL(url.href + "&secret=x"))).toThrow();
    expect(() => rowLocation(url, { ...state, address: address + "#secret" }))
      .toThrow();
    expect(() =>
      rowLocation(url, {
        ...state,
        address: address.replace("server", "SERVER"),
      })
    ).toThrow();
  });

  it("lists each unsaved action before a trusted reload choice (T-CONN-10)", () => {
    using page = browser();
    let reloads = 0;
    const actions = ["e1", "e2", "e3"].map((clientEventId) => ({
      clientEventId,
      label: "Save",
      space: "aa",
      instance: "bb",
    }));
    showUnconfirmed(actions, () => reloads++);
    const dialog = page.body.children[0];
    expect(dialog.children[1].children.map((item) => item.textContent)).toEqual(
      actions.map(({ clientEventId }) => "Save · aa · bb · " + clientEventId),
    );
    dialog.children[2].onclick!({ isTrusted: false });
    expect(reloads).toBe(0);
    dialog.children[2].onclick!({ isTrusted: true });
    expect(reloads).toBe(1);
  });
});
