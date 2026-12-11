import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compositeKey,
  type Integer,
  type LocalRelation,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Comment {
  topic: string;
  body: string;
  postedAt: Integer;
  removed: boolean;
}

interface Draft extends Comment, Statement {}

interface Preference {
  topic: string;
}

interface State {
  comments: PerSpace<LocalRelation<Comment, "writer">>;
  drafts: PerUser<LocalRelation<Draft, "issuer", "issuer">>;
  preferences: PerUser<LocalRelation<Preference, "self", "self">>;
}

interface RecordComment extends Comment {
  key: string;
}

interface CommentCard {
  $key: string;
  caption: string;
  sentAt: Integer;
}

interface Readout {
  visibleComments: CommentCard[];
  visibleDrafts: Draft[];
  recordComment: Verb<RecordComment>;
  recordDraft: Verb<RecordComment>;
  chooseTopic: Verb<Preference>;
}

const comment = handler<RecordComment, Pick<State, "comments">>(
  (event, { comments }) => {
    comments.putKey(event.key, {
      topic: event.topic,
      body: event.body,
      postedAt: event.postedAt,
      removed: event.removed,
    });
  },
);
const draft = handler<RecordComment, Pick<State, "drafts">>(
  (event, { drafts }, { issuer }) => {
    drafts.putKey(compositeKey(issuer, event.key), {
      topic: event.topic,
      body: event.body,
      postedAt: event.postedAt,
      removed: event.removed,
    });
  },
);
const choose = handler<Preference, Pick<State, "preferences">>(
  (event, { preferences }, { issuer }) => {
    preferences.putKey(issuer, { topic: event.topic });
  },
);

export default pattern<State, Readout>(
  ({ comments, drafts, preferences }, { viewer }) => {
    const topic = preferences.field(viewer, "topic");
    const visibleComments = comments
      .filter((row) => row.topic === topic && !row.removed)
      .toSorted((left, right) => left.postedAt - right.postedAt)
      .map((row) => ({
        $key: rowKey(row),
        caption: row.body,
        sentAt: row.postedAt,
      }))
      .slice(0, 3);
    const visibleDrafts = drafts
      .filter((row) => row.topic === topic && !row.removed)
      .toSorted((left, right) => right.postedAt - left.postedAt).slice(0, 3);
    return {
      visibleComments,
      visibleDrafts,
      recordComment: comment({ comments }),
      recordDraft: draft({ drafts }),
      chooseTopic: choose({ preferences }),
    };
  },
);
