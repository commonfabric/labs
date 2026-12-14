/** Structural contracts and reader policies for independently loaded chat extensions. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  type InstanceRef,
  type JSX,
  type PatternRef,
  type PerSession,
  type PerUser,
  type Principal,
  type Statement,
  type Text,
  type TrustedActionUiContract,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";

/** Read access for the enclosing conversation's participants. */
export type Participants = readonly [
  { type: "https://commonfabric.org/cfc/survey/ChatParticipant" },
];

/** Personal data whose scope alone would grant no privacy. */
export type Private<T> = Confidential<
  T,
  readonly [
    {
      type: "https://commonfabric.org/cfc/atom/User";
      subject: CurrentPrincipal;
    },
  ]
>;

/** Evidence that the author is a moderator of the receiving chat. */
export type ModeratorAuthored = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/PolicyCertified";
    policy: "ModeratorAuthored";
  },
];

/** Minimum exports of a posted instance. */
export interface MessageBody<Summary extends string = string> {
  /** Fallback display and search field. */
  summary: Summary;

  /** Viewer-independent ordering value. */
  activity: number;

  /** Optional write through the owner's policy. */
  pinned?: Writable<boolean>;

  /** Source for anchors owned by other instances. */
  text?: Text;

  /** Rich display provided by the body. */
  [UI]?: JSX.Element;
}

/** Inputs supplied anew for each use of an installed reference. */
export interface ReactionInput {
  /** Shared body of the selected occurrence. */
  message: InstanceRef<MessageBody<string>>;

  /** Publication bound to the opening participant and occurrence. */
  publish: Verb<void>;
}

/** Display common to drafts and published reactions. */
export interface Reaction {
  /** Editor or published content. */
  [UI]: JSX.Element;
}

/** Picker entry supplied by a participant with installation rights. */
export type Installation = {
  /** Label carried along on adoption. */
  name: string;

  /** Configured reference awaiting the host's inputs. */
  kind: PatternRef<ReactionInput, Reaction>;
};

/** Live membership consulted at the time of acceptance. */
export interface Team {
  /** Group name shown with a published offer. */
  name: string;

  /** Principals who may accept. */
  members: Principal[];
}

/** One appearance of a body in the conversation. */
export interface Message<Summary extends string = string> {
  /** Principal who sent the post. */
  poster: Principal;

  /** Original instance, shared across repeated posts. */
  body: InstanceRef<MessageBody<Summary>>;

  /** Disclosure state for this occurrence in the current session. */
  expanded: PerSession<Default<boolean, false>>;

  /** Personal suppression of this occurrence. */
  hidden: PerUser<Private<Default<boolean, false>>>;

  /** Shared distinction for messages with moderator evidence. */
  featured: Default<boolean, false>;
}

/** Statement reserved before its bound publication verb is constructed. */
export interface ReactionRow extends Statement {
  /** Occurrence that owns this discussion. */
  message: Message<string>;

  /** Picker label at the time of opening. */
  name: string;

  /** Reference passed on adoption. */
  kind: PatternRef<ReactionInput, Reaction>;

  /** Whether other participants may see the instance. */
  published: boolean;

  /** Draft visible in the session that opened it. */
  openHere: PerSession<Private<Default<boolean, false>>>;

  /** Filled in the same event that reserves the row. */
  reaction?: InstanceRef<Reaction>;
}

/** Minimum destination for an adoption. */
export interface InstallTarget {
  /** Adds a configured choice to this conversation. */
  install: Verb<Installation>;
}

/** Gesture binding the selected reaction to its destination. */
export type Adoption = TrustedActionUiContract<
  {
    /** Source of the configured reference. */
    reaction: ReactionRow;

    /** Recipient that checks its own installation rights. */
    destination: InstanceRef<InstallTarget>;
  },
  "Adopt",
  "ChatAdoption"
>;

/** Operations another pattern can send to a running conversation. */
export interface ChatHost extends InstallTarget {
  /** Appends an occurrence of an existing body. */
  post: Verb<{ body: InstanceRef<MessageBody<string>> }>;

  /** Sends the chosen reference to another conversation. */
  adopt: Verb<Adoption>;
}
