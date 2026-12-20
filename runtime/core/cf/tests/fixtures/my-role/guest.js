/** Shows the editable flag received over the guest port. */

addEventListener("message", function connect(event) {
  if (event.source !== parent || event.data?.kind !== "guest-port") return;
  removeEventListener("message", connect);
  const [port] = event.ports;
  port.onmessage = ({ data }) => {
    if (data.kind === "init") {
      document.querySelector("p").textContent = String(data.inputs.editable);
    }
  };
  port.postMessage({ kind: "hello", version: 1 });
});
