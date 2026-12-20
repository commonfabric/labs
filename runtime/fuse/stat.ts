export interface MountOwnership {
  uid: number;
  gid: number;
}

interface OwnershipProvider {
  uid?: () => number | null;
  gid?: () => number | null;
}

function safeCall(fn: (() => number | null) | undefined): number | null {
  if (typeof fn !== "function") return null;
  try {
    return fn();
  } catch {
    return null;
  }
}

export function getMountOwnership(
  provider: OwnershipProvider = Deno,
): MountOwnership {
  const uid = safeCall(provider.uid);
  const gid = safeCall(provider.gid);
  return {
    uid: uid ?? 0,
    gid: gid ?? 0,
  };
}
