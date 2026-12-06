import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";

import {
  type EntityDocument,
  resetServerExecutionConfig,
  resolveScopeKey,
  setServerExecutionConfig,
  toDirtyKey,
} from "../v2.ts";
import type { CurrencyRecord } from "../v2/currency-index.ts";
import * as Engine from "../v2/engine.ts";
import { executionLeaseHolder } from "../v2/execution-lease.ts";
import { Server } from "../v2/server.ts";
import { connectPeer, openSession } from "./support/wire-peer.ts";
import {
  TEST_SESSION_OPEN_PRINCIPAL,
  testSessionOpenServerOptions,
} from "./v2-auth-test-helpers.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const SPACE = "did:key:z6Mk-server-currency";
const EPOCH = "server-currency-build";
const PIECE = "of:piece";
const OUTPUT = "computed:output";
const INPUT = "of:input";

/** A result back-link to the document `id`. */
const link = (id: string) => ({ "/": { "link@1": { id, path: [] } } });

describe("Server", () => {
  let server: Server;
  let engine: Engine.Engine;
  let localSeq: number;

  beforeEach(async () => {
    server = new Server({
      ...testSessionOpenServerOptions,
      store: new URL(`memory://server-currency-${crypto.randomUUID()}`),
      subscriptionRefreshDelayMs: "manual",
    });
    engine = await server.engineForSpace(SPACE);
    localSeq = 0;
  });

  afterEach(async () => {
    await server.close();
  });

  /** Writes `documents` together and returns their commit's sequence. */
  const write = (documents: Record<string, EntityDocument>): number =>
    Engine.applyCommit(engine, {
      space: SPACE,
      sessionId: "currency-writer",
      commit: {
        localSeq: ++localSeq,
        reads: { confirmed: [], pending: [] },
        operations: Object.entries(documents).map(([id, value]) => ({
          op: "set" as const,
          id,
          value,
        })),
      },
    }).seq;

  /** Records a piece that read `INPUT` and vouches for `OUTPUT`. */
  const record = (): CurrencyRecord => ({
    piece: PIECE,
    under: [],
    vouched: true,
    writes: [OUTPUT],
    owned: [],
    slices: [{
      key: "space",
      vouched: true,
      reads: [{ space: SPACE, id: INPUT, scopeKey: "space", derived: false }],
      vouches: [OUTPUT],
    }],
  });

  /** Stores a record after seeding the piece, its input, and its output. */
  const seed = async (): Promise<void> => {
    const asOf = write({
      [PIECE]: { value: {} },
      [INPUT]: { value: 1 },
      [OUTPUT]: { value: "computed", result: link(PIECE) },
    });
    expect(
      await server.storeCurrencyRecords(SPACE, {
        asOf,
        seen: [],
        epoch: EPOCH,
        records: [record()],
      }),
    ).toMatchObject({ marked: [], falseClean: [], blocked: [] });
  };

  describe("instance members", () => {
    describe("judgeCurrencyRoots()", () => {
      it("returns the piece for its result and for a chain of output back-links", async () => {
        await seed();
        write({ "of:outer": { value: 2, result: link(OUTPUT) } });

        expect(
          await server.judgeCurrencyRoots(
            SPACE,
            [PIECE, OUTPUT, "of:outer"],
            { epoch: EPOCH },
          ),
        ).toEqual({
          servable: [
            { root: PIECE, piece: PIECE, origins: [] },
            { root: OUTPUT, piece: PIECE, origins: [] },
            { root: "of:outer", piece: PIECE, origins: [] },
          ],
          held: [],
          upstream: [],
          refused: {},
          marked: [],
        });
      });

      it("counts refusals per requested output when their piece belongs to another build", async () => {
        await seed();

        expect(
          await server.judgeCurrencyRoots(SPACE, [PIECE, OUTPUT], {
            epoch: "another-build",
          }),
        ).toEqual({
          servable: [],
          held: [],
          upstream: [],
          refused: { "other-epoch": 2 },
          marked: [],
        });
      });

      it("advances the index before judging a piece whose input changed", async () => {
        await seed();
        const seq = write({ [INPUT]: { value: 2 } });

        expect(
          await server.judgeCurrencyRoots(SPACE, [OUTPUT], {
            epoch: EPOCH,
          }),
        ).toEqual({
          servable: [],
          held: [],
          upstream: [],
          refused: { marked: 1 },
          marked: [{ piece: PIECE, slice: "space", seq, under: [] }],
        });
        expect(await server.advanceCurrency(SPACE)).toEqual({ marked: [] });
      });

      it("judges the instances watched by a live session and reports their demand", async () => {
        await seed();
        const peer = await connectPeer(server);
        const { sessionId } = await openSession(peer, SPACE);
        expect(
          (await server.watchSet({
            type: "session.watch.set",
            requestId: "watch-output",
            space: SPACE,
            sessionId,
            watches: [{
              id: "output",
              kind: "graph",
              query: {
                roots: [{ id: OUTPUT, selector: { path: [], schema: false } }],
              },
            }],
          })).error,
        ).toBeUndefined();

        expect(
          await server.judgeCurrencyRoots(SPACE, [OUTPUT], {
            epoch: EPOCH,
            excludePrincipal: "did:key:another-principal",
          }),
        ).toMatchObject({ servable: [{ root: OUTPUT, piece: PIECE }] });
        expect(server.demandSetSizesForSpace(SPACE)).toEqual({
          perSession: [{
            sessionId,
            principal: TEST_SESSION_OPEN_PRINCIPAL,
            tracked: 1,
            watches: 1,
          }],
          unionKeys: 1,
        });
        expect(
          server.hasLiveSessionFor(
            SPACE,
            TEST_SESSION_OPEN_PRINCIPAL,
            sessionId,
          ),
        )
          .toBe(true);
        expect(
          server.hasLiveSessionFor(
            SPACE,
            "did:key:another-principal",
            sessionId,
          ),
        )
          .toBe(false);
        expect(
          server.hasLiveSessionFor(
            SPACE,
            TEST_SESSION_OPEN_PRINCIPAL,
            "absent",
          ),
        )
          .toBe(false);
        expect(server.watchedRootsForSpace(SPACE)).toEqual([{
          id: OUTPUT,
          identity: { principal: TEST_SESSION_OPEN_PRINCIPAL, sessionId },
        }]);

        await server.storeCurrencyRecords(SPACE, {
          asOf: Engine.serverSeq(engine),
          seen: [],
          epoch: EPOCH,
          records: [{
            ...record(),
            slices: [{ key: "space", vouched: true, reads: [], vouches: [] }],
          }],
        });
        expect(
          await server.judgeCurrencyRoots(SPACE, [OUTPUT], {
            epoch: EPOCH,
          }),
        ).toMatchObject({ servable: [], refused: { "unvouched-instance": 1 } });
      });

      it("returns as held a root whose piece read an output of a piece whose input changed, with that read and the piece to start for it", async () => {
        await seed();
        const asOf = write({
          "of:reader": { value: {} },
          "computed:read": { value: "read", result: link("of:reader") },
        });
        await server.storeCurrencyRecords(SPACE, {
          asOf,
          seen: [],
          epoch: EPOCH,
          records: [{
            piece: "of:reader",
            under: [],
            vouched: true,
            writes: ["computed:read"],
            owned: [],
            slices: [{
              key: "space",
              vouched: true,
              reads: [
                { space: SPACE, id: OUTPUT, scopeKey: "space", derived: true },
              ],
              vouches: ["computed:read"],
            }],
          }],
        });
        write({ [INPUT]: { value: 2 } });

        expect(
          await server.judgeCurrencyRoots(SPACE, ["computed:read"], {
            epoch: EPOCH,
          }),
        ).toMatchObject({
          servable: [],
          held: [{
            root: "computed:read",
            piece: "of:reader",
            readers: ["of:reader"],
          }],
          upstream: [{
            reader: "of:reader",
            slice: "space",
            id: OUTPUT,
            scopeKey: "space",
            piece: PIECE,
          }],
          refused: {},
        });
      });

      it("returns what is upstream of a piece the loop says it runs, with no root asked about", async () => {
        await seed();
        const asOf = write({ "of:reader": { value: {} } });
        await server.storeCurrencyRecords(SPACE, {
          asOf,
          seen: [],
          epoch: EPOCH,
          records: [{
            piece: "of:reader",
            under: [],
            vouched: true,
            writes: [],
            owned: [],
            slices: [{
              key: "space",
              vouched: true,
              reads: [
                { space: SPACE, id: OUTPUT, scopeKey: "space", derived: true },
              ],
              vouches: [],
            }],
          }],
        });
        write({ [INPUT]: { value: 2 } });

        expect(
          await server.judgeCurrencyRoots(SPACE, [], {
            epoch: EPOCH,
            running: ["of:reader"],
          }),
        ).toMatchObject({
          servable: [],
          held: [],
          upstream: [{ reader: "of:reader", id: OUTPUT, piece: PIECE }],
        });
      });

      it("returns, with each root that leads to a piece recording a source origin, that piece", async () => {
        const asOf = write({
          [PIECE]: { value: {} },
          [INPUT]: { value: 1 },
          [OUTPUT]: { value: "computed", result: link(PIECE) },
        });
        await server.storeCurrencyRecords(SPACE, {
          asOf,
          seen: [],
          epoch: EPOCH,
          records: [{ ...record(), followsOrigin: true }],
        });

        const { servable } = await server.judgeCurrencyRoots(
          SPACE,
          [PIECE, OUTPUT],
          { epoch: EPOCH },
        );

        expect(servable).toEqual([
          { root: PIECE, piece: PIECE, origins: [PIECE] },
          { root: OUTPUT, piece: PIECE, origins: [PIECE] },
        ]);
      });

      it("returns the piece for an output one record writes that the space holds no instance of", async () => {
        // A derived document that exists only at instances narrower than the
        // space has no back-link to read at the `space` instance.

        const asOf = write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
        await server.storeCurrencyRecords(SPACE, {
          asOf,
          seen: [],
          epoch: EPOCH,
          records: [{ ...record(), writes: [OUTPUT, "computed:per-user"] }],
        });

        expect(
          await server.judgeCurrencyRoots(SPACE, ["computed:per-user"], {
            epoch: EPOCH,
          }),
        ).toEqual({
          servable: [{
            root: "computed:per-user",
            piece: PIECE,
            origins: [],
          }],
          held: [],
          upstream: [],
          refused: {},
          marked: [],
        });
      });

      it("returns no result for invalid back-links, a back-link naming no document, a cycle, or a pattern pointer no record names", async () => {
        write({
          "of:invalid": { value: 2, result: link("of:missing") },
          "of:unaddressed": {
            value: 5,
            result: { "/": { "link@1": { path: [] } } },
          },
          "of:cycle": { value: 3, result: link("of:cycle") },
          "of:unstarted": {
            value: 4,
            patternIdentity: { identity: "pattern", symbol: "default" },
          },
        });

        expect(
          await server.judgeCurrencyRoots(
            SPACE,
            ["of:invalid", "of:unaddressed", "of:cycle", "of:unstarted"],
            { epoch: EPOCH },
          ),
        ).toEqual({
          servable: [],
          held: [],
          upstream: [],
          refused: { "no-record": 4 },
          marked: [],
        });
      });

      it("returns no result, and no root as plain, for computed documents that carry neither a back-link nor a pattern pointer", async () => {
        write({ "computed:bare": { value: 1 } });

        expect(
          await server.judgeCurrencyRoots(
            SPACE,
            ["computed:bare", "computed:absent"],
            { epoch: EPOCH },
          ),
        ).toEqual({
          servable: [],
          held: [],
          upstream: [],
          refused: { "no-record": 2 },
          marked: [],
        });
      });

      describe("for a root a structure load starts no piece from", () => {
        const ELEMENT = "of:element";

        /**
         * Seeds the piece, and stores a record of it that writes and vouches
         * for `ELEMENT` beside `OUTPUT`.
         */
        const seedWriter = async (): Promise<void> => {
          const asOf = write({
            [PIECE]: { value: {} },
            [INPUT]: { value: 1 },
            [OUTPUT]: { value: "computed", result: link(PIECE) },
            [ELEMENT]: { value: { title: "one" } },
          });
          const base = record();
          await server.storeCurrencyRecords(SPACE, {
            asOf,
            seen: [],
            epoch: EPOCH,
            records: [{
              ...base,
              writes: [OUTPUT, ELEMENT],
              slices: [{ ...base.slices[0], vouches: [OUTPUT, ELEMENT] }],
            }],
          });
        };

        it("returns it as plain where nothing derives it", async () => {
          write({ "of:data": { value: { title: "typed" } } });
          await seed();

          expect(
            await server.judgeCurrencyRoots(SPACE, ["of:data"], {
              epoch: EPOCH,
            }),
          ).toEqual({
            servable: [],
            plain: ["of:data"],
            held: [],
            upstream: [],
            refused: {},
            marked: [],
          });
        });

        it("returns it as plain in a space with no record at all", async () => {
          write({ "of:data": { value: 1 } });

          expect(
            await server.judgeCurrencyRoots(SPACE, ["of:data"], {
              epoch: EPOCH,
            }),
          ).toMatchObject({ plain: ["of:data"], refused: {} });
        });

        it("returns it as plain where the space holds no instance of it", async () => {
          expect(
            await server.judgeCurrencyRoots(SPACE, ["of:absent"], {
              epoch: EPOCH,
            }),
          ).toMatchObject({ plain: ["of:absent"], refused: {} });
        });

        it("returns it as plain where its pattern pointer names no pattern", async () => {
          write({ "of:data": { value: 1, patternIdentity: "pattern" } });

          expect(
            await server.judgeCurrencyRoots(SPACE, ["of:data"], {
              epoch: EPOCH,
            }),
          ).toMatchObject({ plain: ["of:data"], refused: {} });
        });

        it("returns it as plain where the one piece recorded as writing it could be served", async () => {
          await seedWriter();

          expect(
            await server.judgeCurrencyRoots(SPACE, [ELEMENT], { epoch: EPOCH }),
          ).toEqual({
            servable: [],
            plain: [ELEMENT],
            held: [],
            upstream: [],
            refused: {},
            marked: [],
          });
        });

        it("returns it as plain where an input of the one piece recorded as writing it changed", async () => {
          await seedWriter();
          const seq = write({ [INPUT]: { value: 2 } });

          expect(
            await server.judgeCurrencyRoots(SPACE, [ELEMENT], { epoch: EPOCH }),
          ).toEqual({
            servable: [],
            plain: [ELEMENT],
            held: [],
            upstream: [],
            refused: {},
            marked: [{ piece: PIECE, slice: "space", seq, under: [] }],
          });
        });

        it("judges it as the piece it leads to once a client gives it a back-link", async () => {
          await seed();
          write({ "of:data": { value: 1 } });
          expect(
            await server.judgeCurrencyRoots(SPACE, ["of:data"], {
              epoch: EPOCH,
            }),
          ).toMatchObject({ plain: ["of:data"] });

          write({ "of:data": { value: 1, result: link(PIECE) } });

          expect(
            await server.judgeCurrencyRoots(SPACE, ["of:data"], {
              epoch: EPOCH,
            }),
          ).toEqual({
            servable: [{ root: "of:data", piece: PIECE, origins: [] }],
            held: [],
            upstream: [],
            refused: {},
            marked: [],
          });
        });

        describe("that a serving loop's derivation wrote", () => {
          let holder: string;

          beforeEach(() => {
            setServerExecutionConfig(true);
            holder = executionLeaseHolder(`service:${SPACE}`);
            engine.executionLeases.acquire(SPACE, holder);
          });

          afterEach(() => {
            resetServerExecutionConfig();
          });

          it("returns it as plain where no recorded piece writes it", async () => {
            write({ [ELEMENT]: { value: { title: "typed" } } });
            Engine.applyWaveCommit(engine, {
              sessionId: holder,
              space: SPACE,
              commitClass: "derived",
              holder,
              commit: {
                localSeq: ++localSeq,
                reads: { confirmed: [], pending: [] },
                operations: [{
                  op: "set",
                  id: ELEMENT,
                  value: { value: { title: "derived" } },
                }],
              },
              annotations: [{ op: 0 }],
              waveBasis: {
                basisSeq: Engine.serverSeq(engine),
                rebasedHeads: [],
              },
            });

            expect(
              await server.judgeCurrencyRoots(SPACE, [ELEMENT], {
                epoch: EPOCH,
              }),
            ).toEqual({
              servable: [],
              plain: [ELEMENT],
              held: [],
              upstream: [],
              refused: {},
              marked: [],
            });
          });
        });
      });

      describe("for a root named as demanded narrower than the space", () => {
        const STATE = "of:state";
        const ALICE = { principal: "did:key:alice", sessionId: "alice-one" };
        const BOB = { principal: "did:key:bob", sessionId: "bob-one" };
        const SERVICE = { principal: "did:key:service", sessionId: "serving" };

        /** Writes `id` at the instance `scope` resolves to for `viewer`. */
        const writeAs = (
          viewer: { principal: string; sessionId: string },
          id: string,
          scope: "user" | "session",
        ): number =>
          Engine.applyCommit(engine, {
            space: SPACE,
            sessionId: viewer.sessionId,
            principal: viewer.principal,
            commit: {
              localSeq: ++localSeq,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set" as const,
                id,
                scope,
                value: { value: { by: viewer.principal } },
              }],
            },
          }).seq;

        /**
         * Makes the space's demand `id` at the instance `scope` resolves to
         * for each of `viewers`, each demanded by that viewer's session as a
         * root.
         */
        const demand = (
          id: string,
          scope: "user" | "session",
          ...viewers: Array<{ principal: string; sessionId: string }>
        ) =>
          stub(server, "demandForSpace", () =>
            viewers.map((viewer) => {
              const scopeKey = resolveScopeKey(scope, viewer);
              return {
                sessionId: viewer.sessionId,
                rows: new Map([[toDirtyKey(id, scopeKey), {
                  id,
                  scope,
                  scopeKey,
                  identity: viewer,
                  root: true,
                }]]),
              };
            }));

        /**
         * Stores a record of `piece` that writes `STATE`, with a slice that
         * vouches for it at each of `keys` beside the `space` slice.
         */
        const storeWriter = async (
          asOf: number,
          piece: string,
          ...keys: string[]
        ): Promise<void> => {
          await server.storeCurrencyRecords(SPACE, {
            asOf,
            seen: [],
            epoch: EPOCH,
            records: [{
              piece,
              under: [],
              vouched: true,
              writes: [STATE],
              owned: [],
              slices: [
                {
                  key: "space",
                  vouched: true,
                  reads: [{
                    space: SPACE,
                    id: INPUT,
                    scopeKey: "space",
                    derived: false,
                  }],
                  vouches: [],
                },
                ...keys.map((key) => ({
                  key,
                  vouched: true,
                  reads: [],
                  vouches: [STATE],
                })),
              ],
            }],
          });
        };

        it("returns the one piece recorded as writing it, where the demanding user's slice vouches for that user's instance", async () => {
          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const asOf = writeAs(ALICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", ALICE));
          using _demand = demand(STATE, "user", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toEqual({
            servable: [{ root: STATE, piece: PIECE, origins: [] }],
            held: [],
            upstream: [],
            refused: {},
            marked: [],
          });
        });

        it("returns the one piece recorded as owning it, where the cell reads as its default while absent and the session holds no instance", async () => {
          const asOf = write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          await server.storeCurrencyRecords(SPACE, {
            asOf,
            seen: [],
            epoch: EPOCH,
            records: [{
              ...record(),
              owned: [STATE],
              absentAsDefault: [STATE],
            }],
          });
          using _demand = demand(STATE, "session", ALICE);

          expect(
            (await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            })).servable,
          ).toEqual([{ root: STATE, piece: PIECE, origins: [] }]);
        });

        it("counts it as refused for an absent owned cell, where the cell does not read as its default while absent and the session holds no instance", async () => {
          const asOf = write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          await server.storeCurrencyRecords(SPACE, {
            asOf,
            seen: [],
            epoch: EPOCH,
            records: [{ ...record(), owned: [STATE] }],
          });
          using _demand = demand(STATE, "session", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({ servable: [], refused: { "absent-owned": 1 } });
        });

        it("counts it as refused for an instance not vouched for, where the demanding user's slice holds no row for it", async () => {
          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const asOf = writeAs(ALICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", ALICE));
          using _demand = demand(STATE, "user", BOB);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({
            servable: [],
            refused: { "unvouched-instance": 1 },
          });
        });

        it("counts it as refused for an instance not vouched for, where only a run under the serving identity wrote it", async () => {
          // A run with no demander writes a user's document at the instance
          // of the identity it ran under, and vouches for that instance.

          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const asOf = writeAs(SERVICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", SERVICE));
          using _demand = demand(STATE, "user", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({
            servable: [],
            refused: { "unvouched-instance": 1 },
          });
        });

        it("counts it as refused for every session, where one of two demanding users holds no vouch row", async () => {
          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const asOf = writeAs(ALICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", ALICE));
          using _demand = demand(STATE, "user", ALICE, BOB);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({
            servable: [],
            refused: { "unvouched-instance": 1 },
          });
        });

        it("counts it as refused for an instance not vouched for, where a session's slice of an earlier session of the user vouches for it", async () => {
          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const earlier = { ...ALICE, sessionId: "alice-earlier" };
          const asOf = writeAs(earlier, STATE, "session");
          await storeWriter(asOf, PIECE, resolveScopeKey("session", earlier));
          using _demand = demand(STATE, "session", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({
            servable: [],
            refused: { "unvouched-instance": 1 },
          });
        });

        it("counts it as marked once an input of the piece that writes it changed", async () => {
          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const asOf = writeAs(ALICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", ALICE));
          using _demand = demand(STATE, "user", ALICE);
          write({ [INPUT]: { value: 2 } });

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({ servable: [], refused: { marked: 1 } });
        });

        it("counts it as marked once the pattern pointer of the piece that writes it moved", async () => {
          write({ [PIECE]: { value: {} }, [INPUT]: { value: 1 } });
          const asOf = writeAs(ALICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", ALICE));
          using _demand = demand(STATE, "user", ALICE);
          write({
            [PIECE]: {
              value: {},
              patternIdentity: { identity: "another", symbol: "default" },
            },
          });

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({ servable: [], refused: { marked: 1 } });
        });

        it("counts it as having no record where two pieces are recorded as writing it", async () => {
          write({
            [PIECE]: { value: {} },
            "of:other": { value: {} },
            [INPUT]: { value: 1 },
          });
          const asOf = writeAs(ALICE, STATE, "user");
          await storeWriter(asOf, PIECE, resolveScopeKey("user", ALICE));
          await storeWriter(asOf, "of:other", resolveScopeKey("user", ALICE));
          using _demand = demand(STATE, "user", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toEqual({
            servable: [],
            held: [],
            upstream: [],
            refused: { "no-record": 1 },
            marked: [],
          });
        });

        it("counts it as having no record where no piece is recorded as writing it, though its space instance links back to a recorded piece", async () => {
          // A load of such a root reads the instance at the narrower scope
          // before the space's, so the space's back-link does not say which
          // piece the load starts.

          await seed();
          write({ [STATE]: { value: 1, result: link(PIECE) } });
          using _demand = demand(STATE, "user", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toMatchObject({ servable: [], refused: { "no-record": 1 } });
        });

        it("counts it as having no record, and not as plain, where its space instance carries neither a back-link nor a pattern pointer", async () => {
          await seed();
          write({ [STATE]: { value: 1 } });
          using _demand = demand(STATE, "user", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [STATE], {
              epoch: EPOCH,
              scoped: [STATE],
            }),
          ).toEqual({
            servable: [],
            held: [],
            upstream: [],
            refused: { "no-record": 1 },
            marked: [],
          });
        });

        it("counts it as having no record where it is a recorded piece's own result document", async () => {
          await seed();
          using _demand = demand(PIECE, "user", ALICE);

          expect(
            await server.judgeCurrencyRoots(SPACE, [PIECE], {
              epoch: EPOCH,
              scoped: [PIECE],
            }),
          ).toMatchObject({ servable: [], refused: { "no-record": 1 } });
        });
      });

      it("returns the earliest time a slice expires at, and marks that slice once the time has come", async () => {
        let now = 1_700_000_000_000;
        using _clock = stub(Date, "now", () => now);
        const asOf = write({
          [PIECE]: { value: {} },
          [INPUT]: { value: 1 },
          [OUTPUT]: { value: "computed", result: link(PIECE) },
        });
        const expiring = record();
        await server.storeCurrencyRecords(SPACE, {
          asOf,
          seen: [],
          epoch: EPOCH,
          records: [{
            ...expiring,
            slices: [{ ...expiring.slices[0], expiresAt: 1_700_000_060_000 }],
          }],
        });
        expect(
          await server.judgeCurrencyRoots(SPACE, [PIECE], { epoch: EPOCH }),
        ).toEqual({
          servable: [{ root: PIECE, piece: PIECE, origins: [] }],
          held: [],
          upstream: [],
          refused: {},
          marked: [],
          nextExpiry: 1_700_000_060_000,
        });
        now = 1_700_000_060_000;

        expect(
          await server.judgeCurrencyRoots(SPACE, [PIECE], { epoch: EPOCH }),
        ).toEqual({
          servable: [],
          held: [],
          upstream: [],
          refused: { marked: 1 },
          marked: [{ piece: PIECE, slice: "space", seq: asOf + 1, under: [] }],
        });
      });

      it("advances the index even when no root was requested", async () => {
        await seed();
        const seq = write({ [INPUT]: { value: 2 } });

        expect(await server.judgeCurrencyRoots(SPACE, [], { epoch: EPOCH }))
          .toEqual({
            servable: [],
            held: [],
            upstream: [],
            refused: {},
            marked: [{ piece: PIECE, slice: "space", seq, under: [] }],
          });
      });
    });
  });
});
