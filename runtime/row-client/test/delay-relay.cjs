const http = require("node:http");

function forwarding(origin, delayed) {
  const observed = new Set();
  // Chrome keeps the original Host and Origin through this single-target test proxy.
  const proxy = http.createServer((request, response) => {
    let destination;
    try {
      destination = new URL(request.url);
    } catch {
      response.writeHead(400).end();
      return;
    }
    if (destination.origin !== origin.origin) {
      response.writeHead(403).end();
      return;
    }
    const forward = http.request({
      hostname: delayed.hostname,
      port: delayed.port,
      path: destination.pathname + destination.search,
      method: request.method,
      headers: request.headers,
    }, (reply) => {
      if (
        destination.pathname === "/api/subscribe" && reply.statusCode === 200
      ) {
        observed.add(request.headers.cookie);
      }
      response.writeHead(reply.statusCode, reply.headers);
      reply.pipe(response);
    });
    forward.on("error", () => {
      if (!response.headersSent) response.writeHead(502);
      response.end();
    });
    response.on("close", () => forward.destroy());
    request.pipe(forward);
  });
  return { proxy, observed };
}

module.exports = { forwarding };
