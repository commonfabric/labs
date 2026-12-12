// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** The owner-facing Home and its first-screen composition. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type Principal,
  UI,
  type Writable,
} from "@commonfabric/pattern-language";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;
type Tab = "overview" | "favorites" | "spaces";

interface Item {
  title: string;
  summary: string;
}

interface Favorite {
  item: Item;
  discoveryTags: string[];
  userTags: string[];
  spaceName?: string;
}

interface SpaceDirectoryEntry {
  title: string;
  summary: string;
  items: Item[];
}

type ManagedSpace =
  | { kind: "legacy"; name: string }
  | { kind: "space"; name: string; source: SpaceDirectoryEntry };

interface SharedSpace {
  source: SpaceDirectoryEntry;
  title: string;
  membership: "offered" | "joined" | "retired";
}

interface HomeInput {
  owner: Principal;
  favorites: PerSpace<Private<Default<Favorite[], []>>>;
  managed: PerSpace<Private<Default<ManagedSpace[], []>>>;
  shared: PerSpace<Private<Default<SharedSpace[], []>>>;
  directory: PerSpace<Private<Default<SpaceDirectoryEntry[], []>>>;
  defaultAppUrl: PerSpace<Private<Default<string, "">>>;
  tab: PerSession<Private<Default<Tab, "overview">>>;
  selected?: PerSession<Private<SpaceDirectoryEntry>>;
}

type Favorites = Pick<HomeInput, "owner" | "favorites">;
type Managed = Pick<HomeInput, "owner" | "managed">;

/** Protects writes into this person's Home. */
function requireOwner(owner: Principal, issuer: Principal): void {
  if (owner !== issuer) {
    throw new Error("Only the Home owner can make this change.");
  }
}

const addFavorite = handler<
  { item: Item; tags?: string[]; spaceName?: string },
  Favorites
>(({ item, tags, spaceName }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (state.favorites.some((favorite) => favorite.item === item)) return;
  state.favorites.push({
    item,
    discoveryTags: tags ?? [],
    userTags: [],
    spaceName,
  });
});

const removeFavorite = handler<{ item: Item }, Favorites>(
  ({ item }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const row = state.favorites.find((favorite) => favorite.item === item);
    if (row !== undefined) state.favorites.remove(row);
  },
);

const tagFavorite = handler<{ item: Item; tags: string[] }, Favorites>(
  ({ item, tags }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const row = state.favorites.find((favorite) => favorite.item === item);
    if (row === undefined) throw new Error("Favorite unavailable.");
    row.userTags = tags;
  },
);

const addLegacy = handler<{ name: string }, Managed>(
  ({ name }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const label = name.trim();
    if (label === "") throw new Error("Name the space.");
    if (
      !state.managed.some((row) => row.kind === "legacy" && row.name === label)
    ) {
      state.managed.push({ kind: "legacy", name: label });
    }
  },
);

const registerManaged = handler<
  { space: SpaceDirectoryEntry; legacy?: ManagedSpace; name?: string },
  Managed & Pick<HomeInput, "directory">
>(({ space, legacy, name }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const source = state.directory.find((entry) => entry === space);
  if (source === undefined) throw new Error("Space unavailable.");
  const old = legacy === undefined
    ? undefined
    : state.managed.find((entry) =>
      entry === legacy && entry.kind === "legacy"
    );
  if (legacy !== undefined && old === undefined) {
    throw new Error("Legacy entry unavailable.");
  }
  const label = name?.trim() || old?.name || "";
  const registered = state.managed.find((entry) =>
    entry.kind === "space" && entry.source === source
  );
  if (registered === undefined) {
    state.managed.push({ kind: "space", name: label, source });
  } else if (label !== "") {
    registered.name = label;
  }
  if (old !== undefined) state.managed.remove(old);
});

const renameManaged = handler<{ row: ManagedSpace; name: string }, Managed>(
  ({ row, name }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const entry = state.managed.find((space) => space === row);
    if (entry === undefined || entry.kind !== "space") {
      throw new Error("Managed space unavailable.");
    }
    entry.name = name;
  },
);

const removeManaged = handler<{ row: ManagedSpace }, Managed>(
  ({ row }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    if (state.managed.includes(row)) state.managed.remove(row);
  },
);

const selectTab = handler<{ tab: Tab }, Pick<HomeInput, "owner" | "tab">>(
  ({ tab }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.tab = tab;
  },
);

const selectSpace = handler<
  { space?: SpaceDirectoryEntry },
  Pick<HomeInput, "owner" | "selected" | "shared" | "managed">
>(({ space }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (space === undefined) {
    state.selected = undefined;
    return;
  }
  if (
    !state.managed.some((row) =>
      row.kind === "space" && row.source === space
    ) &&
    !state.shared.some((row) =>
      row.membership === "joined" && row.source === space
    )
  ) throw new Error("Space unavailable.");
  state.selected = space;
});

interface SummaryInput {
  favorites: Favorite[];
  managed: ManagedSpace[];
  shared: SharedSpace[];
}

/** Reads the small summary of an existing private Home. */
export const HomeOverview = pattern(
  ({ favorites, managed, shared }: PatternState<SummaryInput>) => {
    const recentFavorites = favorites.slice(-5).toReversed();
    const joined = shared.filter((entry) => entry.membership === "joined");
    const spaces = managed.map((entry) => entry.name);
    const joinedSpaces = joined.slice(0, 5).map((entry) => entry.title);
    return {
      recentFavorites,
      managedCount: spaces.length,
      joinedCount: joined.length,
      [UI]: (
        <section>
          <p>{spaces.length} managed spaces · {joined.length} joined spaces</p>
          <ul>{joinedSpaces.map((title) => <li>{title}</li>)}</ul>
          <ul>
            {recentFavorites.map((favorite) => <li>{favorite.item.title}</li>)}
          </ul>
        </section>
      ),
    };
  },
);

interface ItemShelfInput {
  title: string;
  items: Item[];
  showSummaries?: Writable<boolean>;
}

const toggleSummaries = handler<void, { setting: Writable<boolean> }>(
  (_, { setting }) => setting.set(!setting.get()),
);

/** Composes a provider's item-list binding into an opened space. */
export const HomeItemShelf = pattern(
  ({ title, items, showSummaries }: PatternState<ItemShelfInput>) => {
    const setting = showSummaries;
    const summaries = setting === undefined ? false : setting.get();
    return {
      [UI]: (
        <section>
          <h2>{title}</h2>
          {setting !== undefined && (
            <button type="button" onClick={toggleSummaries({ setting })}>
              {summaries ? "Hide summaries" : "Show summaries"}
            </button>
          )}
          <ul>
            {items.slice(0, 20).map((item) => (
              <li>{item.title}{summaries && <p>{item.summary}</p>}</li>
            ))}
          </ul>
        </section>
      ),
    };
  },
);

/** Composes private Home state with named space and item bindings. */
export const Home = pattern((state: PatternState<HomeInput>, { viewer }) => {
  const visible = viewer === state.owner;
  const actions = visible
    ? {
      addFavorite: addFavorite(state),
      removeFavorite: removeFavorite(state),
      tagFavorite: tagFavorite(state),
      addLegacy: addLegacy(state),
      registerManaged: registerManaged(state),
      renameManaged: renameManaged(state),
      removeManaged: removeManaged(state),
      selectTab: selectTab(state),
      selectSpace: selectSpace(state),
    }
    : undefined;

  if (actions === undefined) return { [UI]: <p>Home unavailable</p>, actions };

  const { favorites, managed, shared, tab, selected, defaultAppUrl } = state;
  const current = selected !== undefined &&
      (managed.some((row) => row.kind === "space" && row.source === selected) ||
        shared.some((row) =>
          row.membership === "joined" && row.source === selected
        ))
    ? selected
    : undefined;
  const tabs: Tab[] = ["overview", "favorites", "spaces"];
  return {
    actions,
    defaultAppUrl,
    [UI]: (
      <section>
        <h1>Home</h1>
        <nav>
          {tabs.map((tab) => (
            <button
              type="button"
              onClick={() => actions.selectTab({ tab })}
            >
              {tab}
            </button>
          ))}
        </nav>
        {tab === "overview" && (
          <HomeOverview
            favorites={favorites}
            managed={managed}
            shared={shared}
          />
        )}
        {tab === "favorites" && (
          <ul>
            {favorites.map((row) => (
              <li>
                {row.item.title}
                <button
                  type="button"
                  onClick={() => actions.removeFavorite({ item: row.item })}
                >
                  Remove favorite
                </button>
              </li>
            ))}
          </ul>
        )}
        {tab === "spaces" && (
          <div>
            <h2>Managed spaces</h2>
            <ul>
              {managed.map((row) => (
                <li>
                  {row.name}
                  {row.kind === "space" && (
                    <button
                      type="button"
                      onClick={() => actions.selectSpace({ space: row.source })}
                    >
                      Open space
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => actions.removeManaged({ row })}
                  >
                    Remove from Home
                  </button>
                </li>
              ))}
            </ul>
            <h2>Shared directory</h2>
            <ul>
              {shared.map((row) => (
                <li>
                  {row.title} · {row.membership}
                  {row.membership === "joined" && (
                    <button
                      type="button"
                      onClick={() => actions.selectSpace({ space: row.source })}
                    >
                      Open space
                    </button>
                  )}
                </li>
              ))}
            </ul>
            {current !== undefined && (
              <HomeItemShelf title={current.title} items={current.items} />
            )}
          </div>
        )}
      </section>
    ),
  };
});
