import { decodeBase64, encodeBase64 } from "@std/encoding/base64";
import { extname, isAbsolute, join, relative, resolve } from "@std/path";
import {
  HARNESS_IMAGE_ATTACHMENT_TYPE,
  type HarnessImageAttachment,
  type HarnessImageMediaType,
} from "./contracts/image.ts";

export const MAX_IMAGE_ATTACHMENT_BYTES = 20 * 1024 * 1024;
export const IMAGE_MEDIA_TYPES: ReadonlySet<string> = new Set<
  HarnessImageMediaType
>([
  "image/gif",
  "image/jpeg",
  "image/png",
  "image/webp",
]);
const WINDOWS_ABSOLUTE_PATH_PATTERN = /^(?:[A-Za-z]:[\\/]|[\\/]{2})/;

const sha256Digest = async (content: Uint8Array): Promise<string> => {
  const digestInput = new ArrayBuffer(content.byteLength);
  new Uint8Array(digestInput).set(content);
  const digest = await crypto.subtle.digest("SHA-256", digestInput);
  return `sha256:${
    [...new Uint8Array(digest)].map((byte) =>
      byte.toString(16).padStart(2, "0")
    ).join("")
  }`;
};

const mediaTypeFromExtension = (
  path: string,
): HarnessImageMediaType | undefined => {
  switch (extname(path).toLowerCase()) {
    case ".gif":
      return "image/gif";
    case ".jpeg":
    case ".jpg":
      return "image/jpeg";
    case ".png":
      return "image/png";
    case ".webp":
      return "image/webp";
    default:
      return undefined;
  }
};

/**
 * The image format `bytes` open with, or `undefined` for bytes that open
 * with none of the four signatures.
 */
export const imageMediaTypeOf = (
  bytes: Uint8Array,
): HarnessImageMediaType | undefined => {
  const opensWith = (offset: number, signature: string) =>
    bytes.length >= offset + signature.length &&
    [...signature].every((char, index) =>
      bytes[offset + index] === char.charCodeAt(0)
    );
  if (opensWith(0, "\x89PNG\r\n\x1a\n")) return "image/png";
  if (opensWith(0, "\xff\xd8\xff")) return "image/jpeg";
  if (opensWith(0, "GIF87a") || opensWith(0, "GIF89a")) return "image/gif";
  if (opensWith(0, "RIFF") && opensWith(8, "WEBP")) return "image/webp";
  return undefined;
};

const detectImageMediaType = (
  bytes: Uint8Array,
  path: string,
): HarnessImageMediaType | undefined =>
  imageMediaTypeOf(bytes) ?? mediaTypeFromExtension(path);

export const isRelativePathWithinWorkspace = (
  relativePath: string,
): boolean =>
  relativePath === "" ||
  !(
    relativePath === ".." ||
    relativePath.startsWith("../") ||
    relativePath.startsWith("..\\") ||
    isAbsolute(relativePath) ||
    WINDOWS_ABSOLUTE_PATH_PATTERN.test(relativePath)
  );

const assertPathWithinWorkspace = (
  workspaceHostPath: string,
  hostPath: string,
): void => {
  if (!isRelativePathWithinWorkspace(relative(workspaceHostPath, hostPath))) {
    throw new Error("--image paths must stay within the workspace");
  }
};

export const parseImageAttachmentPaths = (
  input: string | readonly string[] | undefined,
): string[] => {
  if (input === undefined) {
    return [];
  }
  const values: readonly string[] = Array.isArray(input) ? input : [input];
  if (values.length === 0) {
    return [];
  }
  const paths = values.flatMap((value) =>
    value.split(",").map((part) => part.trim()).filter((part) =>
      part.length > 0
    )
  );
  if (paths.length === 0) {
    throw new Error("--image requires a non-empty path");
  }
  return paths;
};

const extensionForMediaType = (
  mediaType: HarnessImageMediaType,
): string => {
  switch (mediaType) {
    case "image/gif":
      return ".gif";
    case "image/jpeg":
      return ".jpg";
    case "image/png":
      return ".png";
    case "image/webp":
      return ".webp";
  }
};

// Content-addressed by digest, so a re-view of identical bytes reuses the
// same snapshot file and differing bytes can never collide.
const writeImageAttachmentSnapshot = async (
  snapshotDir: string,
  bytes: Uint8Array,
  digest: string,
  mediaType: HarnessImageMediaType,
): Promise<string> => {
  const snapshotPath = join(
    snapshotDir,
    `${digest.replace(/^sha256:/, "")}${extensionForMediaType(mediaType)}`,
  );
  try {
    const stat = await Deno.stat(snapshotPath);
    if (stat.isFile && stat.size === bytes.byteLength) {
      return snapshotPath;
    }
  } catch (error) {
    // A missing snapshot is written below; anything else (permissions,
    // I/O) must surface as itself rather than as a later write failure.
    if (!(error instanceof Deno.errors.NotFound)) {
      throw error;
    }
  }
  await Deno.mkdir(snapshotDir, { recursive: true });
  const tempPath = `${snapshotPath}.tmp-${crypto.randomUUID()}`;
  await Deno.writeFile(tempPath, bytes);
  await Deno.rename(tempPath, snapshotPath);
  return snapshotPath;
};

export const createHarnessImageAttachment = async (
  options: {
    workspaceHostPath: string;
    cwd: string;
    path: string;

    /**
     * Directory to snapshot the image bytes into. When provided, the
     * attachment materializes from the snapshot for the rest of the run and
     * the source file may change freely afterwards. When absent, the
     * attachment stays locked to the source file's bytes and digest.
     */
    snapshotDir?: string;
    /** Exact bytes the sandbox released for this path. */
    observedBase64?: string;
  },
): Promise<HarnessImageAttachment> => {
  const workspaceHostPath = await Deno.realPath(options.workspaceHostPath);
  const hostPath = await Deno.realPath(resolve(options.cwd, options.path));
  assertPathWithinWorkspace(workspaceHostPath, hostPath);
  const stat = await Deno.stat(hostPath);
  if (!stat.isFile) {
    throw new Error(`--image path is not a file: ${options.path}`);
  }
  if (
    options.observedBase64 !== undefined &&
    options.observedBase64.length >
      Math.ceil(MAX_IMAGE_ATTACHMENT_BYTES / 3) * 4
  ) {
    throw new Error("image path is too large");
  }
  const bytes = options.observedBase64 === undefined
    ? await Deno.readFile(hostPath)
    : decodeBase64(options.observedBase64);
  if (
    options.observedBase64 !== undefined &&
    encodeBase64(bytes) !== options.observedBase64
  ) {
    throw new Error("invalid observed image bytes");
  }
  if (bytes.byteLength === 0) {
    throw new Error(`--image path is empty: ${options.path}`);
  }
  if (bytes.byteLength > MAX_IMAGE_ATTACHMENT_BYTES) {
    throw new Error(
      `--image path is too large (${bytes.byteLength} bytes, max ${MAX_IMAGE_ATTACHMENT_BYTES}): ${options.path}`,
    );
  }
  const mediaType = detectImageMediaType(bytes, hostPath);
  if (mediaType === undefined || !IMAGE_MEDIA_TYPES.has(mediaType)) {
    throw new Error(
      `--image path is not a supported image type: ${options.path}`,
    );
  }
  const digest = await sha256Digest(bytes);
  const snapshotPath = options.snapshotDir === undefined
    ? undefined
    : await writeImageAttachmentSnapshot(
      options.snapshotDir,
      bytes,
      digest,
      mediaType,
    );
  return {
    type: HARNESS_IMAGE_ATTACHMENT_TYPE,
    hostPath,
    mediaType,
    bytes: bytes.byteLength,
    digest,
    ...(snapshotPath === undefined ? {} : { snapshotPath }),
  };
};

/** Decode and validate inline bytes before a host accepts or stores a job. */
export const decodeHarnessInlineImage = (
  options: { base64: string; mediaType: HarnessImageMediaType },
): Uint8Array => {
  const { base64, mediaType } = options;
  if (base64.length > Math.ceil(MAX_IMAGE_ATTACHMENT_BYTES / 3) * 4) {
    throw new Error(
      `the image is too large (max ${MAX_IMAGE_ATTACHMENT_BYTES} bytes)`,
    );
  }
  const bytes = decodeBase64(base64);
  if (bytes.byteLength === 0) {
    throw new Error("the image is empty");
  }
  if (bytes.byteLength > MAX_IMAGE_ATTACHMENT_BYTES) {
    throw new Error(
      `the image is too large (${bytes.byteLength} bytes, max ${MAX_IMAGE_ATTACHMENT_BYTES})`,
    );
  }
  if (encodeBase64(bytes) !== base64) {
    throw new Error("the image must use canonical base64");
  }
  // No path to fall back on: only the bytes' own signature decides.
  if (detectImageMediaType(bytes, "") !== mediaType) {
    throw new Error(`the image is not ${mediaType}`);
  }
  return bytes;
};

/**
 * Makes an attachment of base64-encoded image bytes a tool produced rather
 * than read from the workspace — a browser host's screenshot, say. The bytes
 * are written into `snapshotDir` under their digest, and the attachment
 * materializes from there for the rest of the run. An encoding longer than
 * the largest attachment could need is refused before it is decoded.
 *
 * @throws Error when the bytes are empty, larger than an attachment may be,
 * not base64, or not an image of the declared type.
 */
export const createHarnessImageAttachmentFromBase64 = async (
  options: {
    snapshotDir: string;
    base64: string;
    mediaType: HarnessImageMediaType;
  },
): Promise<HarnessImageAttachment> => {
  const { base64, mediaType, snapshotDir } = options;
  const bytes = decodeHarnessInlineImage({ base64, mediaType });
  const digest = await sha256Digest(bytes);
  const snapshotPath = await writeImageAttachmentSnapshot(
    snapshotDir,
    bytes,
    digest,
    mediaType,
  );
  return {
    type: HARNESS_IMAGE_ATTACHMENT_TYPE,
    hostPath: snapshotPath,
    mediaType,
    bytes: bytes.byteLength,
    digest,
    snapshotPath,
  };
};

/** Reads attachment bytes under their recorded size and digest contract. */
const readImageAttachmentBytes = async (
  attachment: HarnessImageAttachment,
): Promise<Uint8Array> => {
  const sourceLabel = attachment.snapshotPath === undefined
    ? "image attachment"
    : "image attachment snapshot";
  const sourcePath = attachment.snapshotPath ?? attachment.hostPath;
  let bytes: Uint8Array;
  try {
    bytes = await Deno.readFile(sourcePath);
  } catch (error) {
    if (
      attachment.snapshotPath !== undefined &&
      error instanceof Deno.errors.NotFound
    ) {
      throw new Error(
        `image attachment snapshot missing: ${attachment.snapshotPath}`,
      );
    }
    throw error;
  }
  if (bytes.byteLength !== attachment.bytes) {
    throw new Error(
      `${sourceLabel} changed after run start: ${sourcePath}`,
    );
  }
  const digest = await sha256Digest(bytes);
  if (digest !== attachment.digest) {
    throw new Error(
      `${sourceLabel} digest changed after run start: ${sourcePath}`,
    );
  }
  return bytes;
};

/** Snapshots a validated prompt attachment under its run's own output tree. */
export const snapshotHarnessImageAttachment = async (
  attachment: HarnessImageAttachment,
  snapshotDir: string,
): Promise<HarnessImageAttachment> => ({
  ...attachment,
  snapshotPath: await writeImageAttachmentSnapshot(
    snapshotDir,
    await readImageAttachmentBytes(attachment),
    attachment.digest,
    attachment.mediaType,
  ),
});

/** Materializes the recorded image for the model's request. */
export const materializeImageAttachmentContentPart = async (
  attachment: HarnessImageAttachment,
): Promise<{ type: "image_url"; image_url: { url: string } }> => {
  const bytes = await readImageAttachmentBytes(attachment);
  return {
    type: "image_url",
    image_url: {
      url: `data:${attachment.mediaType};base64,${encodeBase64(bytes)}`,
    },
  };
};
