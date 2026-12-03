/**
 * `topics-export.ts` against a seeded snapshot, run the way an operator runs
 * it: as a subprocess, under a permission list that grants no right to start
 * a process.
 *
 * That framing carries the property this file exists to hold. The export
 * reads the store once through `@commonfabric/state-inspector` instead of
 * shelling out to `cf` per entity, which is the difference between 24 seconds
 * and days against the real Topics space — and a permission list is where
 * that choice becomes observable from outside a wall clock. Reading the store
 * needs FFI, the environment, and on a cold cache the network; spawning `cf`
 * needs `--allow-run`, which is withheld here, so a selection that went back
 * to a subprocess fails on its first read rather than merely taking hours.
 *
 * The rest of the assertions cover what the export must not quietly change
 * while getting faster: comment elements resolved to their stored content,
 * the annotated `$link` shape kept in the forensic copy, and a listing that
 * cannot cover the space refused rather than written out as if it had.
 */

import { expect } from "@std/expect";
import { Database } from "@db/sqlite";
import { fromFileUrl } from "@std/path";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { beforeAll, describe, it } from "@commonfabric/test-support/test";

import type { TopicsExport } from "./topics-rehearsal-lib.ts";

const SCRIPT = fromFileUrl(new URL("./topics-export.ts", import.meta.url));
const REPO_ROOT = fromFileUrl(new URL("../", import.meta.url));

/**
 * The permissions every run below is given — written out here rather than
 * read back from the shebang, so that reverting the script to a subprocess
 * per entity fails these tests instead of travelling with them.
 *
 * The two hosts are where `plug` fetches the SQLite library on a cold cache,
 * and they are here so that this list and the shebang can be asserted equal.
 * The runs below never reach them: seeding opens SQLite in this process
 * first, which leaves the library cached for the subprocess.
 */
const RUN_PERMISSIONS = [
  "--allow-read",
  "--allow-write",
  "--allow-env",
  "--allow-ffi",
  "--allow-net=github.com,release-assets.githubusercontent.com",
];

/** The `--allow-…` flags the script's own shebang declares, in order. */
function shebangPermissions(): string[] {
  return Deno.readTextFileSync(SCRIPT)
    .split("\n")[0]
    .split(/\s+/)
    .filter((word) => word.startsWith("--allow-"));
}

const SESSION = "session:did%3Akey%3AzTopicsDrill:s1";
const BOARD_IDENTITY = "MKlcErXYo-5CPTDJD2r1Gl08KwiWcxqxmuDGikVcTqk";
const TOPIC_IDENTITY = "uqb-PnkKp_PJYZ6F82dth3k5KNaZLzt9sBgFafbllkw";

const BOARD = "of:fid1:board";
const BOARD_ARGUMENT = "of:fid1:board-argument";
const TOPIC = "of:fid1:topic";
const TOPIC_ARGUMENT = "of:fid1:topic-argument";
const COMMENT = "of:fid1:comment";

/** A stored link, in the sigil form the engine writes. */
const link = (id: string) => ({ "/": { "link@1": { id } } });

const stream = { $stream: true };

/** The comment body an element of `comments` points at, never inlines. */
const COMMENT_VALUE = {
  author: { kind: "agent", name: "drill" },
  authorName: "drill (agent)",
  body: "first drill comment",
  sentAt: 1786913119000,
};

const TOPIC_BODY = "# Drill\n\n    indented code block\n\ntrailing prose";

/**
 * A board, one topic, their argument documents, the topic's one comment, and
 * a free cell that is none of those. Selection is by verb shape, so the two
 * pieces differ only in the keys their result offers.
 */
const ENTITIES: { id: string; document: Record<string, unknown> }[] = [
  {
    id: BOARD,
    document: {
      value: { $NAME: "Topics", addTopic: stream, topics: [link(TOPIC)] },
      patternIdentity: { identity: BOARD_IDENTITY, symbol: "default" },
      argument: link(BOARD_ARGUMENT),
    },
  },
  { id: BOARD_ARGUMENT, document: { value: { topics: [link(TOPIC)] } } },
  {
    id: TOPIC,
    document: {
      value: {
        $NAME: "Drill: alpha",
        addComment: stream,
        addLink: stream,
        setBody: stream,
      },
      patternIdentity: { identity: TOPIC_IDENTITY, symbol: "default" },
      argument: link(TOPIC_ARGUMENT),
    },
  },
  {
    id: TOPIC_ARGUMENT,
    document: {
      value: {
        title: "Drill: alpha",
        body: TOPIC_BODY,
        createdAt: 1786913118000,
        createdByName: "drill",
        comments: [link(COMMENT)],
        links: [],
        mentionable: link(BOARD_ARGUMENT),
      },
    },
  },
  { id: COMMENT, document: { value: COMMENT_VALUE } },
  { id: "of:fid1:unrelated", document: { value: "a free cell" } },
];

const SCHEMA = `
CREATE TABLE "commit" (
  seq INTEGER NOT NULL PRIMARY KEY, branch TEXT NOT NULL DEFAULT '',
  session_id TEXT NOT NULL, local_seq INTEGER NOT NULL,
  invocation_ref TEXT, authorization_ref TEXT,
  original JSON NOT NULL, resolution JSON NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE revision (
  branch TEXT NOT NULL DEFAULT '', id TEXT NOT NULL,
  scope_key TEXT NOT NULL DEFAULT 'space', seq INTEGER NOT NULL,
  op_index INTEGER NOT NULL, op TEXT NOT NULL, data JSON,
  commit_seq INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq, op_index)
);
CREATE TABLE head (
  branch TEXT NOT NULL, id TEXT NOT NULL,
  scope_key TEXT NOT NULL DEFAULT 'space', seq INTEGER NOT NULL,
  op_index INTEGER NOT NULL, op TEXT NOT NULL,
  PRIMARY KEY (branch, id, scope_key)
);
CREATE TABLE branch (
  name TEXT NOT NULL PRIMARY KEY DEFAULT '', parent_branch TEXT,
  fork_seq INTEGER, created_seq INTEGER NOT NULL DEFAULT 0,
  head_seq INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT 'active'
);
INSERT INTO branch (name, head_seq, status) VALUES ('', 999, 'active');`;

const SECOND_COMMENT = "of:fid1:second-comment";
const NESTED = "of:fid1:nested";

/**
 * A stored link to a path inside another document, naming the space and the
 * scope in `at` where it gives them.
 */
const linkAt = (
  id: string,
  path: string[],
  at: { space?: string; scope?: string } = {},
) => ({
  "/": { "link@1": { id, path, ...at } },
});

/** The space the seeded snapshot's file name names. */
const SEEDED_SPACE = "did:key:zSeededTopicsSpace";

/**
 * The topic's second comment, whose author is not a value of its own but a
 * link to the first comment's author: the shape a record takes when a write
 * set its field to another record's field.
 */
const SECOND_COMMENT_VALUE = {
  author: linkAt(COMMENT, ["author"]),
  authorName: "drill (agent)",
  body: "second drill comment",
  sentAt: 1786913120000,
};

/**
 * The fixture's entities with the topic holding a second comment, whose
 * author links `target` at `path` in the space and scope `at` names, and a
 * document holding a link inside an author for a link to point at.
 */
function withSecondComment(
  target: string,
  path: string[],
  at: { space?: string; scope?: string } = {},
): typeof ENTITIES {
  return [
    ...ENTITIES.map((entity) =>
      entity.id === TOPIC_ARGUMENT
        ? {
          id: entity.id,
          document: {
            value: {
              ...(entity.document.value as Record<string, unknown>),
              comments: [link(COMMENT), link(SECOND_COMMENT)],
            },
          },
        }
        : entity
    ),
    {
      id: SECOND_COMMENT,
      document: {
        value: { ...SECOND_COMMENT_VALUE, author: linkAt(target, path, at) },
      },
    },
    {
      id: NESTED,
      document: { value: { author: { kind: "agent", name: link(COMMENT) } } },
    },
  ];
}

const SECOND_TOPIC = "of:fid1:second-topic";
const SECOND_TOPIC_ARGUMENT = "of:fid1:second-topic-argument";
const REDIRECT = "of:fid1:redirect";
const REDIRECT_TO_REDIRECT = "of:fid1:redirect-to-redirect";

/**
 * The fixture's entities with a second topic, and the first topic's argument
 * holding `fields` as well, for a first topic that mentions the second.
 * `extra` adds documents for those mentions to link.
 */
function withSecondTopic(
  fields: Record<string, unknown>,
  extra: typeof ENTITIES = [],
): typeof ENTITIES {
  return [
    ...ENTITIES.map((entity) =>
      entity.id === TOPIC_ARGUMENT
        ? {
          id: entity.id,
          document: {
            value: {
              ...(entity.document.value as Record<string, unknown>),
              ...fields,
            },
          },
        }
        : entity
    ),
    {
      id: SECOND_TOPIC,
      document: {
        value: {
          $NAME: "Drill: beta",
          addComment: stream,
          addLink: stream,
          setBody: stream,
        },
        patternIdentity: { identity: TOPIC_IDENTITY, symbol: "default" },
        argument: link(SECOND_TOPIC_ARGUMENT),
      },
    },
    {
      id: SECOND_TOPIC_ARGUMENT,
      document: { value: { title: "Drill: beta", comments: [], links: [] } },
    },
    ...extra,
  ];
}

const COLLECTION_HANDLE = "of:fid1:collection-handle";
const COLLECTION_SLOT = "of:fid1:collection-slot";

/**
 * The fixture's entities with the board holding its topics in an indexed
 * collection, before its first create has written its `names` map: its input
 * holds a counter and no `topics` list,
 * its result links the collection's handle through a document whose whole
 * value is a link, and the topic's `board` input links the handle.
 */
function withCollectionBoard(): typeof ENTITIES {
  return [
    ...ENTITIES.map((entity) => {
      const value = entity.document.value as Record<string, unknown>;
      if (entity.id === BOARD) {
        return {
          id: entity.id,
          document: {
            ...entity.document,
            value: {
              $NAME: "Topics",
              addTopic: stream,
              board: link(COLLECTION_SLOT),
            },
          },
        };
      }
      if (entity.id === BOARD_ARGUMENT) {
        return { id: entity.id, document: { value: { lastNumber: 1 } } };
      }
      if (entity.id === TOPIC_ARGUMENT) {
        return {
          id: entity.id,
          document: {
            value: {
              ...value,
              shortName: "1",
              board: link(COLLECTION_HANDLE),
            },
          },
        };
      }
      return entity;
    }),
    { id: COLLECTION_SLOT, document: { value: link(COLLECTION_HANDLE) } },
    {
      id: COLLECTION_HANDLE,
      document: { value: { id: "fid1:collection-handle", tables: {} } },
    },
  ];
}

/** What {@link seed} writes, beyond the fixture's entities. */
interface SeedOptions {
  /** Adds a payload no reconstruction can read, which a `kind` scan drops
   * because it cannot classify it: the shape that makes a piece listing
   * cover less than the space. */
  undecodable?: boolean;

  /** Replaces the fixture's entities. */
  entities?: typeof ENTITIES;

  /** The space whose access-control document the store holds, as a store of
   * a space with an access list does; none when absent. */
  acl?: string;
}

/** Write the fixture space, each entity with its head. */
function seed(path: string, opts: SeedOptions = {}): void {
  const db = new Database(path, { create: true });
  db.exec(SCHEMA);
  const commit = db.prepare(
    `INSERT INTO "commit" (seq, session_id, local_seq, original, resolution)
     VALUES (?, ?, ?, '{}', '{"seq":0}')`,
  );
  const rev = db.prepare(
    `INSERT INTO revision (id, seq, op_index, op, data, commit_seq)
     VALUES (?, ?, 0, 'set', ?, ?)`,
  );
  const head = db.prepare(
    `INSERT INTO head (branch, id, seq, op_index, op)
     VALUES ('', ?, ?, 0, 'set')`,
  );
  const entities = [
    ...(opts.entities ?? ENTITIES),
    ...(opts.acl === undefined ? [] : [{
      id: `of:${opts.acl}`,
      document: { value: { [opts.acl]: "OWNER" } },
    }]),
  ];
  let seq = 0;
  for (const entity of entities) {
    seq++;
    commit.run(seq, SESSION, seq);
    rev.run(entity.id, seq, JSON.stringify(entity.document), seq);
    head.run(entity.id, seq);
  }
  if (opts.undecodable) {
    seq++;
    commit.run(seq, SESSION, seq);
    rev.run("of:fid1:corrupt", seq, "<<< not a document >>>", seq);
  }
  db.close();
}

interface ExportRun {
  code: number;
  stdout: string;
  stderr: string;
  outPath: string;
}

/**
 * Seed a space, export it, and return the process result. The seeding opens
 * SQLite in THIS process first, so the dynamic library is already cached by
 * the time the subprocess loads it and no run here depends on the network.
 *
 * The snapshot is named `fileName`, `<SEEDED_SPACE>.sqlite` by default, and
 * `args` follow the export's own on its command line.
 */
async function runExport(
  opts: SeedOptions & { fileName?: string; args?: string[] } = {},
): Promise<ExportRun> {
  const dir = await Deno.makeTempDir({ prefix: "topics-export-" });
  const dbPath = `${dir}/${opts.fileName ?? `${SEEDED_SPACE}.sqlite`}`;
  const outPath = `${dir}/export.json`;
  seed(dbPath, opts);
  const output = await runDenoCommandWithTemporaryLock({
    root: REPO_ROOT,
    args: (lockPath) => [
      "run",
      "--lock",
      lockPath,
      "--frozen=true",
      ...RUN_PERMISSIONS,
      SCRIPT,
      dbPath,
      "--out",
      outPath,
      ...(opts.args ?? []),
    ],
  });
  return {
    code: output.code,
    stdout: new TextDecoder().decode(output.stdout),
    stderr: new TextDecoder().decode(output.stderr),
    outPath,
  };
}

describe("topics-export", () => {
  describe("a seeded topics space", () => {
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport();
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("exits zero with no permission to start a process", () => {
      expect(run.stderr).not.toContain("NotCapable");
      expect(run.code).toBe(0);
    });

    it("declares that same permission list in its shebang", () => {
      expect(shebangPermissions()).toEqual(RUN_PERMISSIONS);
    });

    it("selects the topic by its verbs and records where it came from", () => {
      expect(exported.topics.map((t) => t.fid)).toEqual([TOPIC]);
      expect(exported.topics[0].patternIdentity).toBe(TOPIC_IDENTITY);
      expect(exported.topics[0].argumentId).toBe(TOPIC_ARGUMENT);
    });

    it("resolves a comment element to the content it links", () => {
      expect(exported.topics[0].content.comments).toEqual([COMMENT_VALUE]);
      expect(exported.topics[0].content.body).toBe(TOPIC_BODY);
    });

    it("keeps the annotated link shape in the forensic copy", () => {
      const raw = exported.topics[0].rawArgument as Record<string, unknown>;
      expect(raw.comments).toEqual([{ $link: { id: COMMENT } }]);
      expect(raw.mentionable).toEqual({ $link: { id: BOARD_ARGUMENT } });
    });

    it("records the board's membership links as links", () => {
      expect(exported.board?.fid).toBe(BOARD);
      expect(exported.board?.patternIdentity).toBe(BOARD_IDENTITY);
      expect(exported.board?.topicsLinks).toEqual([{ $link: { id: TOPIC } }]);
    });

    it("manifests every piece in the space and nothing that is not one", () => {
      expect(exported.manifest.map((m) => m.fid).sort()).toEqual([
        BOARD,
        TOPIC,
      ]);
    });

    it("summarizes the counts an operator cross-checks the manifest against", () => {
      expect(run.stdout).toContain("topics: 1  comments: 1  links: 0");
      expect(run.stdout).toContain("1 membership links");
    });

    it("records the space its file name names, and says it holds no access-control document to confirm it", () => {
      expect(exported.spaceDid).toBe(SEEDED_SPACE);
      expect(run.stdout).toContain(
        `space: ${SEEDED_SPACE}, from the file name; the snapshot holds no ` +
          "access-control document to confirm it",
      );
    });
  });

  describe("a comment whose author links another comment's author", () => {
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondComment(COMMENT, ["author"]),
      });
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("exits zero", () => {
      expect(run.stderr).toBe("");
      expect(run.code).toBe(0);
    });

    it("records the author the link reaches as the comment's author", () => {
      expect(exported.topics[0].content.comments).toEqual([
        COMMENT_VALUE,
        { ...SECOND_COMMENT_VALUE, author: COMMENT_VALUE.author },
      ]);
    });

    it("names the field it resolved", () => {
      expect(exported.topics[0].aliased).toEqual(["comments[1].author"]);
    });
  });

  describe("a comment whose author links a value holding a link", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondComment(NESTED, ["author"]),
      });
    });

    it("exits nonzero naming the link it cannot flatten", () => {
      expect(run.code).not.toBe(0);
      expect(run.stderr).toContain(
        "comments[1] holds a link at $.author.name",
      );
    });
  });

  describe("a comment whose author links within the snapshot's space", () => {
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondComment(COMMENT, ["author"], {
          space: SEEDED_SPACE,
          scope: "space",
        }),
      });
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("records the author the link reaches", () => {
      expect(run.stderr).toBe("");
      expect(exported.topics[0].content.comments[1]).toEqual({
        ...SECOND_COMMENT_VALUE,
        author: COMMENT_VALUE.author,
      });
    });
  });

  describe("a comment whose author links into another space", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondComment(COMMENT, ["author"], {
          space: "did:key:zOtherSpace",
        }),
      });
    });

    it("exits nonzero naming the link and the space it leads into", () => {
      expect(run.code).not.toBe(0);
      expect(run.stderr).toContain(
        "comments[1].author links into did:key:zOtherSpace",
      );
    });
  });

  describe("a comment whose author links into a user's instance", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondComment(COMMENT, ["author"], {
          space: SEEDED_SPACE,
          scope: "user",
        }),
      });
    });

    it("exits nonzero naming the link and the scope it leads into", () => {
      expect(run.code).not.toBe(0);
      expect(run.stderr).toContain(
        "comments[1].author links into the user scope",
      );
    });
  });

  describe("a mention linking a redirect document that links the topic", () => {
    // The address `addTopic` returns names a document whose whole value is a
    // link to the topic it created. A board that stored that address has
    // `mentioned` entries and `references` destinations linking it.
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondTopic(
          {
            mentioned: [link(REDIRECT), link(SECOND_TOPIC)],
            references: {
              "0": {
                destination: link(REDIRECT_TO_REDIRECT),
                modifiedTitle: false,
              },
            },
          },
          [
            { id: REDIRECT, document: { value: link(SECOND_TOPIC) } },
            { id: REDIRECT_TO_REDIRECT, document: { value: link(REDIRECT) } },
          ],
        ),
      });
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("exits zero", () => {
      expect(run.stderr).toBe("");
      expect(run.code).toBe(0);
    });

    it("records the topic each redirect reaches, through a chain of them too", () => {
      expect(exported.redirects).toEqual({
        [REDIRECT]: SECOND_TOPIC,
        [REDIRECT_TO_REDIRECT]: SECOND_TOPIC,
      });
    });

    it("keeps the entries as the links the topic stores", () => {
      const raw = exported.topics.find((topic) => topic.fid === TOPIC)
        ?.rawArgument as Record<string, unknown>;
      expect(raw.mentioned).toEqual([
        { $link: { id: REDIRECT } },
        { $link: { id: SECOND_TOPIC } },
      ]);
    });

    it("reports no link it could not follow", () => {
      expect(exported.unfollowed).toBeUndefined();
      expect(run.stdout).toContain("2 redirect document(s)");
    });

    it("counts the entries by what they link", () => {
      expect(run.stdout).toContain(
        "mentioned entries and reference destinations: 3; 1 link a topic, " +
          "2 follow redirects to one, 0 link another document, 0 link " +
          "another space or scope, 0 could not be followed, 0 are not links",
      );
    });
  });

  describe("a mention whose redirects reach no document", () => {
    const MISSING = "of:fid1:missing";
    const TO_MISSING = "of:fid1:to-missing";
    const LOOP_A = "of:fid1:loop-a";
    const LOOP_B = "of:fid1:loop-b";
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport({
        entities: withSecondTopic(
          { mentioned: [link(TO_MISSING), link(LOOP_A), link(COMMENT)] },
          [
            { id: TO_MISSING, document: { value: link(MISSING) } },
            { id: LOOP_A, document: { value: link(LOOP_B) } },
            { id: LOOP_B, document: { value: link(LOOP_A) } },
          ],
        ),
      });
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("exits zero", () => {
      expect(run.stderr).toBe("");
      expect(run.code).toBe(0);
    });

    it("lists a missing document and a cycle, and not a link to something that is no redirect", () => {
      expect(exported.unfollowed).toEqual([
        {
          topic: TOPIC,
          where: "mentioned[0]",
          id: TO_MISSING,
          reason: "missing",
        },
        { topic: TOPIC, where: "mentioned[1]", id: LOOP_A, reason: "cycle" },
      ]);
      expect(exported.redirects).toBeUndefined();
    });

    it("names each in the summary", () => {
      expect(run.stdout).toContain(
        `${TOPIC} mentioned[0] -> ${TO_MISSING} (missing)`,
      );
      expect(run.stdout).toContain(
        `${TOPIC} mentioned[1] -> ${LOOP_A} (cycle)`,
      );
    });

    it("counts the entries by what they link", () => {
      expect(run.stdout).toContain(
        "mentioned entries and reference destinations: 3; 0 link a topic, " +
          "0 follow redirects to one, 1 link another document, 0 link " +
          "another space or scope, 2 could not be followed, 0 are not links",
      );
    });
  });

  describe("a snapshot whose file name is not its space's DID", () => {
    // A snapshot an operator names, such as `topics-prod-<stamp>.sqlite`. The
    // redirect's link names the space, as the redirect `addTopic` returns does,
    // so only an export that knows the space can follow it.

    const FILE_NAME = "topics-new-20261120T2352Z.sqlite";
    const entities = withSecondTopic(
      { mentioned: [link(REDIRECT)] },
      [{
        id: REDIRECT,
        document: {
          value: linkAt(SECOND_TOPIC, [], {
            space: SEEDED_SPACE,
            scope: "space",
          }),
        },
      }],
    );

    describe("given no `--space`", () => {
      let run: ExportRun;

      beforeAll(async () => {
        run = await runExport({ entities, fileName: FILE_NAME });
      });

      it("exits nonzero naming `--space`", () => {
        expect(run.code).not.toBe(0);
        expect(run.stderr).toContain("refusing:");
        expect(run.stderr).toContain("name it with `--space <did>`");
      });

      it("writes no export beside the refusal", async () => {
        const wrote = await Deno.stat(run.outPath).then(() => true).catch(
          () => false,
        );
        expect(wrote).toBe(false);
      });
    });

    describe("given `--space` naming its space", () => {
      let run: ExportRun;
      let exported: TopicsExport;

      beforeAll(async () => {
        run = await runExport({
          entities,
          fileName: FILE_NAME,
          args: ["--space", SEEDED_SPACE],
        });
        if (run.code === 0) {
          exported = JSON.parse(await Deno.readTextFile(run.outPath));
        }
      });

      it("exits zero", () => {
        expect(run.stderr).toBe("");
        expect(run.code).toBe(0);
      });

      it("records the space `--space` names", () => {
        expect(exported.spaceDid).toBe(SEEDED_SPACE);
        expect(run.stdout).toContain(
          `space: ${SEEDED_SPACE}, from \`--space\``,
        );
      });

      it("records the topic a redirect whose link names the space reaches", () => {
        expect(exported.redirects).toEqual({ [REDIRECT]: SECOND_TOPIC });
        expect(run.stdout).toContain("1 follow redirects to one");
      });
    });
  });

  describe("a snapshot named for one space given `--space` naming another", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({ args: ["--space", "did:key:zOtherSpace"] });
    });

    it("exits nonzero naming both spaces", () => {
      expect(run.code).not.toBe(0);
      expect(run.stderr).toContain(
        "`--space` names `did:key:zOtherSpace` and the snapshot's file name " +
          `names \`${SEEDED_SPACE}\``,
      );
    });
  });

  describe("a snapshot holding its space's access-control document", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({ acl: SEEDED_SPACE });
    });

    it("exits zero and says the access-control document confirms the space", () => {
      expect(run.stderr).toBe("");
      expect(run.code).toBe(0);
      expect(run.stdout).toContain(
        `space: ${SEEDED_SPACE}, from the file name; the snapshot holds its ` +
          "access-control document",
      );
    });
  });

  describe("a snapshot holding another space's access-control document", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({ acl: "did:key:zOtherSpace" });
    });

    it("exits nonzero naming the space whose document it holds", () => {
      expect(run.code).not.toBe(0);
      expect(run.stderr).toContain(
        "the snapshot holds the access-control document of " +
          `\`did:key:zOtherSpace\` and not of \`${SEEDED_SPACE}\``,
      );
    });
  });

  describe("a board that holds its topics in an indexed collection", () => {
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport({ entities: withCollectionBoard() });
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("exits zero", () => {
      expect(run.stderr).toBe("");
      expect(run.code).toBe(0);
    });

    it("exports the topic with the number its own input stores", () => {
      expect(exported.topics.map((topic) => topic.fid)).toEqual([TOPIC]);
      expect(
        (exported.topics[0].rawArgument as Record<string, unknown>).shortName,
      ).toBe("1");
    });

    it("records an empty `names` map and an empty membership list", () => {
      expect(exported.board?.names).toEqual({});
      expect(exported.board?.topicsLinks).toEqual([]);
    });

    it("names the collection's handle document and counts the topics linking it", () => {
      expect(exported.board?.collection).toBe(COLLECTION_HANDLE);
      expect(run.stdout).toContain(
        `1 topics linking its collection ${COLLECTION_HANDLE}`,
      );
    });
  });

  describe("a board that numbers its topics in a `names` map", () => {
    let run: ExportRun;
    let exported: TopicsExport;

    beforeAll(async () => {
      run = await runExport({
        entities: ENTITIES.map((entity) =>
          entity.id === BOARD_ARGUMENT
            ? {
              id: entity.id,
              document: {
                value: { topics: [link(TOPIC)], names: { "1": link(TOPIC) } },
              },
            }
            : entity
        ),
      });
      if (run.code === 0) {
        exported = JSON.parse(await Deno.readTextFile(run.outPath));
      }
    });

    it("records the map, each number to the link it stores", () => {
      expect(run.code).toBe(0);
      expect(exported.board?.names).toEqual({ "1": { $link: { id: TOPIC } } });
      expect(exported.board?.collection).toBeUndefined();
    });
  });

  describe("a space whose piece listing cannot cover it", () => {
    let run: ExportRun;

    beforeAll(async () => {
      run = await runExport({ undecodable: true });
    });

    it("exits nonzero naming the entities it could not reconstruct", () => {
      expect(run.code).not.toBe(0);
      expect(run.stderr).toContain(
        "refusing: the piece listing does not cover the space",
      );
      expect(run.stderr).toContain("could not be reconstructed");
    });

    it("writes no export beside the refusal", async () => {
      const wrote = await Deno.stat(run.outPath).then(() => true).catch(() =>
        false
      );
      expect(wrote).toBe(false);
    });
  });
});
