import { toFileUrl } from "@std/path";
import { applyCommit, close, open, read } from "@commonfabric/memory/v2/engine";

const engine = await open({ url: toFileUrl(Deno.args[0]) });
try {
  const id = "cutover-rehearsal/resume";
  applyCommit(engine, {
    sessionId: "resume",
    principal: "did:key:rehearsal",
    commit: {
      localSeq: 1,
      reads: { confirmed: [], pending: [] },
      operations: [{ op: "set", id, value: { value: "old writer resumed" } }],
    },
  });
  console.log(JSON.stringify(read(engine, { id })));
} finally {
  await close(engine);
}
