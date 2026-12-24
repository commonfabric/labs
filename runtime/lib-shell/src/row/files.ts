/** Files of a view that moves between sessions. */

import { type FileSession, fileSession } from "@commonfabric/client";

/**
 * Sends each request for the files of one instance with the token that `token`
 * returns at that time. A view keeps its files when it moves to a renewed
 * connection, and the server refuses the token of a closed session.
 */
export function currentFileSession(
  base: URL,
  token: () => string,
  space: string,
  instance: string,
): FileSession {
  const files = () => fileSession(base, token(), space, instance);
  return {
    upload: (file, signal) => files().upload(file, signal),
    add: (address, signal) => files().add(address, signal),
    read: (location, signal) => files().read(location, signal),
  };
}
