import { expect } from "@std/expect";

import {
  decodeClientMessage,
  decodeControl,
  decodeDescription,
  decodeOutcomeQuery,
  decodeResolution,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  encodeSettled,
  type EventMessage,
  FrameReader,
  FrameWriter,
  type Open,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  decodeDelegation,
  decodeScope,
  didFromDigest,
  fullScope,
  issueDelegation,
  revokes,
  SigningKey,
  signRevocation,
  verifyChain,
  verifyPrincipalSignature,
} from "../../../row-client/src/identity/mod.ts";
import { verifyAgentSession } from "./delegation.ts";
import { connectRowAdapter, deriveToolCallEventId } from "./mod.ts";

describe("delegation", () => {
  const lineage = new Uint8Array(32).fill(6);
  const space = new Uint8Array(32).fill(7);
  const spaceDid = didFromDigest(space);

  /** Issues a short-lived signed chain with one space and two verbs. */
  function grant() {
    const issuer = new SigningKey(),
      middle = new SigningKey(),
      key = new SigningKey();
    const times = {
      notBefore: BigInt(Date.now() - 1000),
      expires: BigInt(Date.now() + 60000),
    };
    const first = issueDelegation(issuer, {
      kind: "acts-for",
      delegate: middle.did,
      scope: { ...fullScope, spaces: [spaceDid] },
      ...times,
    });
    const last = issueDelegation(middle, {
      kind: "acts-for",
      delegate: key.did,
      scope: {
        ...first.scope,
        role: "writer",
        verbs: [[lineage, "edit"], [lineage, "publish"]],
        reads: [issuer.did],
        further: false,
      },
      ...times,
    });
    return { issuer, middle, key, first, last, delegationChain: [first, last] };
  }

  it("checks signatures, link order, signer, expiry and every narrowing before connecting", () => {
    const { key, issuer, middle, first, last } = grant();
    const verify = (
      delegationChain: typeof first[],
      readBound: string[] = [],
    ) => verifyAgentSession({ key, delegationChain, readBound }, [issuer.did]);
    const authority = verify([first, last]);
    expect(authority.issuer).toBe(issuer.did);
    expect(authority.scope).toEqual({ ...last.scope, reads: [] });
    expect(authority.delegationIds).toEqual([
      first.id.toHex(),
      last.id.toHex(),
    ]);
    const changed = issueDelegation(middle, {
      kind: "acts-for",
      delegate: key.did,
      notBefore: first.notBefore,
      expires: first.expires,
      scope: fullScope,
    });
    const expired = issueDelegation(issuer, {
      kind: "acts-for",
      delegate: key.did,
      notBefore: 0n,
      expires: 1n,
      scope: fullScope,
    });
    const represents = issueDelegation(issuer, {
      kind: "represents",
      delegate: key.did,
      notBefore: 0n,
      expires: first.expires,
      scope: fullScope,
    });
    const reviewed = issueDelegation(issuer, {
      kind: "acts-for",
      delegate: key.did,
      notBefore: 0n,
      expires: first.expires,
      scope: { ...fullScope, verbs: [[lineage, "grant"]] },
    });
    for (
      const links of [
        [first],
        [last, first],
        [first, changed],
        [expired],
        [represents],
        [reviewed],
        [first, {
          ...last,
          signature: last.signature.with(0, last.signature[0] ^ 1),
        }],
      ]
    ) {
      expect(() => verify(links)).toThrow();
    }
    expect(() => verify([first, last], [middle.did])).toThrow();
    expect(() => verifyAgentSession({ key, readBound: [issuer.did] }, []))
      .toThrow("ceiling");
  });

  it("fails closed for revoked IDs, revoked delegates and unknown local authority", () => {
    const { issuer, key, first, delegationChain } = grant();
    for (const target of [first.id, first.delegate]) {
      const record = signRevocation(issuer, issuer.did, target);
      expect(() =>
        verifyAgentSession({
          key,
          delegationChain,
          readBound: [],
          revoked: (link) => revokes(record, link),
        }, [])
      ).toThrow();
    }
    expect(() =>
      verifyAgentSession({
        key,
        delegationChain,
        readBound: [],
        revoked: () => undefined,
      }, [])
    ).toThrow();
  });

  it("presents the signed chain and bound, holds proposals and never repeats hidden results", async () => {
    const { key, issuer, delegationChain, middle, first } = grant();
    const server = new SigningKey();
    const instanceId = "44".repeat(32), planHash = "55".repeat(32);
    const challenge = crypto.getRandomValues(new Uint8Array(16));
    const text = new TextEncoder();
    const empty = new Uint8Array();
    const events: EventMessage[] = [];
    const rowId = new Uint8Array(32).fill(9);
    let opened: Open | undefined;
    let seq = 0n;
    const work = {
      rowsReturned: false,
      changesSinceRead: false,
      relationsScanned: [],
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    };
    const entry = {
      kind: "verb",
      parameters: [],
      effects: ["write"],
      work,
      needsPerson: false,
      callable: "meets",
      requirements: ["writer"],
      event: { kind: "record", fields: [] },
      result: { kind: "scalar", name: "unit" },
    } as const;

    // A signed CRAB peer exercises scoped Open independently of the native
    // fixture's principal-only deployment.
    const peer = Deno.serve({
      hostname: "127.0.0.1",
      port: 0,
      onListen: () => {},
    }, (request) => {
      const { host, pathname } = new URL(request.url);
      if (pathname === "/.well-known/cf-server") {
        const body = { identity: server.did, socket: "/socket" };
        const signature = server.sign(
          text.encode(
            "cf-row/description\0" + host + "\0" + JSON.stringify(body),
          ),
        );
        return Response.json({ ...body, signature: signature.toHex() });
      }
      const { socket, response } = Deno.upgradeWebSocket(request, {
        protocol: "cf-row-v1",
      });
      socket.binaryType = "arraybuffer";
      socket.onopen = () =>
        socket.send(
          encodeControl({
            kind: "challenge",
            nonce: challenge,
            identity: server.did,
            time: BigInt(Date.now()),
            offers: ["base"],
            requires: ["base"],
          }),
        );
      socket.onmessage = ({ data }) => {
        const bytes = new Uint8Array(data);
        if (bytes[5] === 14) {
          const open = decodeControl(bytes);
          if (open.kind !== "open") throw new Error("Missing Open");
          seq = 0n;
          opened = open;
          const principal = open.signingKey;
          const serverSignature = server.sign(
            Uint8Array.of(
              ...text.encode("cf-row/welcome\0"),
              ...open.clientNonce,
              ...text.encode(principal),
            ),
          );
          socket.send(
            encodeControl({
              kind: "welcome",
              principal,
              serverSignature,
              expires: BigInt(Date.now() + 60000),
              renewalNonce: challenge,
              retryWindowMs: 60000n,
              limits: { message: 65536, window: 50, eventsPerSecond: 10 },
              token: space,
            }),
          );
          return;
        }
        if (bytes[5] === 20) {
          const request = decodeResolution(bytes);
          if (request.kind !== "resolve") throw new Error();
          expect(["orders", "~space"]).toContain(
            request.address.split("/").at(-1),
          );
          socket.send(encodeResolution({
            kind: "resolved",
            requestId: request.requestId,
            seq: ++seq,
            result: {
              kind: "found",
              space: space.toHex(),
              entity: instanceId,
              canonical: "cf://" + host + "/" + spaceDid + "/cfrow1:" +
                instanceId,
              target: {
                kind: "instance",
                plan: planHash,
                lineage: lineage.toHex(),
              },
            },
          }));
          return;
        }
        if (bytes[5] === 24) {
          const query = decodeOutcomeQuery(bytes);
          expect(query.clientEventId).toBe(events[2].clientEventId);
          socket.send(
            encodeSettled({
              kind: "settled",
              requestId: query.requestId,
              seq: ++seq,
              state: {
                kind: "found",
                outcome: {
                  kind: "undisclosed",
                  generation: 1n,
                  clientEventId: query.clientEventId,
                },
              },
            }),
          );
          return;
        }
        if (bytes[5] === 22) {
          const { requestId } = decodeDescription(bytes);
          socket.send(
            encodeDescription({
              kind: "described",
              requestId,
              seq: ++seq,
              planHash,
              lineage: lineage.toHex(),
              exports: [
                {
                  ...entry,
                  id: 2,
                  name: "edit",
                  event: {
                    kind: "record",
                    fields: [
                      {
                        id: 1,
                        name: "row",
                        type: { kind: "reference", rowType: 3 },
                        label: "dynamic",
                        optional: true,
                      },
                    ],
                  },
                },
                {
                  ...entry,
                  id: 3,
                  name: "publish",
                  requirements: ["reviewed"],
                },
                { ...entry, id: 4, name: "other" },
                {
                  ...entry,
                  id: 5,
                  name: "name",
                  event: {
                    kind: "record",
                    fields: [
                      {
                        id: 1,
                        name: "name",
                        optional: false,
                        label: "public",
                        type: { kind: "scalar", name: "string" },
                      },
                      {
                        id: 2,
                        name: "instance",
                        optional: false,
                        label: "public",
                        type: { kind: "scalar", name: "bytes" },
                      },
                    ],
                  },
                },
                {
                  id: 1,
                  name: "items",
                  kind: "view",
                  parameters: [],
                  effects: ["read"],
                  requirements: [],
                  rows: { kind: "record", fields: [] },
                  work,
                },
              ],
            }),
          );
          return;
        }
        const message = decodeClientMessage(bytes);
        if (message.kind === "save") {
          expect(message.condition).toEqual({
            kind: "expectedRevision",
            revision: 9n,
          });
          expect(message.clientEventId).toBe(
            deriveToolCallEventId("save", 1).toHex(),
          );
          expect(message.bundle.modules.get("main.ts")).toEqual(
            text.encode("export default 1;"),
          );
          socket.send(encodeMessage({
            kind: "saved",
            seq: ++seq,
            requestId: message.requestId,
            clientEventId: message.clientEventId,
            result: {
              kind: "accepted",
              planHash,
              subPlanHashes: [],
              lock: empty,
              diagnostics: [],
              outcome: {
                kind: "committed",
                requestId: message.requestId,
                generation: 1n,
                positions: { space: 4n },
                minted: [],
                result: { kind: "value", value: { kind: "unit" } },
              },
            },
          }));
          return;
        }
        if (message.kind === "subscribe") {
          const ids = new FrameWriter("payload");
          ids.u32(message.subId);
          ids.bytes(Uint8Array.fromHex(instanceId));
          ids.bytes(Uint8Array.fromHex(planHash));
          ids.u32(1);
          ids.bool(false);
          const rows = new FrameWriter("payload");
          for (const n of [0, 1, 1, 0, 2]) rows.u32(n);
          rows.u8(3);
          rows.u32(0);
          rows.blob(Uint8Array.of(1));
          rows.u8(1);
          rows.bytes(rowId);
          rows.u32(0);
          socket.send(
            encodeMessage({
              kind: "first",
              seq: ++seq,
              subId: message.subId,
              requestId: message.requestId,
              positions: { space: 1n },
              plans: new Uint8Array(4),
              identifiers: ids.finish(),
              labels: empty,
              rows: rows.finish(),
              supportRows: empty,
            }),
          );
        } else if (message.kind === "event") {
          events.push(message);
          if (events.length === 3) return;
          const meta = { generation: 1n, clientEventId: message.clientEventId };
          socket.send(
            encodeMessage({
              kind: "frame",
              seq: ++seq,
              plans: empty,
              identifiers: empty,
              labels: empty,
              deltas: [],
              outcomes: [
                events.length === 1 ? { ...meta, kind: "undisclosed" } : {
                  ...meta,
                  kind: "committed",
                  result: { kind: "withheld" },
                  positions: { space: 3n },
                  minted: [],
                },
              ],
            }),
          );
        }
      };
      return response;
    });
    const host = "127.0.0.1:" + peer.addr.port;
    const proposalDirectory = await Deno.makeTempDir();
    let revoked = false;
    let restricted = true;
    try {
      const adapter = await connectRowAdapter(
        "http://" + host,
        {
          key,
          delegationChain,
          readBound: [],
          revoked: () => revoked,
          directory: { space: spaceDid, entity: "orders" },
          proposalDirectory,
          timeoutMs: 500,
        },
        server.did,
        {
          ceiling: [issuer.did],
          label: () => ({}),
          resolveClass: () =>
            restricted ? { confidentiality: [issuer.did] } : {},
        },
      );
      try {
        if (!opened?.scope) throw new Error("Missing scoped Open");
        expect(opened.clientKind).toBe("row");
        expect(
          verifyPrincipalSignature(
            key.did,
            Uint8Array.of(
              ...text.encode("cf-row/open\0"),
              ...challenge,
              ...text.encode(server.did + host),
            ),
            opened.signature,
          ),
        ).toBe(true);
        const verified = verifyChain(
          opened.chain.map(decodeDelegation),
          opened.signingKey,
          decodeScope(opened.scope),
          BigInt(Date.now()),
          () => false,
        );
        expect(verified.principal).toBe(key.did);
        expect(verified.issuer).toBe(issuer.did);
        expect(verified.scope.reads).toEqual([]);
        expect(adapter.principal).toBe(key.did);
        expect(adapter.discover().verbs.map((v) => v.name)).toEqual([
          "edit",
          "publish",
        ]);
        await expect(adapter.readTool("items")).rejects.toThrow("Opaque");
        const address = "cf://" + host + "/" + spaceDid + "/cfrow1:" +
          rowId.toHex();
        await expect(adapter.callTool("edit", { row: address }, "r", 0)).rejects
          .toThrow("Unknown row reference");
        restricted = false;
        const read = await adapter.readTool("items");
        const row = read.value.edits[0].handle;
        expect(row).not.toBe(rowId.toHex());
        await expect(adapter.callTool("other", {}, "r", 1)).rejects.toThrow(
          "Unknown",
        );
        await expect(adapter.callTool("edit", { evidence: "copied" }, "r", 1))
          .rejects.toThrow();
        expect((await adapter.callTool("publish", {}, "r", 2)).status).toBe(
          "ProposalRequired",
        );
        expect(adapter.proposals()).toHaveLength(1);
        expect(adapter.proposals()[0].evidence).toBeUndefined();
        expect(events).toHaveLength(0);
        for (
          const [ordinal, status] of [[3, "undisclosed"], [
            4,
            "withheld",
          ]] as const
        ) {
          const send = () =>
            adapter.callTool(
              "edit",
              { row: ordinal === 3 ? row : address },
              "r",
              ordinal,
            );
          const receipt = await send();
          expect(receipt.status).toBe(status);
          expect(await send()).toEqual(receipt);
          expect(events.at(-1)?.clientEventId).toBe(
            deriveToolCallEventId("r", ordinal).toHex(),
          );
        }
        expect(events).toHaveLength(2);
        expect(events.every((e) => e.evidence === undefined)).toBe(true);
        expect(events[0].arguments).toEqual(events[1].arguments);
        const args = new FrameReader(events[0].arguments, "payload");
        expect([args.u32(), args.u32(), args.u8(), args.bytes(32)]).toEqual([
          1,
          1,
          22,
          rowId,
        ]);
        args.end();
        const unsettled = await adapter.callTool("edit", {}, "r", 6);
        expect(unsettled.status).toBe("unsettled");
        expect((await adapter.outcome("edit", "r", 6)).status).toBe(
          "undisclosed",
        );
        expect((await adapter.callTool("edit", {}, "r", 6)).status).toBe(
          "undisclosed",
        );
        expect(events).toHaveLength(3);
        expect(Array.from(Deno.readDirSync(adapter.proposalDirectory)))
          .toHaveLength(1);
        adapter.beginTurn();
        await expect(adapter.callTool("edit", { row }, "r", 5)).rejects.toThrow(
          "Unknown row reference",
        );
        await expect(
          adapter.save(
            { entry: "main.ts", modules: new Map() },
            { kind: "first" },
            "save",
            0,
          ),
        ).rejects.toThrow("owner scope");
        revoked = true;
        await expect(adapter.callTool("edit", {}, "r", 5)).rejects.toThrow(
          "authority",
        );
        expect(events).toHaveLength(3);
      } finally {
        await adapter.close();
      }
      const reopened = await connectRowAdapter(
        "http://" + host,
        {
          key,
          delegationChain,
          directory: { space: spaceDid, entity: "orders" },
          readBound: [],
          proposalDirectory,
        },
        server.did,
        { ceiling: [issuer.did], label: () => ({}) },
      );
      try {
        await expect(reopened.readTool("items")).rejects.toThrow("Opaque");
        expect(reopened.proposals()[0].clientEventId).toBe(
          deriveToolCallEventId("r", 2).toHex(),
        );
        expect((await reopened.outcome("edit", "r", 6)).status).toBe(
          "undisclosed",
        );
        expect(events).toHaveLength(3);
      } finally {
        await reopened.close();
      }
      const admin = await connectRowAdapter(
        "http://" + host,
        {
          key: middle,
          delegationChain: [first],
          directory: { space: spaceDid, entity: "~space" },
          proposalDirectory,
        },
        server.did,
        { ceiling: [], label: () => ({}) },
      );
      try {
        const result = await admin.save(
          {
            entry: "main.ts",
            modules: new Map([["main.ts", text.encode("export default 1;")]]),
          },
          { kind: "expectedRevision", revision: 9n },
          "save",
          1,
        );
        expect(result.value.result.kind).toBe("accepted");
        expect(
          (await admin.callTool(
            "name",
            { name: "orders", instance: [...rowId] },
            "bind",
            2,
          )).status,
        ).toBe("withheld");
        expect(events.at(-1)?.handler).toBe(5);
      } finally {
        await admin.close();
      }
    } finally {
      await peer.shutdown();
      await Deno.remove(proposalDirectory, { recursive: true });
    }
  });
});
