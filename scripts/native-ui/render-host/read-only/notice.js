/** Reads the initial public projection over its own sandbox port. */
function connect(event) {
  if (
    event.source !== parent || event.data?.kind !== "guest-port" ||
    event.ports.length !== 1
  ) return;
  removeEventListener("message", connect);
  const [port] = event.ports;
  port.onmessage = ({ data }) => {
    if (data.kind === "init") {
      document.querySelector("p").textContent = data.inputs.message;
    }
  };
  port.postMessage({ kind: "hello", version: 1 });
}
addEventListener("message", connect);
