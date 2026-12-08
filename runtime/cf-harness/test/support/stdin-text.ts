/** What a sandbox request wrote on stdin, as text, or `""` for nothing. */
export const stdinText = (stdin: string | Uint8Array | undefined): string =>
  typeof stdin === "string" ? stdin : new TextDecoder().decode(stdin);
