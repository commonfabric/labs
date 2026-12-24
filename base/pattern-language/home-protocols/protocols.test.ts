import { expect } from "@std/expect";
import { dirname, fromFileUrl, join, resolve } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import {
  deriveProtocolEventId,
  type JoinClient,
  type LeaveClient,
  type OfferClient,
  runJoinProtocol,
  runLeaveProtocol,
  runOfferProtocol,
} from "./protocols.ts";

const spaceId = new Uint8Array(32).fill(3);
const invitationId = new Uint8Array(16).fill(5);
const receiver = new Uint8Array(32).fill(2);
const offer = {
  spaceId,
  invitationId,
  receiver,
  role: "reader",
  expiresAtMs: 100,
  note: "Welcome",
} as const;

// The package's hermetic unit lane has no subprocess permission.
const native =
  (await Deno.permissions.query({ name: "run", command: "cargo" })).state ===
    "granted";
const here = fromFileUrl(new URL(".", import.meta.url));
const core = fromFileUrl(new URL("../../../runtime/core/", import.meta.url));

/** Builds and verifies the locked Home plan and links the test to the same core. */
async function build(dir: string) {
  const target = resolve(
    Deno.env.get("CARGO_TARGET_DIR") ?? join(core, "target"),
  );
  const lib = join(target, "debug");
  const crates = ["compiler", "exec", "ir", "kernel", "store", "verify"];
  async function run(cmd: string, args: string[]) {
    const result = await new Deno.Command(cmd, { cwd: core, args }).output();
    if (!result.success) {
      throw new Error(new TextDecoder().decode(result.stderr));
    }
    return new TextDecoder().decode(result.stdout);
  }
  const artifacts = await run("cargo", [
    "build",
    "--offline",
    "--locked",
    "--message-format=json-render-diagnostics",
    "--target-dir",
    target,
    "--workspace",
    "--lib",
    "--bin",
    "commonfabric-compiler",
  ]);
  await run(join(lib, "commonfabric-compiler"), [
    "--compile",
    join(here, "main.tsx"),
    "--check-lock",
    join(here, "home.lock"),
    "--out-dir",
    dir,
  ]);
  await Deno.writeTextFile(join(dir, "fixture.rs"), fixture);
  // Each library's dependencies sit beside the files Cargo reports for them.
  const directories = new Set<string>();
  for (const line of artifacts.trim().split("\n")) {
    for (const file of JSON.parse(line).filenames ?? []) {
      directories.add(dirname(file));
    }
  }
  await run("rustc", [
    "--edition=2024",
    join(dir, "fixture.rs"),
    "-o",
    join(dir, "fixture"),
    ...[...directories].flatMap((path) => ["-L", "dependency=" + path]),
    ...crates.flatMap((name) => [
      "--extern",
      "commonfabric_core_" + name + "=" +
      join(lib, "libcommonfabric_core_" + name + ".rlib"),
    ]),
  ]);
}

type Call = (...fields: string[]) => Promise<string>;

/** Keeps only the two space writers alive while the test replaces clients. */
async function withSpaces(run: (call: Call) => Promise<void>) {
  const dir = await Deno.makeTempDir({ prefix: "home-protocols-" });
  try {
    await build(dir);
    const process = new Deno.Command(join(dir, "fixture"), {
      cwd: dir,
      stdin: "piped",
      stdout: "piped",
      stderr: "inherit",
    }).spawn();
    const input = process.stdin.getWriter();
    const output = process.stdout.pipeThrough(new TextDecoderStream())
      .getReader();
    try {
      await run(async (...fields) => {
        await input.write(new TextEncoder().encode(fields.join(" ") + "\n"));
        // Only one command is in flight. A reply may span multiple chunks.
        let reply = "";
        while (!reply.endsWith("\n")) {
          const chunk = await output.read();
          if (chunk.done) throw new Error("The native fixture exited early.");
          reply += chunk.value;
        }
        return reply.trimEnd();
      });
    } finally {
      await input.close();
      await output.cancel();
      expect((await process.status).success).toBe(true);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Checks each wire argument and interrupts only after the writer commits. */
function client(
  call: Call,
  cut?: "redeem" | "leave" | "offer-invite",
  expectedInvitation = invitationId,
): JoinClient<string> & LeaveClient & OfferClient {
  function step(id: Uint8Array, name: string) {
    expect(id).toEqual(deriveProtocolEventId(expectedInvitation, name));
    return id.toHex();
  }
  return {
    async invite(id, terms) {
      expect(terms).toEqual({
        ...offer,
        invitationId: expectedInvitation,
        uses: 1,
      });
      await call(
        "invite",
        step(id, "offer-invite"),
        terms.invitationId.toHex(),
        terms.note,
        terms.receiver.toHex(),
        String(terms.expiresAtMs),
      );
      if (cut === "offer-invite") throw new Error("Disconnected");
    },
    async deliverOffer(home, id, row) {
      expect(home).toEqual(receiver);
      await call(
        "deliverOffer",
        step(id, "deliver-offer"),
        row.invitationId,
        row.note,
        row.targetSpace,
      );
    },
    async redeem(space, id, invitation, secret) {
      expect(space).toEqual(spaceId);
      expect(invitation).toEqual(expectedInvitation);
      expect(secret).toBeUndefined();
      const reply = await call(
        "redeem",
        step(id, "redeem"),
        invitation.toHex(),
      );
      if (cut === "redeem") throw new Error("Disconnected");
      const [role, rootAddress] = reply.split(" ");
      if (role !== "reader") throw new Error("Unexpected redemption.");
      return { role, rootAddress };
    },
    async recordSpace(id, row) {
      await call(
        "recordSpace",
        step(id, "record-home-space"),
        row.role,
        row.rootAddress,
        row.spaceId,
        row.title,
      );
    },
    openRoot(space, id, address) {
      expect(space).toEqual(spaceId);
      step(id, "open-root");
      return call("open", address);
    },
    async membershipRow(space) {
      const id = await call("membership", space);
      return id === "absent" ? undefined : Uint8Array.fromHex(id);
    },
    async leave(space, id) {
      expect(space).toEqual(spaceId);
      await call("leave", id.toHex());
      if (cut === "leave") throw new Error("Disconnected");
    },
    async removeSpace(id, row) {
      expect(row.spaceId).toBe(spaceId.toHex());
      await call("removeSpace", id.toHex(), row.spaceId, row.membershipRowId);
    },
  };
}

/** Each device starts with only its own authenticated access and the space ID. */
async function leaveWithLostReply(call: Call, expected: string) {
  const sent: string[][] = [];
  const send: Call = (...fields) => {
    sent.push(fields);
    return call(...fields);
  };
  await expect(runLeaveProtocol(client(send, "leave"), spaceId))
    .rejects.toThrow("Disconnected");
  expect(await call("read", "spaces")).toBe(expected);
  await runLeaveProtocol(client(send), spaceId);
  expect(await call("read", "spaces")).toBe("");
  await runLeaveProtocol(client(send), spaceId);
  expect(await call("read", "spaces")).toBe("");
  const read = ["membership", spaceId.toHex()];
  const [, target, , , home] = sent;
  expect(sent).toEqual([read, target, read, target, home, read]);
  return [target[1], home[1]];
}

describe("Home protocols", () => {
  it("derives stable, domain-separated event IDs", () => {
    expect(deriveProtocolEventId(invitationId, "redeem").toHex()).toBe(
      "38ed2a1eafa289c2933e2938da4e1fcd1b2abf46e62f4101a4c2b8df7ea815ce",
    );
    expect(deriveProtocolEventId(new Uint8Array([1]), "ab")).not.toEqual(
      deriveProtocolEventId(new Uint8Array([1, 97]), "b"),
    );
  });

  it("includes the full Home row ID in both leave steps", async () => {
    const sent: string[][] = [];
    const row = "0102030405060708".repeat(4);
    const device = client((...fields) => {
      sent.push(fields);
      return Promise.resolve(fields[0] === "membership" ? row : "ok");
    });
    const subject = Uint8Array.fromHex(spaceId.toHex() + row);
    await runLeaveProtocol(device, spaceId);
    expect(sent).toEqual([
      ["membership", spaceId.toHex()],
      ["leave", deriveProtocolEventId(subject, "leave").toHex()],
      [
        "removeSpace",
        deriveProtocolEventId(subject, "remove-home-space").toHex(),
        spaceId.toHex(),
        row,
      ],
    ]);
  });

  it("rejects malformed membership references before either leave step", async () => {
    for (const length of [0, 31, 33]) {
      const device = client((verb) => {
        expect(verb).toBe("membership");
        return Promise.resolve("01".repeat(length));
      });
      await expect(runLeaveProtocol(device, spaceId)).rejects.toThrow(
        RangeError,
      );
    }
  });

  it("stops on a refusal before writing Home or opening a root", async () => {
    const sent: string[] = [];
    const refused = client((verb) => {
      sent.push(verb);
      if (verb === "membership") return Promise.resolve("02".repeat(32));
      throw new Error("Refused");
    });
    await expect(
      runJoinProtocol(refused, { spaceId, invitationId, title: "Room" }),
    ).rejects.toThrow("Refused");
    await expect(runLeaveProtocol(refused, spaceId)).rejects.toThrow(
      "Refused",
    );
    await expect(runOfferProtocol(refused, offer)).rejects.toThrow("Refused");
    expect(sent).toEqual(["redeem", "membership", "leave", "invite"]);
  });

  it("keeps a secret confined to redemption and stops on a Home failure", async () => {
    const secret = new Uint8Array(16).fill(123);
    const calls: string[] = [];
    await expect(runJoinProtocol({
      redeem(space, event, invitation, proof) {
        calls.push("redeem");
        expect([space, event, invitation, proof]).toEqual([
          spaceId,
          deriveProtocolEventId(invitationId, "redeem"),
          invitationId,
          secret,
        ]);
        return Promise.resolve({ role: "writer", rootAddress: "root" });
      },
      recordSpace(_event, row) {
        calls.push("recordSpace");
        expect(row).toEqual({
          role: "writer",
          rootAddress: "root",
          spaceId: spaceId.toHex(),
          title: "Room",
        });
        throw new Error("Home unavailable");
      },
      openRoot() {
        throw new Error("Unexpected subscription");
      },
    }, { spaceId, invitationId, title: "Room", secret })).rejects.toThrow(
      "Home unavailable",
    );
    expect(calls).toEqual(["redeem", "recordSpace"]);
  });

  it(
    "lists offline offers and recovers a lost leave reply on a fresh device before and after rejoining",
    { ignore: !native },
    async () => {
      await withSpaces(async (call) => {
        await expect(runOfferProtocol(client(call, "offer-invite"), offer))
          .rejects.toThrow("Disconnected");
        await runOfferProtocol(client(call), offer);
        await runOfferProtocol(client(call), offer);
        expect(await call("read", "activeOffers")).toBe(
          `fromPrincipal=issuer invitationId=${invitationId.toHex()} note=Welcome status=pending targetSpace=${spaceId.toHex()}`,
        );
        expect(await call("read", "inboxSummary")).toBe("1");

        const join = (device: JoinClient<string>) =>
          runJoinProtocol(device, {
            spaceId: spaceId.slice(),
            invitationId: invitationId.slice(),
            title: "Room",
          });
        await expect(join(client(call, "redeem"))).rejects.toThrow(
          "Disconnected",
        );
        expect(await call("read", "spaces")).toBe("");
        const expected = `joinedAt=42 role=reader rootAddress=${
          "04".repeat(32)
        } spaceId=${spaceId.toHex()} title=Room`;
        for (let attempt = 0; attempt < 3; attempt++) {
          expect(await join(client(call))).toBe("first");
          expect(await call("read", "spaces")).toBe(expected);
        }
        await call("acceptOffer", "06".repeat(32));
        expect(await call("read", "activeOffers")).toBe("");
        expect(await call("read", "inboxSummary")).toBe("0");

        await call(
          "deliverOffer",
          "07".repeat(32),
          "08".repeat(16),
          "Later",
          spaceId.toHex(),
        );
        expect(await call("read", "inboxSummary")).toBe("1");
        await call("dismissOffer", "09".repeat(32));
        expect(await call("read", "activeOffers")).toBe("");
        expect(await call("read", "inboxSummary")).toBe("0");

        const firstIds = await leaveWithLostReply(call, expected);
        const second = new Uint8Array(16).fill(10);
        const device = client(call, undefined, second);
        await runOfferProtocol(device, { ...offer, invitationId: second });
        expect(
          await runJoinProtocol(device, {
            spaceId,
            invitationId: second,
            title: "Room",
          }),
        ).toBe("first");
        expect(await call("read", "spaces")).toBe(expected);
        await call("acceptOffer", "0c".repeat(32));
        const before = await call("membership", spaceId.toHex());
        const third = new Uint8Array(16).fill(11);
        const next = client(call, undefined, third);
        const interleaved = client(call, undefined, second);
        const cleanup = interleaved.removeSpace;
        interleaved.removeSpace = async (id, row) => {
          expect(row.membershipRowId).toBe(before);
          await runOfferProtocol(next, { ...offer, invitationId: third });
          await runJoinProtocol(next, {
            spaceId,
            invitationId: third,
            title: "Room",
          });
          const after = await call("membership", row.spaceId);
          expect(after).not.toBe(before);
          await cleanup(id, row);
          expect(await call("membership", row.spaceId)).toBe(after);
          expect(await call("read", "spaces")).toBe(expected);
        };
        await runLeaveProtocol(interleaved, spaceId);
        const secondIds = await leaveWithLostReply(call, expected);
        expect(new Set([...firstIds, ...secondIds]).size).toBe(4);
      });
    },
  );
});

/** Native fixture compiled in the disposable test directory. */
const fixture = String.raw`
//! Local space writers and a verified Home instance for the protocol test.
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    Datum, Reference, Row, RowKey, Value, World, cfc,
    eval::Evaluator,
    runtime::{Destination, WritePolicy, apply_rows},
    space_instance::*,
    subs::{Delta, Subscription, SubscriptionManager},
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{
    Clearance, LabelDictionary, make_principal,
    trusted::{Evidence, SessionCrypto, Values},
};
use commonfabric_core_store::events::{Admission, EventAdmission, EventOutcome, EventTarget};
use commonfabric_core_store::{binding::Store, instances::Instance, schema::outcome::Disposition};
use commonfabric_core_verify::verify_plan;
use std::{
    fs,
    io::{self, BufRead},
};

const ISSUER: PrincipalId = PrincipalId([1; 32]);
const OWNER: PrincipalId = PrincipalId([2; 32]);
const TARGET: [u8; 32] = [3; 32];
const ROOT: [u8; 32] = [4; 32];

fn session(principal: PrincipalId) -> Session {
    Session { principal, session_signing_key: principal.0, acts_for: false }
}

// Deterministic test signatures bind the review to the exact terms.
struct Reviews;
impl SessionCrypto for Reviews {
    fn verify_principal(&self, key: &[u8; 32], bytes: &[u8], signature: &[u8]) -> bool {
        signature == content_hash(&[key.as_slice(), bytes].concat())
    }
    fn decode(&self, _: &str) -> Option<Evidence> {
        unreachable!()
    }
    fn disclosure_digest(&self, _: &Values) -> String {
        unreachable!()
    }
}

fn reviewed(space: &mut SpaceInstance, actor: PrincipalId, event: &[u8], verb: SpaceVerb<'_>) {
    let space_id = space.space_id();
    let nonce =
        space.reviews().issue_nonce(space_id, verb.id(), actor, false, 1, 40).unwrap().nonce;
    let review = Review {
        space_id,
        verb_id: verb.id(),
        args_digest: verb.args_digest(),
        nonce,
        gesture_time_ms: 2,
        surface: ReviewSurface::Terminal,
    };
    let signature =
        content_hash(&[actor.0.to_vec(), space_review_signing_bytes(&review)].concat()).to_vec();
    let outcome = space
        .invoke(
            &Reviews,
            session(actor),
            event,
            verb,
            Some(&ReviewEvidence { review, signature }),
            10,
        )
        .unwrap();
    assert!(matches!(outcome.disposition, Disposition::Committed { .. }), "{outcome:?}");
}

fn create(
    file: &str,
    space_id: [u8; 32],
    first_owner: PrincipalId,
    lineage: LineageId,
) -> SpaceInstance {
    SpaceInstance::create(
        Store::open(file).unwrap(),
        Genesis { space_id, first_owner, root_lineage: Some(lineage), created_at_ms: 1 },
        true,
    )
    .unwrap()
}

fn text(value: &str) -> Value {
    Value::Text(value.into())
}

struct Pattern<'a> {
    plan: &'a ExecutablePlan,
    lock: &'a PlanLock,
    world: World,
    labels: LabelDictionary,
}

impl<'a> Pattern<'a> {
    fn new(plan: &'a ExecutablePlan, lock: &'a PlanLock, owner: &str) -> Self {
        let mut world = World::default();
        let labels = LabelDictionary::new();
        let public = labels.public();
        let policy = WritePolicy { ceiling: public.clone(), integrity: None };
        for (&id, definition) in &plan.policies {
            assert!(definition.confidentiality.clauses.is_empty());
            world.policies.insert(id, public.clone());
        }
        for (&id, def) in &plan.relations {
            world.existence.insert(id, public.clone());
            world.destinations.insert(Destination::Membership(id), policy.clone());
            for &field in def.fields.keys() {
                world.field_labels.insert((id, field), public.clone());
                world.destinations.insert(Destination::Field(id, field), policy.clone());
            }
        }
        let relation = RelationId(lock.relations.active["entry#Home/PerSpace"]);
        let key = RowKey { relation, id: Id::from_bytes([7; 32]) };
        let field = FieldId(lock.fields[&relation.0].active["owner"]);
        let principal = Datum::new(Value::Principal(owner.into()), public.clone());
        world
            .rows
            .insert(key.clone(), Row { existence: public, fields: [(field, principal)].into() });
        world.partitions.insert(key.clone(), vec![1]);
        for prefix in ["input", "state"] {
            let input = InputId(lock.exports.active[&format!("{prefix}:entry#Home.owner")]);
            world.inputs.insert(input, (key.clone(), field));
        }
        Self { plan, lock, labels, world }
    }

    fn viewer(&self, name: &str) -> cfc::Session {
        cfc::Session::authenticated(
            name.into(),
            self.labels.public(),
            Clearance::new(&make_principal(0, &[]), &[], Default::default()),
            vec![1],
            vec![],
            42,
        )
    }

    // Evaluate a server projection without opening a subscription.
    fn project(&mut self, name: &str, viewer: &str) -> Value {
        let verified = verify_plan(self.plan).unwrap();
        let session = self.viewer(viewer);
        let identity = SpaceIdentity::new(&OWNER.0);
        let (bindings, authority) = Default::default();
        let eval =
            Evaluator::new(&verified, &self.world, &session, &identity, &bindings, &authority);
        let view = ViewId(self.lock.views.active[&format!("entry#Home.{name}")]);
        let output = eval
            .query(
                self.plan.views[&view].query,
                &[],
                &mut self.labels,
                1_000_000,
                &mut Default::default(),
            )
            .unwrap();
        let Value::Record(fields) = &*output.rows[0].record.value else { panic!() };
        (*fields.values().next().unwrap().value).clone()
    }

    fn role(&mut self, verb: &str) -> Role {
        let Value::Record(roles) = self.project("verbRoles", "installer") else { panic!() };
        // Structural event and output records use lexicographic field order.
        let verbs = ["acceptOffer", "deliverOffer", "dismissOffer", "recordSpace", "removeSpace"];
        let index = verbs.iter().position(|v| *v == verb).unwrap() as u32;
        let value = &*roles[&index].value;
        if *value == text("sender") {
            Role::Sender
        } else {
            assert_eq!(*value, text("owner"));
            Role::Owner
        }
    }

    fn send(
        &mut self,
        events: &mut EventAdmission<'_>,
        home: &SpaceInstance,
        actor: PrincipalId,
        verb: &str,
        id: [u8; 32],
        fields: Vec<Value>,
    ) {
        let role = self.role(verb);
        assert_eq!(role == Role::Sender, verb == "deliverOffer");
        assert!(home.admits_verb(actor, Some(role)));
        let verified = verify_plan(self.plan).unwrap();
        let session = self.viewer(if actor == OWNER { "owner" } else { "issuer" });
        let identity = SpaceIdentity::new(&OWNER.0);
        let (bindings, authority) = Default::default();
        let eval =
            Evaluator::new(&verified, &self.world, &session, &identity, &bindings, &authority);
        let handler = self
            .plan
            .interface
            .verbs
            .values()
            .find(|v| v.name.current == Text::from(verb))
            .unwrap()
            .handler;
        assert_eq!(self.plan.interface.sender_handlers.contains(&handler), verb == "deliverOffer");
        let target = EventTarget { instance: [5; 32], handler: handler.0, owning_row: None };
        let event = match events.admit(actor, target, Some(id.to_vec()), 42, 42).unwrap() {
            Admission::New(event) => event,
            Admission::Redelivery { outcome, .. } => {
                assert_eq!(outcome, b"committed");
                return;
            }
            other => panic!("Unexpected admission {other:?}"),
        };
        let public = self.labels.public();
        let record = fields
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as u32, Datum::new(v, public.clone())))
            .collect();
        let mut args = vec![Datum::new(Value::Record(record), public)];
        for input in self.plan.handlers[&handler].state.values() {
            args.push(eval.input(*input, &mut self.labels).unwrap());
        }
        let changes =
            eval.handler(handler, args, event.ingress(), &mut self.labels, 1_000_000).unwrap();
        let owner = self.viewer("owner");
        home.check_sender_commit(
            actor,
            Some(role),
            changes.iter().map(|c| self.labels.resolve(&c.label).unwrap()),
            |principal, label| principal == OWNER && owner.clearance().allows(label),
        )
        .unwrap();
        let receipt = EventOutcome { event: &event, outcome: b"committed" };
        events.write_batch(event.ingress(), &[receipt], |_| Ok(())).unwrap();
        events.clear_completed_retries();
        apply_rows(&mut self.world, &changes, &[1]);
    }

    fn read(&mut self, home: &SpaceInstance, view: &str) -> String {
        let frame = self.first(home, [5; 32], view);
        if view == "activeOffers" {
            let relation = RelationId(self.lock.relations.active["entry#Home.offers"]);
            return frame.iter().map(|delta| {
                let Delta::Insert { row, record, .. } = delta else { panic!() };
                let key = RowKey { relation, id: *row };
                let Value::Record(fields) = &*record.value else { panic!() };
                assert_eq!(fields.len(), self.lock.fields[&relation.0].active.len());
                for (&id, value) in fields {
                    assert_eq!(value.value, self.world.rows[&key].fields[&FieldId(id)].value);
                }
                self.describe_row(home, &key)
            }).collect::<Vec<_>>().join(",");
        }
        let [Delta::Insert { record, .. }] = frame.as_slice() else { panic!() };
        let Value::Record(fields) = &*record.value else { panic!() };
        match &*fields.values().next().unwrap().value {
            Value::Number(n) => f64::from_bits(n.bits()).to_string(),
            Value::Array(rows) => rows
                .iter()
                .map(|r| {
                    let value = match &*r.value {
                        Value::Record(fields) => &*fields[&0].value,
                        other => other,
                    };
                    let Value::Reference(Reference::Row(key)) = value else { panic!() };
                    self.describe_row(home, key)
                })
                .collect::<Vec<_>>()
                .join(","),
            _ => panic!("Unexpected projection for {view}"),
        }
    }

    fn describe_row(&self, home: &SpaceInstance, key: &RowKey) -> String {
        let row = &self.world.rows[key];
        let mut values = vec![];
        for (name, &id) in &self.lock.fields[&key.relation.0].active {
            let datum = &row.fields[&FieldId(id)];
            let label = self.labels.resolve(&datum.label).unwrap();
            assert!(self.viewer("owner").clearance().allows(label));
            let issuer = self.viewer("issuer");
            assert!(
                home.check_row_read(
                    ISSUER,
                    RowViewer { user: "issuer", clearance: issuer.clearance() },
                    Some(label)
                )
                .is_err()
            );
            let value = match &*datum.value {
                Value::Principal(s) | Value::Text(s) => {
                    String::from_utf16(&s.to_utf16()).unwrap()
                }
                Value::Number(n) => f64::from_bits(n.bits()).to_string(),
                _ => panic!(),
            };
            values.push(format!("{name}={value}"));
        }
        values.join(" ")
    }

    fn first(&mut self, space: &SpaceInstance, instance: [u8; 32], view: &str) -> Vec<Delta> {
        assert!(admits_message(space.role(OWNER), SpaceMessageKind::Subscribe, true));
        let verified = verify_plan(self.plan).unwrap();
        let session = self.viewer("owner");
        let identity = SpaceIdentity::new(&space.space_id());
        let (bindings, authority) = Default::default();
        let eval =
            Evaluator::new(&verified, &self.world, &session, &identity, &bindings, &authority);
        let request = Subscription {
            space: space.space_id().to_vec(),
            instance: instance.to_vec(),
            plan: verified.hash(),
            view: ViewId(self.lock.views.active[&format!("entry#Home.{view}")]),
            session: session.clone(),
            display: session.clearance().clone(),
            parameters: vec![],
            window: Default::default(),
        };
        let delivery = SubscriptionManager::default()
            .subscribe(1, request, &eval, &mut self.labels, &mut Default::default(), 1_000_000)
            .unwrap();
        assert!(
            delivery.deltas.iter().all(|d| matches!(d, Delta::Insert { .. })),
            "{:?}",
            delivery.deltas
        );
        delivery.deltas
    }
}

fn bytes<const N: usize>(hex: &str) -> [u8; N] {
    assert_eq!(hex.len(), N * 2);
    std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
}

fn main() {
    let lock = PlanLock::parse(&fs::read_to_string("root.lock").unwrap()).unwrap();
    let (plan, hash) = decode_hashed_executable(&fs::read("root.plan").unwrap()).unwrap();
    assert_eq!(verify_plan(&plan).unwrap().hash(), hash);
    let lineage = LineageId(bytes(&lock.lineage));
    let mut home = create("home.sqlite", OWNER.0, OWNER, lineage);
    reviewed(&mut home, OWNER, &[9; 32], SpaceVerb::Grant(Subject::Everyone, Role::Sender));
    assert!(!home.admits_verb(ISSUER, Some(Role::Owner)));
    assert!(!admits_message(home.role(ISSUER), SpaceMessageKind::Subscribe, true));
    let mut store = create("target.sqlite", TARGET, ISSUER, lineage).into_store().unwrap();
    store.prepare_instances().unwrap();
    store
        .write(|w| {
            w.initialize_root(Some(ISSUER))?;
            w.install_root_candidate(Instance {
                id: Id::from_bytes(ROOT),
                plan: hash,
                owner: None,
                lineage,
            })?;
            w.set_root(Some(Id::from_bytes(ROOT)))
        })
        .unwrap();
    drop(store);
    let mut target = SpaceInstance::open(Store::open("target.sqlite").unwrap(), true).unwrap();
    target.set_invitation_settings(InvitationSettings {
        invitation_by_secret: false,
        max_lifetime_ms: 100,
    });
    let mut events =
        EventAdmission::open(Store::open("receipts.sqlite").unwrap(), Default::default(), 0, |_| Ok(()))
            .unwrap();
    let mut directory = Pattern::new(&plan, &lock, "owner");
    let mut root = Pattern::new(&plan, &lock, "issuer");
    assert_eq!(plan.interface.verbs.len(), 5);
    assert_eq!(plan.relations.len(), 3);
    assert_eq!(plan.views.len(), 7);
    let digest = hash.0.map(|b| format!("{b:02x}")).concat();
    eprintln!(
        "Verified Home {digest} ({} queries, {} handlers, {} templates)",
        plan.queries.len(),
        plan.handlers.len(),
        plan.templates.len()
    );
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let args = line.split_whitespace().collect::<Vec<_>>();
        let reply = match args.as_slice() {
            ["invite", event, id, note, receiver, expires] => {
                reviewed(
                    &mut target,
                    ISSUER,
                    &bytes::<32>(event),
                    SpaceVerb::Invite(Invite {
                        id: bytes(id),
                        role: Role::Reader,
                        addressee: Some(PrincipalId(bytes(receiver))),
                        max_uses: 1,
                        expires_at_ms: expires.parse().unwrap(),
                        note,
                        space_name: None,
                        inviter_name: None,
                        secret: None,
                    }),
                );
                "ok".into()
            }
            ["deliverOffer", event, id, note, space] => {
                directory.send(
                    &mut events,
                    &home,
                    ISSUER,
                    "deliverOffer",
                    bytes(event),
                    vec![text(id), text(note), text(space)],
                );
                // The writer can project pending offers with no receiver connected.
                assert_eq!(
                    directory.project("inboxSummary", "owner"),
                    Value::Number(Number::new(1.))
                );
                assert_eq!(
                    directory.project("inboxSummary", "issuer"),
                    Value::Number(Number::new(0.))
                );
                "ok".into()
            }
            ["redeem", event, id] => {
                let result = target
                    .redeem(session(OWNER), &bytes::<32>(event), bytes(id), None, 20)
                    .unwrap();
                assert_eq!(result.role, Role::Reader);
                assert_eq!(result.root_instance, Some(ROOT));
                let receipts = target.redemptions(ISSUER).unwrap();
                assert_eq!(receipts.iter().filter(|r| r.invitation_id == bytes(id)).count(), 1);
                let invitations = target.invitations(ISSUER, 20).unwrap();
                let invitation = invitations.iter().find(|i| i.id == bytes(id)).unwrap();
                assert_eq!(invitation.remaining_uses, 0);
                let address = result.root_instance.unwrap().map(|b| format!("{b:02x}")).concat();
                format!("reader {address}")
            }
            ["recordSpace", event, role, address, space, title] => {
                directory.send(
                    &mut events,
                    &home,
                    OWNER,
                    "recordSpace",
                    bytes(event),
                    vec![text(role), text(address), text(space), text(title)],
                );
                "ok".into()
            }
            ["open", address] => {
                assert_eq!(bytes::<32>(address), ROOT);
                assert!(!root.first(&target, ROOT, "[UI]").is_empty());
                "first".into()
            }
            ["membership", space] => {
                let Value::Array(entries) = directory.project("spaces", "owner") else { panic!() };
                let mut matches = entries.iter().filter_map(|entry| {
                    let Value::Record(projection) = &*entry.value else { panic!() };
                    let Value::Reference(Reference::Row(key)) = &*projection[&0].value else { panic!() };
                    let field = FieldId(lock.fields[&key.relation.0].active["spaceId"]);
                    let value = &directory.world.rows[key].fields[&field].value;
                    assert_eq!(value, &projection[&1].value);
                    (**value == text(space)).then_some(key.id)
                });
                let id = matches.next();
                assert!(matches.next().is_none());
                match id {
                    Some(id) => id.as_bytes().map(|b| format!("{b:02x}")).concat(),
                    None => {
                        assert_eq!(target.role(OWNER), None);
                        "absent".into()
                    }
                }
            }
            ["leave", event] => {
                let outcome = target
                    .invoke(
                        &Reviews,
                        session(OWNER),
                        &bytes::<32>(event),
                        SpaceVerb::Leave,
                        None,
                        30,
                    )
                    .unwrap();
                if !matches!(outcome.disposition, Disposition::Committed { .. }) {
                    assert_eq!(outcome, not_found(&bytes::<32>(event)));
                }
                assert_eq!(target.role(OWNER), None);
                "ok".into()
            }
            ["removeSpace", event, space, membership] => {
                let key = RowKey {
                    relation: RelationId(lock.relations.active["entry#Home.spaces"]),
                    id: Id::from_bytes(bytes(membership)),
                };
                directory.send(
                    &mut events,
                    &home,
                    OWNER,
                    "removeSpace",
                    bytes(event),
                    vec![Value::Reference(Reference::Row(key)), text(space)],
                );
                "ok".into()
            }
            ["read", view] => directory.read(&home, view),
            [verb @ ("acceptOffer" | "dismissOffer"), event] => {
                let rel = RelationId(lock.relations.active["entry#Home.offers"]);
                let pending = directory.first(&home, [5; 32], "activeOffers");
                let [Delta::Insert { row: id, .. }] = pending.as_slice() else { panic!() };
                let row = &RowKey { relation: rel, id: *id };
                directory.send(
                    &mut events,
                    &home,
                    OWNER,
                    verb,
                    bytes(event),
                    vec![Value::Reference(Reference::Row(row.clone()))],
                );
                let status = FieldId(lock.fields[&rel.0].active["status"]);
                assert_eq!(
                    *directory.world.rows[row].fields[&status].value,
                    text(if *verb == "acceptOffer" { "accepted" } else { "dismissed" })
                );
                "ok".into()
            }
            _ => panic!("unknown command"),
        };
        println!("{reply}");
    }
}
`;
