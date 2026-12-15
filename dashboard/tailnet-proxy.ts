/**
 * Reads `PROD_PROXY`, the proxy that carries the dashboard's requests to hosts
 * on the tailnet when the dashboard has no connection to the tailnet of its
 * own, as in a pod whose Tailscale sidecar runs in userspace.
 */

/** What `fetch()` takes, with the HTTP client that sends the request. */
export type ProxyFetchInit = RequestInit & { client?: Deno.HttpClient };

/**
 * Returns the address `proxy` gives. Throws when it is not the URL of a SOCKS5
 * or HTTP proxy, or when it contains credentials.
 */
export function proxyUrl(proxy: string): URL {
  // No error quotes the value, nor has a cause that does, since it may hold a
  // user name and a password.
  let url: URL;
  try {
    url = new URL(proxy);
  } catch {
    throw new TypeError("invalid PROD_PROXY URL");
  }

  if (url.username !== "" || url.password !== "") {
    throw new TypeError("PROD_PROXY URL must not contain credentials");
  }
  if (!isSocks5(url) && url.protocol !== "http:" && url.protocol !== "https:") {
    throw new TypeError("unsupported PROD_PROXY URL scheme");
  }
  return url;
}

/** Returns the options of an HTTP client whose requests go through `proxy`. */
export function optionsForProxy(proxy: string): Deno.CreateHttpClientOptions {
  return isSocks5(proxyUrl(proxy))
    ? { proxy: { transport: "socks5", url: proxy } }
    : { proxy: { url: proxy } };
}

/** Returns whether `url` is the address of a SOCKS5 proxy. */
export function isSocks5(url: URL): boolean {
  return url.protocol === "socks5:" || url.protocol === "socks5h:";
}
