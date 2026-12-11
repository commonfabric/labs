// Resolve compiled row destinations after parsing the shared Fabric address.
import {
  rowWorkloadId,
  rowWorkloadSlug,
} from "@commonfabric/addresses/row-slug";
import {
  appViewToUrlPath,
  isAppView,
  urlToAppView,
} from "@commonfabric/navigation/view";

interface RowDestination {
  workload?: string;
  itemKey?: string;
  instance?: string;
}

function roomMember(instance: string): string {
  // Keep a prefixed room ID's payload in one member slug.
  return instance.replace(":", "-");
}

function roomInstance(member: string): string {
  return member.startsWith("cfrow1-") || member.startsWith("shared-")
    ? member.replace("-", ":")
    : member;
}

export function resolveAddress(
  url: URL,
  space: string,
  numericPaths: ReadonlyMap<string, string>,
): RowDestination {
  const view = urlToAppView(url);
  if (
    !isAppView(view) || !("spaceName" in view) || view.spaceName !== space ||
    view.mode || view.openPath || view.pieceId || view.pieceExtraPath
  ) throw new Error("Unknown view");
  const path = appViewToUrlPath(view);
  if (url.pathname !== path && url.pathname !== path + "/") {
    throw new Error("Unknown view");
  }

  const { pieceSlug, pieceMember } = view;
  if (!pieceSlug) return {};
  const collection = numericPaths.get(pieceSlug);
  if (collection && pieceMember && /^\d+$/.test(pieceMember)) {
    if (
      !/^[1-9]\d*$/.test(pieceMember) ||
      !Number.isSafeInteger(Number(pieceMember))
    ) {
      throw new Error("Unknown view");
    }
    return { workload: collection, itemKey: "[" + pieceMember + "]" };
  }
  const workload = rowWorkloadId(pieceSlug);
  if (rowWorkloadSlug(workload) !== pieceSlug) throw new Error("Unknown view");
  if (!pieceMember) return { workload };
  const instance = roomInstance(pieceMember);
  if (!isDeclaredRoom(instance)) {
    throw new Error("Unknown view");
  }
  return { workload, instance };
}

export function numericItemPath(
  spaceName: string,
  pieceSlug: string,
  number: string,
): string {
  return appViewToUrlPath({ spaceName, pieceSlug, pieceMember: number });
}

export function isDeclaredRoom(value: string): boolean {
  return /^(?:cfrow1:[0-9a-f]{64}|(?:shared:)?[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12})$/
    .test(value);
}

export function roomPath(
  spaceName: string,
  workload: string,
  instance?: string,
): string {
  return appViewToUrlPath({
    spaceName,
    pieceSlug: rowWorkloadSlug(workload),
    pieceMember: instance ? roomMember(instance) : undefined,
  });
}
