/** Checks profile identity, roster access defaults, and role endorsement. */

import { test } from "@commonfabric/pattern-language/test";

import Certification from "./certification.fixture.ts";
import Project from "./project.ts";

/** Two profiles with the same name have independent grants. */
export const identity = test("grants follow profile identity", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const project = Project({});
  return [
    owner.sees(project.open, true),
    owner.sees(project.names, []),
    owner.sees(project.hasRole, false),
    owner.sends(project.addProfile, { name: "Alex" }),
    owner.sends(project.addProfile, { name: "Alex" }),
    writer.sends(
      project.grant,
      ({ read }) => ({ subject: read(project.profiles)[0] }),
    ).refused("policy"),
    owner.sees(project.names, []),
    owner.sees(project.open, true),
    owner.sends(
      project.grant,
      ({ read }) => ({ subject: read(project.profiles)[0] }),
    ),
    owner.sees(project.names, ["Alex"]),
    owner.sees(project.open, false),
    owner.sends(
      project.grant,
      ({ read }) => ({ subject: read(project.profiles)[0] }),
    ),
    owner.sees(project.names, ["Alex"]),
    owner.sees(project.hasRole, false),
    owner.sends(
      project.select,
      ({ read }) => ({ subject: read(project.profiles)[0] }),
    ),
    owner.sees(project.hasRole, true),
    writer.sends(
      project.select,
      ({ read }) => ({ subject: read(project.profiles)[1] }),
    ),
    writer.sees(project.hasRole, false),
    owner.sees(project.hasRole, true),
    owner.sends(
      project.grant,
      ({ read }) => ({ subject: read(project.profiles)[1] }),
    ),
    writer.sees(project.hasRole, true),
    owner.sees(project.names, ["Alex", "Alex"]),
  ];
});

/** Explicit policy wins both before and after the first grant. */
export const overrides = test("explicit access overrides roster size", (t) => {
  const owner = t.owner("Ada");
  const closed = Project({ everyoneIsAdmin: false });
  const open = Project({ everyoneIsAdmin: true });
  return [
    owner.sees(closed.open, false),
    owner.sees(open.open, true),
    owner.sends(closed.addProfile, { name: "Ben" }),
    owner.sends(open.addProfile, { name: "Bea" }),
    owner.sends(
      closed.grant,
      ({ read }) => ({ subject: read(closed.profiles)[0] }),
    ),
    owner.sends(
      open.grant,
      ({ read }) => ({ subject: read(open.profiles)[0] }),
    ),
    owner.sees(closed.names, ["Ben"]),
    owner.sees(open.names, ["Bea"]),
    owner.sees(closed.open, false),
    owner.sees(open.open, true),
  ];
});

/** Neither owner membership nor a matching data shape proves endorsement. */
export const certified =
  test("only the creator's authorized grant certifies the assignment", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const peer = t.owner("Clara");
    const cert = Certification({
      input: { subject: { name: "Alex" }, displayName: "Maintainer" },
      role: { subject: { name: "Uncertified" }, displayName: "Uncertified" },
      receipt: { subject: { name: "" }, displayName: "" },
      used: { subject: { name: "" }, displayName: "" },
    });
    return [
      writer.sends(cert.grant, undefined).refused("policy"),
      peer.sends(cert.grant, undefined).refused("policy"),
      owner.sends(cert.otherWriter, undefined).refused("policy"),
      owner.sends(cert.use, undefined).refused("policy"),
      owner.sees(cert.receipt, ""),
      owner.sees(cert.roleName, "Uncertified"),
      owner.sends(cert.grant, undefined),
      writer.sends(cert.use, undefined),
      owner.sees(cert.receipt, "Maintainer"),
      owner.sees(cert.roleName, "Maintainer"),
      owner.sees(cert.display, "Maintainer"),
      owner.sees(cert.subjectName, "Alex"),
    ];
  });

// CI runs a pattern test only if its file changes.
