/** Encodes workload IDs that cannot occupy a canonical reference slug. */
export function rowWorkloadSlug(workload: string): string {
  if (
    /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(workload) &&
    !workload.startsWith("row-id-")
  ) {
    return workload;
  }
  return "row-id-" + Array.from(
    new TextEncoder().encode(workload),
    (byte) => byte.toString(16).padStart(2, "0"),
  ).join("");
}

export function rowWorkloadId(slug: string): string {
  const encoded = /^row-id-((?:[a-f0-9]{2})+)$/.exec(slug)?.[1];
  if (!encoded) return slug;
  const bytes = Uint8Array.from(
    encoded.match(/../g) ?? [],
    (pair) => parseInt(pair, 16),
  );
  return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
}
