/** A personal reading shelf that publishes a reviewed invitation. */

import {
  type BuiltInAgentState,
  type Cell,
  computed,
  handler,
  NAME,
  navigateTo,
  pattern,
  type PerUser,
  type Private,
  type Stream,
  UI,
  type VNode,
  wish,
  Writable,
} from "commonfabric";
import { type Book, type LibrarySeed, SeedLibrary } from "../agents.tsx";
import type { InvitationOutput as PreviousInvitationOutput } from "../invitation.tsx";
import Invitation, {
  type LibrarySlot,
  type SharedInvitationOutput,
} from "../shared-invitation.tsx";
import { LibraryView, type Profile } from "../views.tsx";

/** The shelf combines agent suggestions with the reader's own additions. */
export interface LibraryOutput {
  [NAME]: string;
  [UI]: VNode;
  reading: PerUser<LibrarySeed>;
  seeding: PerUser<BuiltInAgentState<LibrarySeed>>;
  addedBooks: PerUser<Writable<Book[]>>;
  addedAuthors: PerUser<Writable<string[]>>;
  invitations: PerUser<Writable<PreviousInvitationOutput[]>>;
  invitation: SharedInvitationOutput;
  publishedLibrary: Writable<LibrarySlot>;
  invitationReady: PerUser<Writable<boolean>>;
  createInvitation: Stream<void>;
  addBook: Stream<Book>;
  addAuthor: Stream<{ name: string }>;
}

/**
 * Adds a title and author supplied by the reader. The handler writes the
 * whole list, so the addition is stored under the list's label; an item
 * appended on its own is stored with none, and a Shelf does not show it.
 */
const addBook = handler<Book, { books: PerUser<Writable<Book[]>> }>(
  ({ title, author }, { books }) => {
    if (title.trim() === "") return;
    books.set([
      ...books.get(),
      { title: title.trim(), author: author.trim() },
    ]);
  },
);

/** Adds an author supplied by the reader, writing the whole list as `addBook` does. */
const addAuthor = handler<
  { name: string },
  { authors: PerUser<Writable<string[]>> }
>(
  ({ name }, { authors }) => {
    if (name.trim() !== "") authors.set([...authors.get(), name.trim()]);
  },
);

/** Makes the shelf's invitation available after its profile resolves. */
const createInvitation = handler<void, {
  profile: Cell<Profile> | undefined;
  ready: Writable<boolean>;
}>((_, { profile, ready }) => {
  if (profile === undefined || profile.get() === undefined) return;
  ready.set(true);
});

/** Opens an invitation that the reader can share through the space controls. */
const openInvitation = handler<void, { invitation: SharedInvitationOutput }>(
  (_, { invitation }) => navigateTo(invitation),
);

export default pattern<Record<string, never>, LibraryOutput>(() => {
  const profile = wish<Cell<Profile>>({ query: "#profile" });
  const seed = SeedLibrary.asScope("user")({});
  const addedBooks = new Writable.perUser<Private<Book[]>>([]);
  const addedAuthors = new Writable.perUser<Private<string[]>>([]);
  const invitations = new Writable.perUser<PreviousInvitationOutput[]>([]);
  const invitationReady = new Writable.perUser(false);
  const publishedLibrary = new Writable.perSpace<LibrarySlot>({});
  // Each reader's shelf, and the display made from it, is stored for that
  // reader. A value made from a reader's private additions carries their
  // label, and one document holding two readers' values is readable by
  // neither of them.
  const readingForUser = computed((): PerUser<LibrarySeed> => ({
    books: [...(seed.state.result?.books ?? []), ...addedBooks.get()],
    favoriteAuthors: [
      ...new Set([
        ...(seed.state.result?.favoriteAuthors ?? []),
        ...addedAuthors.get(),
      ]),
    ],
  }));
  const invitation = Invitation({
    originatorProfile: profile.result!,
    library: publishedLibrary,
  });
  const create = createInvitation({
    profile: profile.result,
    ready: invitationReady,
  });
  const appendBook = addBook({ books: addedBooks });
  const appendAuthor = addAuthor({ authors: addedAuthors });
  const viewForUser = LibraryView.asScope("user")({
    profile: profile.result!,
    books: readingForUser.books,
    favoriteAuthors: readingForUser.favoriteAuthors,
    agentStatus: computed((): PerUser<string> =>
      seed.state.pending ? "Finding books and authors you may enjoy…" : ""
    ),
    agentError: computed((): PerUser<string> => seed.state.error ?? ""),
    addBook: appendBook,
    addAuthor: appendAuthor,
    createInvitation: create,
    canCreateInvitation: computed(() => profile.result?.get() !== undefined),
  });
  return {
    [NAME]: "My reading shelf",
    [UI]: (
      <cf-vstack>
        {profile[UI]}
        {viewForUser}
        {invitationReady.get()
          ? (
            <cf-vstack>
              <cf-share-snapshot
                $source={readingForUser}
                $recipient={invitation}
                audienceKind="space"
                $result={publishedLibrary.key("value")}
              />
              <cf-button onClick={openInvitation({ invitation })}>
                Open recommendation invitation
              </cf-button>
            </cf-vstack>
          )
          : null}
      </cf-vstack>
    ),
    reading: readingForUser,
    seeding: seed.state,
    addedBooks,
    addedAuthors,
    invitations,
    invitation,
    publishedLibrary,
    invitationReady,
    createInvitation: create,
    addBook: appendBook,
    addAuthor: appendAuthor,
  };
});
