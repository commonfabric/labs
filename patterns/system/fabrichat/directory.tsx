/** The owner's saved and deleted conversations from validated membership records. */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

interface CatalogEntry {
  kind: string;
  state: string;
  revision: string;
  title?: string;
}

/** A membership together with the catalog facts visible to its owner. */
interface Membership {
  kind: string;
  state: string;
  since: number;
  /** Distinguish admissions in the same millisecond when the source records nanoseconds. */
  sinceNsec?: bigint;
  revision: string;
  catalogRevision?: string;
  title?: string;
  counterpart?: string;
  catalog?: CatalogEntry;
  container?: { state: string };
}

interface Directory {
  owner: Principal;
  memberships: Confidential<
    Default<Membership[], []>,
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      },
    ]
  >;
}

/** Shortens only the method-specific part of a long display address. */
function shortDid(address: string): string {
  return address.replace(/^(did:[^:]+:).{17,}(.{4})$/su, "$1…$2");
}

/** Applies catalog precedence without changing a container's own membership. */
function listed(memberships: Membership[], deleted: boolean) {
  const entries = memberships.map((m, index) => {
    const entry = m.catalog;
    const standalone = entry !== undefined && entry.kind === "fabrichat-room";
    const managed = standalone || m.catalogRevision !== undefined;
    const saved = managed
      ? standalone && entry !== undefined && entry.state === "saved"
      : m.state === "saved";
    const hidden = !managed && m.container !== undefined &&
      m.container.state === "archived";
    const gone = entry !== undefined && entry.state === "deleted";
    return {
      visible: deleted ? gone : !gone && saved && !hidden,
      index,
      kind: m.kind,
      since: m.since,
      sinceNsec: m.sinceNsec,
      revision: standalone && entry !== undefined ? entry.revision : m.revision,
      title: m.title ??
        (m.container === undefined && standalone && entry !== undefined
          ? entry.title
          : undefined),
      counterpart: m.kind === "direct" ? m.counterpart : undefined,
    };
  });
  return entries.filter((entry) => entry.visible).toSorted((a, b) =>
    a.since !== b.since
      ? b.since - a.since
      : a.sinceNsec !== undefined && b.sinceNsec !== undefined &&
          a.sinceNsec !== b.sinceNsec
      ? a.sinceNsec > b.sinceNsec ? -1 : 1
      : b.index - a.index
  ).map((entry) => ({
    kind: entry.kind,
    title: entry.title,
    label: entry.title ??
      (entry.kind === "direct"
        ? "With " +
          (entry.counterpart === undefined
            ? "someone"
            : shortDid(entry.counterpart))
        : "Group chat"),
    revision: entry.revision,
    since: entry.since,
    counterpart: entry.counterpart,
  }));
}

/** Reads an owner's directory without dereferencing any of its rooms. */
export const RoomDirectory = pattern(
  (s: PatternState<Directory>, { viewer }) => {
    // Only the owner may read the rows, so ask who reads before reading one.
    return {
      rooms: viewer === s.owner ? listed(s.memberships, false) : [],
      deletedRooms: viewer === s.owner ? listed(s.memberships, true) : [],
    };
  },
);
