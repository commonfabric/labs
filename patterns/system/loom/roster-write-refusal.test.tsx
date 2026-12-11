/**
 * The Loom's roster is written only by `addParticipant`, whoever holds its
 * cell: a direct write is refused, and leaves the participants as they were.
 * How the refusal is reported differs by runner: `cf test` reports a CFC
 * policy warning, and the pattern-test runner continuous integration uses,
 * which runs with server execution off, a runtime error. So the test tolerates
 * either, and holds to what is left on the roster.
 */
import {
  action,
  assert,
  type Confidential,
  pattern,
  TESTS,
  Writable,
} from "commonfabric";
import Loom from "./main.tsx";
import type { ParticipantRoster } from "./schemas.tsx";

type TestProfile = Confidential<
  { name?: string; avatar?: string },
  readonly ["loom-test-profile"]
>;

export default pattern(() => {
  const participants = Writable.of<ParticipantRoster>({});
  const loom = Loom({ participants });
  const member = Writable.of<TestProfile>({ name: "Member" });
  const stranger = Writable.of<TestProfile>({ name: "Stranger" });
  const join = action(() => loom.addParticipant.send({ profile: member }));
  const directWrite = action(() => participants.key("items").set([stranger]));
  return {
    allowRuntimeErrors: true,
    allowConsoleWarnings: true,
    [TESTS]: [
      { action: join },
      { action: directWrite },
      // A replacing write would also leave one entry; only its identity
      // tells a refused write from an accepted one.
      {
        assertion: assert(() =>
          (loom.participants ?? []).length === 1 &&
          (loom.participants ?? [])[0].equals(member)
        ),
      },
    ],
  };
});
