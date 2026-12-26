import { expect } from "@std/expect";
import { join } from "@std/path";
import { Database } from "@db/sqlite";

import { sha256 } from "@commonfabric/content-hash";
import { parseAddressStrict } from "@commonfabric/client/address";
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

function hashes(dir: string): Record<string, unknown> {
  return Object.fromEntries(
    Array.from(
      Deno.readDirSync(dir),
      (
        { name, isDirectory },
      ) => [
        name,
        isDirectory
          ? hashes(join(dir, name))
          : sha256(Deno.readFileSync(join(dir, name))).toHex(),
      ],
    ),
  );
}

describe("Compiled space inspection", () => {
  it("verifies publication chains and signed installations on private copies", {
    ignore:
      Deno.permissions.querySync({ name: "run", command: "cargo" }).state !==
        "granted",
  }, () => {
    using tools = backup();
    using data = backup();
    const fixture = buildDecoder(tools.dir, "fixture");
    const decoder = buildDecoder(tools.dir);
    using imported = backup();
    const cutover = new Deno.Command(fixture, {
      args: [imported.file, "--standalone-import"],
    }).outputSync();
    if (!cutover.success) {
      throw new Error(new TextDecoder().decode(cutover.stderr));
    }
    const standalone = inspectCompiledRowSpace(
      imported.file,
      undefined,
      decoder,
    );
    expect(standalone.revisions[0]).toMatchObject({
      revision: 2,
      execution: { executable: true },
    });
    using recompiled = backup();
    const update = new Deno.Command(fixture, {
      args: [recompiled.file, "--recompiled"],
    }).outputSync();
    if (!update.success) {
      throw new Error(new TextDecoder().decode(update.stderr));
    }
    const { revisions, succession: versions } = inspectCompiledRowSpace(
      recompiled.file,
      undefined,
      decoder,
    );
    expect(revisions[0]).toMatchObject({
      recompile: { starts: 1, refused: "main.ts does not compile" },
    });
    expect(versions.map((version) => version.admittedBy)).toEqual([
      "owner",
      "server",
      "owner",
      "owner",
    ]);
    expect(versions[3].plan).toBe(versions[1].plan);
    expect(versions[3].bundle).toBe(versions[1].bundle);
    expect(versions[1].bundle).toBe(versions[0].bundle);
    expect(versions[1].plan).not.toBe(versions[0].plan);
    using edited = backup();
    const resave = new Deno.Command(fixture, {
      args: [edited.file, "--edited-bundle"],
    }).outputSync();
    if (!resave.success) {
      throw new Error(new TextDecoder().decode(resave.stderr));
    }
    const { succession } = inspectCompiledRowSpace(
      edited.file,
      undefined,
      decoder,
    );
    expect(succession.length).toBe(2);
    expect(succession[1].plan).toBe(versions[1].plan);
    expect(succession[1].bundle).not.toBe(versions[1].bundle);
    expect(succession[1].admittedBy).toBe("owner");
    const result = new Deno.Command(fixture, { args: [data.file, "--follow"] })
      .outputSync();
    if (!result.success) {
      throw new Error(new TextDecoder().decode(result.stderr));
    }
    const serverDid = new TextDecoder().decode(result.stdout).trim();
    const publicationSource = data.file + ".source";
    const inspect = (
      path = data.file,
      options = { serverDid, publicationSource },
    ) => {
      const before = hashes(data.dir);
      const report = inspectCompiledRowSpace(
        path,
        undefined,
        decoder,
        path === data.file ? options : undefined,
      );
      expect(hashes(data.dir)).toEqual(before);
      expect(report.sha256[""]).toBe(sha256(Deno.readFileSync(path)).toHex());
      return report;
    };
    const source = inspect(publicationSource);
    expect(source.publications[0]).toMatchObject({
      valid: true,
      number: 1,
      deprecated: true,
    });
    expect(source.releaseStatements.map((s) => s.valid)).toEqual([
      true,
      true,
      true,
      true,
    ]);
    expect(source.releaseStatements.map((s) => s.action)).toMatchObject([
      { kind: "release" },
      { kind: "deprecate" },
      { kind: "hand-over" },
      { kind: "retract", target: 1 },
    ]);
    const report = inspect();
    expect(report.followHistoryValid).toBe(true);
    expect(report.revisions[0]).toMatchObject({
      hash: report.succession[1].plan,
      execution: { executable: true },
    });
    const owner = report.succession[0].owner;
    expect(report.succession[0].admittedBy).toBe("owner");
    expect(report.succession[0].writerChanges).toEqual([]);
    expect(report.succession[1].writerChanges).toEqual([]);
    expect(report.succession[1]).toMatchObject({
      admittedBy: "follow",
      valid: true,
      number: 1,
    });
    expect(report.follows[0]).toMatchObject({
      owner,
      installedNumber: 1,
      installedRecordMatches: true,
      status: "suspended",
    });
    expect(report.standingFollows[0]).toMatchObject({
      owner,
      status: "active",
    });
    expect(report.upgradeRecords[0]).toMatchObject({
      valid: true,
      server: serverDid,
      owner,
      signatureValid: true,
      followHeld: true,
      reachValid: true,
      successionMatches: true,
      releaseValid: true,
      releaseDigest: source.releaseStatements[0].digest,
      difference: {
        added: [{ item: "Sender(HandlerId(2))" }],
        removed: [],
        changed: [],
      },
    });
    expect(
      inspect(data.file, { serverDid: String(owner), publicationSource })
        .upgradeRecords[0].valid,
    ).toBe(false);
    expect(
      inspectCompiledRowSpace(data.file, undefined, decoder).upgradeRecords[0],
    ).toMatchObject({
      valid: null,
      serverPinned: false,
      signatureValid: true,
      releaseValid: null,
    });

    const generation = data.file + ".upgrade-0000000000000002";
    const link = generation + "/succession";
    const original = Deno.readFileSync(link);
    const shifted = original.slice();
    // The third big-endian u64 records the cutover batch.
    shifted[23] ^= 1;
    Deno.writeFileSync(link, shifted);
    const detached = inspect();
    expect(detached.succession[1].valid).toBe(false);
    expect(detached.upgradeRecords[0]).toMatchObject({
      signatureValid: true,
      successionMatches: false,
      valid: false,
    });
    Deno.writeFileSync(link, original);
    Deno.renameSync(generation, generation + ".missing");
    expect(inspect().succession[0].valid).toBe(false);
    Deno.renameSync(generation + ".missing", generation);

    const flip =
      "SET statement=CAST(substr(statement,1,length(statement)-1) || CASE WHEN substr(statement,-1)=x'00' THEN x'01' ELSE x'00' END AS BLOB)";
    create(
      publicationSource,
      "UPDATE release_statements " + flip + " WHERE sequence=3",
    );
    expect(inspect(publicationSource).releaseStatements.map((s) => s.valid))
      .toEqual([true, true, false, false]);
    create(
      publicationSource,
      "UPDATE release_statements " + flip + " WHERE sequence=1",
    );
    expect(inspect().upgradeRecords[0].releaseValid).toBe(false);
    create(
      publicationSource,
      "UPDATE release_statements SET statement=x'00' WHERE sequence=1",
    );
    expect(inspect().upgradeRecords[0].releaseValid).toBe(false);
    create(data.file, "UPDATE upgrade_records " + flip);
    const changed = inspect();
    expect(changed.upgradeRecords[0]).toMatchObject({
      valid: false,
      signatureValid: false,
    });
    expect(changed.succession[1].valid).toBe(false);
    create(data.file, "DELETE FROM follow_log WHERE sequence=2");
    expect(inspect().upgradeRecords[0].followHeld).toBe(false);
    create(data.file, "UPDATE upgrade_records SET statement=x'00'");
    expect(inspect().upgradeRecords[0].valid).toBe(false);
  });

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

  it("requires native validation even when a lookalike store lacks its identity", () => {
    using data = backup();
    create(
      data.file,
      "CREATE TABLE meta(k,v); CREATE TABLE plans(hash); CREATE TABLE batch_log(batch); CREATE TABLE members(subject,role)",
    );
    const before = hashes(data.dir);
    expect(isCompiledRowSpace(data.file)).toBe(true);
    expect(() => inspectCompiledRowSpace(data.file, undefined, Deno.execPath()))
      .toThrow();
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
      // Optional host audit projections have no writer in the store fixture.
      create(
        data.file,
        `
      CREATE TABLE acts_for(ingress,issuer,delegation,secret_token); INSERT INTO acts_for VALUES(1,'issuer','link','redacted');
      INSERT INTO delegations VALUES('issuer','link',x'01');
      INSERT INTO revocations VALUES('issuer','retired',x'02');`,
      );
      const before = hashes(data.dir);
      expect(isCompiledRowSpace(data.file)).toBe(true);
      const decoder = buildDecoder(tools.dir);
      using invalid = backup();
      create(
        invalid.file,
        "CREATE TABLE meta(k,v); CREATE TABLE plans(hash); CREATE TABLE batch_log(batch); CREATE TABLE members(subject,role)",
      );
      const original = hashes(invalid.dir);
      expect(() => inspectCompiledRowSpace(invalid.file, undefined, decoder))
        .toThrow("Missing store identity");
      expect(hashes(invalid.dir)).toEqual(original);
      const inspection = inspectCompiledRowSpace(data.file, undefined, decoder);
      expect(inspection.actsFor).toEqual([{
        ingress: 1,
        issuer: "issuer",
        delegation: "link",
      }]);
      expect(inspection.delegations).toEqual([{
        issuer: "issuer",
        id: "link",
        statement: "01",
      }]);
      expect(inspection.revocations).toEqual([{
        issuer: "issuer",
        target: "retired",
        statement: "02",
      }]);
      expect(inspection.revisions[0]).toMatchObject({
        lineage: "01".repeat(32),
        hash: inspection.plans[0].hash,
        revision: 1,
        execution: { executable: true },
      });
      expect(inspection.sources[0]).toMatchObject({
        entry: "main.ts",
        plan: inspection.plans[0].hash,
      });
      expect(inspection.modules.map((m) => m.path)).toEqual([
        "a.ts",
        "b.ts",
        "main.ts",
      ]);
      const previous = Deno.env.get("CF_INSPECTOR_DECODER");
      try {
        Deno.env.set("CF_INSPECTOR_DECODER", decoder);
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
          expect(lines).toEqual([formatInspection(inspection, json)]);
          expect(lines[0]).not.toContain("secret_digest");
        }
      } finally {
        if (previous === undefined) Deno.env.delete("CF_INSPECTOR_DECODER");
        else Deno.env.set("CF_INSPECTOR_DECODER", previous);
      }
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
      expect(inspection.writerUpdates).toEqual([]);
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
      expect(spaceMeta.batchHead).toBe(3);
      expect(batchLog[2]).toMatchObject({
        batch: 3,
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
        batch: 3,
        idempotency_key: "04".repeat(32),
      });
      expect(inspection.attempts[0]).toMatchObject({
        attempt: 1,
        reservation: { reserved_at_ms: 111 },
      });
      expect(inspection.responses[0]).toMatchObject({
        response: "Unknown",
        ingress: 2,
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
        events: [{
          ingress: 1,
          admitted_at_ms: 100,
          outcome: { Accepted: [9] },
        }],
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
      using approved = backup();
      const applied = new Deno.Command(fixture, {
        args: [approved.file, "--recorded-apply"],
      }).outputSync();
      if (!applied.success) {
        throw new Error(new TextDecoder().decode(applied.stderr));
      }
      const saved = inspectCompiledRowSpace(approved.file, undefined, decoder);
      expect(saved.writerUpdates[0]).toMatchObject({
        revision: 2,
        recorded: true,
        admittedBy: "owner",
        changes: [{
          relation: 7,
          field: null,
          before: [{ handler: 3, gesture: true }],
          after: [{
            handler: 3,
            gesture: true,
            action: "Post",
            surface: "Room",
            eventIntegrity: ["Room"],
          }],
        }],
      });
      using worker = backup();
      const sourceWorker = new Deno.Command(fixture, {
        args: [worker.file, "--worker"],
      }).outputSync();
      if (!sourceWorker.success) {
        throw new Error(new TextDecoder().decode(sourceWorker.stderr));
      }
      const sourceHistory = inspectCompiledRowSpace(
        worker.file,
        undefined,
        decoder,
      );
      expect(sourceHistory.writerUpdates[0]).toMatchObject({
        revision: 2,
        recorded: true,
        changes: saved.writerUpdates[0].changes,
      });
      expect(sourceHistory.succession).toHaveLength(1);
      expect(sourceHistory.succession[0]).toMatchObject({
        revision: 3,
        writerChanges: saved.writerUpdates[0].changes,
      });
      expect(sourceHistory.revisions[0].revision).toBe(3);
      using damaged = backup();
      const damagedRelease = new Deno.Command(fixture, {
        args: [damaged.file, "--damaged-release"],
      }).outputSync();
      if (!damagedRelease.success) {
        throw new Error(new TextDecoder().decode(damagedRelease.stderr));
      }
      const damagedBefore = hashes(damaged.dir);
      const partial = inspectCompiledRowSpace(damaged.file, undefined, decoder);
      expect(partial.plans[0].hash).toBe(plans[0].hash);
      expect(partial.writerUpdates).toHaveLength(1);
      expect(partial.writerUpdates[0]).toMatchObject({
        revision: 2,
        batch: 2,
        plan: plans[0].hash,
        admittedBy: "follow",
        owner: expect.stringMatching(/^did:/),
        recorded: false,
        error: "Missing or invalid retained executable",
      });
      expect(hashes(damaged.dir)).toEqual(damagedBefore);
      for (
        const [mode, executable, reason] of [
          ["--rejected-child", false, "EventPrediction"],
          ["--missing-child", null, "Missing retained plan"],
        ] as const
      ) {
        using imported = backup();
        const child = new Deno.Command(fixture, {
          args: [imported.file, mode],
        }).outputSync();
        if (!child.success) {
          throw new Error(new TextDecoder().decode(child.stderr));
        }
        const entry = inspectCompiledRowSpace(imported.file, undefined, decoder)
          .revisions[0];
        expect(entry.execution).toMatchObject({
          executable,
          plan: expect.not.stringMatching(String(entry.hash)),
          reason: expect.stringContaining(reason),
        });
      }
      using bare = backup();
      const created = new Deno.Command(fixture, {
        args: [bare.file, "--no-source"],
      }).outputSync();
      expect(created.success).toBe(true);
      const noSource = inspectCompiledRowSpace(bare.file, undefined, decoder);
      expect(noSource.revisions[0].revision).toBe(1);
      expect(noSource.plans[0]).toMatchObject({
        hash: plans[0].hash,
        source: null,
      });
    },
  );
});
