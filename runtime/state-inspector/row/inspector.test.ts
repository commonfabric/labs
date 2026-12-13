import { expect } from "@std/expect";
import { join } from "@std/path";
import { Database } from "@db/sqlite";

import { sha256 } from "@commonfabric/content-hash";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import { describe, it } from "@commonfabric/test-support/test";

import { main } from "../cli.ts";
import {
  formatInspection,
  inspectCompiledRowSpace,
  isCompiledRowSpace,
} from "./mod.ts";
import { buildDecoder } from "./native.ts";

function backup() {
  const dir = Deno.makeTempDirSync();
  return {
    dir,
    file: join(dir, "space #1?.sqlite"),
    [Symbol.dispose]() {
      Deno.removeSync(dir, { recursive: true });
    },
  };
}

function create(file: string, sql: string) {
  const db = new Database(file);
  try {
    db.exec(sql);
  } finally {
    db.close();
  }
}

function hashes(dir: string) {
  return Object.fromEntries(
    Array.from(
      Deno.readDirSync(dir),
      ({ name }) => [name, sha256(Deno.readFileSync(join(dir, name))).toHex()],
    ),
  );
}

describe("Compiled space inspection", () => {
  it("distinguishes the legacy revision schema without creating a missing database", () => {
    using data = backup();
    create(
      data.file,
      "CREATE TABLE revision(seq INTEGER); CREATE TABLE meta(k,v)",
    );
    expect(isCompiledRowSpace(data.file)).toBe(false);
    expect(() => inspectCompiledRowSpace(data.file)).toThrow("compiled-row");
    expect(() => isCompiledRowSpace(data.file + ".missing")).toThrow();
    expect(Object.keys(hashes(data.dir))).toHaveLength(1);
  });

  it("keeps monotone records and redacts invitation secrets in both CLI formats", () => {
    using data = backup();
    const id = "01".repeat(32);
    create(
      data.file,
      `PRAGMA journal_mode=WAL;
 CREATE TABLE meta(k,v);INSERT INTO meta VALUES('space_id',x'${id}'),('generation',x'0300000000000000'),('history_floor',5),('batch',6);
 CREATE TABLE plans(hash);CREATE TABLE batch_log(batch);
 CREATE TABLE members(subject,role);CREATE TABLE invitations(id,secret_digest);INSERT INTO invitations VALUES(1,'private digest');
 CREATE TABLE acts_for(ingress,issuer,delegation);INSERT INTO acts_for VALUES(4,'issuer','link');
 CREATE TABLE delegations(id);INSERT INTO delegations VALUES('link');
 CREATE TABLE revocations(id);INSERT INTO revocations VALUES('retired');
 CREATE TABLE pattern_versions(lineage,hash,revision);INSERT INTO pattern_versions VALUES(2,'plan',3);`,
    );
    create(
      data.file + ".members",
      "CREATE TABLE changes(position,subject,role);INSERT INTO changes VALUES(1,'owner',3)",
    );
    create(
      data.file + ".branches",
      "CREATE TABLE branches(id,base);INSERT INTO branches VALUES('trial',5)",
    );
    create(
      data.file + ".invitations",
      "CREATE TABLE redemptions(principal,position);INSERT INTO redemptions VALUES('reader',3)",
    );
    const before = hashes(data.dir);
    expect(isCompiledRowSpace(data.file)).toBe(true);
    const result = inspectCompiledRowSpace(data.file);
    expect(result.spaceMeta).toMatchObject({
      generation: 3,
      historyFloor: 5,
      batchHead: 6,
    });
    expect(result.actsFor).toEqual([{
      ingress: 4,
      issuer: "issuer",
      delegation: "link",
    }]);
    expect(result.delegations).toEqual([{ id: "link" }]);
    expect(result.revocations).toEqual([{ id: "retired" }]);
    expect(result.memberChanges).toEqual([{
      position: 1,
      subject: "owner",
      role: 3,
    }]);
    expect(result.invitations).toEqual([{ id: 1 }]);
    expect(result.redemptions).toEqual([{ principal: "reader", position: 3 }]);
    expect(result.branches).toEqual([{ id: "trial", base: 5 }]);
    expect(result.revisions[0].revision).toBe(3);
    for (const json of [true, false]) {
      const lines: string[] = [];
      expect(
        main(["summary", data.file, ...(json ? ["--json"] : [])], {
          log: (s) => lines.push(s),
          error: (s) => {
            throw new Error(s);
          },
        }),
      ).toBe(0);
      expect(lines).toEqual([formatInspection(result, json)]);
      expect(lines[0]).not.toContain("private digest");
    }
    expect(hashes(data.dir)).toEqual(before);
  });

  it("refuses a nonempty WAL without recovering it", () => {
    using data = backup();
    create(data.file, "CREATE TABLE revision(seq)");
    Deno.writeFileSync(data.file + "-wal", Uint8Array.of(1));
    const before = hashes(data.dir);
    expect(() => inspectCompiledRowSpace(data.file)).toThrow("checkpointed");
    expect(hashes(data.dir)).toEqual(before);
  });

  it(
    "decodes native rows, history, sources, journals and egress without changing any input byte",
    {
      ignore:
        Deno.permissions.querySync({ name: "run", command: "cargo" }).state !==
          "granted",
    },
    () => {
      using tools = backup();
      using data = backup();
      const fixture = buildDecoder(tools.dir, "fixture");
      const result = new Deno.Command(fixture, { args: [data.file] })
        .outputSync();
      if (!result.success) {
        throw new Error(
          new TextDecoder().decode(result.stderr),
        );
      }
      const before = hashes(data.dir);
      expect(isCompiledRowSpace(data.file)).toBe(true);
      const decoder = buildDecoder(tools.dir);
      const inspection = inspectCompiledRowSpace(data.file, undefined, decoder);
      const { spaceMeta, instances, plans, relations, batchLog } = inspection;
      const owner = "01".repeat(32), reader = "02".repeat(32);
      const root = spaceMeta.rootInstanceId;
      expect(root).toEqual(expect.stringMatching(/^[0-9a-f]{64}$/));
      expect(instances[0]).toMatchObject({
        id: root,
        lineage: owner,
        plan: plans[0].hash,
        owner: null,
      });
      expect(inspection.names[0]).toMatchObject({
        name: "orders",
        entity: root,
        bound_by: owner,
      });
      for (
        const address of [
          spaceMeta.address,
          spaceMeta.rootAddress,
          instances[0].address,
          inspection.names[0].address,
          relations[0].rows[0].address,
        ]
      ) {
        expect(parseAddressStrict(String(address)).space).toMatch(
          /^did:peer:3/,
        );
      }
      expect(inspection.bindings[0]).toMatchObject({
        instance: root,
        input: 1,
        payload: { source: { Value: { value: { Int: 9 } } } },
      });
      expect(inspection.overrides[0]).toMatchObject({
        field: 0,
        payload: { writable: false },
      });
      expect(inspection.succession[0]).toMatchObject({
        position: 0,
        plan: plans[0].hash,
        bundle: plans[0].bundle_hash,
      });
      expect(plans[0]).toMatchObject({
        lineage: owner,
        source: {
          entry: "main.ts",
          files: {
            lock: [123, 125],
            modules: {
              "main.ts": [...new TextEncoder().encode("export default 1;")],
              "a.ts": [97],
              "b.ts": [98],
            },
          },
        },
      });
      expect(inspection.dictionary[0]).toEqual({
        confidentiality: [],
        integrity: [],
        exchangeUnits: [],
      });
      expect(relations[0]).toMatchObject({
        count: 1,
        rows: [{
          id: "07".repeat(32),
          fields: { 0: "42" },
          labels: { declared: { id: 0, label: inspection.dictionary[0] } },
        }],
      });
      expect(spaceMeta.batchHead).toBe(1);
      expect(batchLog[0]).toMatchObject({
        batch: 1,
        priorValueCount: 1,
        header: { coarse_time_ms: 102 },
        events: [{
          ingress: 1,
          principal: owner,
          admittedAtMs: 100,
          planHash: plans[0].hash,
          outcome: { Accepted: [4] },
        }],
      });
      expect(inspection.outbox[0]).toMatchObject({
        batch: 1,
        idempotency_key: "04".repeat(32),
      });
      expect(inspection.attempts[0]).toMatchObject({
        attempt: 1,
        reservation: { reserved_at_ms: 111 },
      });
      expect(inspection.egress[0]).toMatchObject({
        attempt: 1,
        outcome: { recorded_at_ms: 112 },
      });
      expect(inspection.members.map((m) => m.role)).toEqual([3, 1]);
      expect(inspection.memberChanges[0]).toMatchObject({
        by: owner,
        cause: "Genesis",
      });
      expect(inspection.memberChanges[1]).toMatchObject({
        subject: reader,
        position: 3,
      });
      expect(inspection.invitations[0]).toMatchObject({
        issuer: owner,
        uses_spent: 1,
        note: "audit",
      });
      expect(inspection.redemptions[0]).toMatchObject({
        principal: reader,
        role_granted: 1,
      });
      expect(inspection.branches[0]).toMatchObject({
        id: "15",
        baseBatch: 0,
        events: [],
        effects: [],
      });
      expect(inspection.events[0].outcome).toEqual({ Accepted: [4] });
      expect(JSON.stringify(inspection)).not.toContain("secret_digest");
      expect(hashes(data.dir)).toEqual(before);
      using single = backup();
      Deno.copyFileSync(data.file, single.file);
      const standalone = hashes(single.dir);
      const report = inspectCompiledRowSpace(
        single.file,
        String(spaceMeta.address),
        decoder,
      );
      expect(report.members).toEqual(inspection.members);
      expect(report.redemptions).toEqual(inspection.redemptions);
      expect(report.relations).toEqual(inspection.relations);
      expect(hashes(single.dir)).toEqual(standalone);
      expect(
        formatInspection(
          inspectCompiledRowSpace(data.file, undefined, decoder),
          true,
        ),
      ).toBe(formatInspection(inspection, true));
      using bare = backup();
      const created = new Deno.Command(fixture, {
        args: [bare.file, "--no-source"],
      }).outputSync();
      expect(created.success).toBe(true);
      const noSource = inspectCompiledRowSpace(bare.file, undefined, decoder);
      expect(noSource.plans[0]).toMatchObject({
        hash: plans[0].hash,
        source: null,
      });
    },
  );
});
