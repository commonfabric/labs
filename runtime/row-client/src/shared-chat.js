import { activationRequired, hasBrowserActivation } from "./render/template.js";

/** Mounts the local room directory for an admitted workload. */
export function sharedRoomPanel(panel, request, roomHref, followPath) {
  const status = panel.querySelector("#shared-chat-status");
  const directory = panel.querySelector("#shared-chat-rooms");
  let workload;

  function endpoint() {
    return "api/chat-rooms?" + new URLSearchParams({ workload });
  }
  let requestNumber = 0;

  function element(tag, text) {
    const node = document.createElement(tag);
    if (text) node.textContent = text;
    return node;
  }

  function form(field, action, command, address = false) {
    const node = element("form");
    const label = element("label", field);
    label.className = "field";
    const input = element("input");
    input.required = true;
    if (address) {
      input.pattern =
        "[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}";
    }
    label.append(input);
    const submit = element("button", action);
    submit.type = "submit";
    node.append(label, submit);
    node.addEventListener("submit", (event) => {
      event.preventDefault();
      void change(command(input.value), submit);
    });
    return node;
  }

  function membershipRemoval(label, command) {
    const button = element("button", label);
    button.type = "button";
    button.addEventListener("click", (event) => {
      if (!hasBrowserActivation(event)) {
        status.textContent = activationRequired;
        return;
      }
      void change(command, button);
    });
    return button;
  }

  function show({ actor, canWrite, rooms, bindable }) {
    const address = element("input");
    address.value = actor;
    address.readOnly = true;
    address.addEventListener("focus", () => address.select());
    const label = element("label", "Your member address");
    label.className = "field";
    label.append(address);
    const sections = [
      label,
      element("p", "Ask a room owner to admit this local address."),
    ];
    if (canWrite) {
      const room = globalThis.crypto.randomUUID();
      sections.push(form("Room name", "Create shared room", (title) => ({
        action: "create",
        title,
        room,
      })));
    }
    for (const room of rooms) {
      const section = element("section");
      section.className = "shared-chat-room";
      const link = element("a", room.title);
      const destination = roomHref(workload, "shared:" + room.id);
      link.href = destination;
      if (!destination.startsWith("#")) {
        link.addEventListener("click", followPath);
      }
      section.append(link);
      if (room.owner && canWrite) {
        section.append(form("Member address", "Add member", (member) => ({
          action: "grant",
          member: member.trim(),
          room: room.id,
        }), true));
        const roster = element("ul");
        for (const member of room.members) {
          const row = element("li", member + " ");
          row.append(membershipRemoval("Remove member", {
            action: "revoke",
            member,
            room: room.id,
          }));
          roster.append(row);
        }
        if (room.members.length) section.append(roster);
      } else if (canWrite) {
        section.append(membershipRemoval("Leave room", {
          action: "leave",
          room: room.id,
        }));
      }
      sections.push(section);
    }
    if (canWrite && bindable.length) {
      const choices = element("section");
      choices.append(element("h2", "Use an existing room"));
      for (const { id, title } of bindable) {
        const button = element("button", `Use ${title}`);
        button.type = "button";
        button.addEventListener("click", () => {
          void change({ action: "bindWorkload", room: id, workload }, button);
        });
        choices.append(button);
      }
      sections.push(choices);
    }
    directory.replaceChildren(...sections);
    status.textContent = rooms.length ? "" : "No shared rooms.";
  }

  async function change(command, button) {
    if (!workload) return;
    const number = ++requestNumber;
    button.disabled = true;
    try {
      const result = await request(endpoint(), {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(command),
      });
      if (number === requestNumber) show(result);
    } catch (error) {
      if (number === requestNumber) status.textContent = error.message;
    } finally {
      button.disabled = false;
    }
  }

  async function refresh() {
    if (!workload || !panel.open) return;
    const number = ++requestNumber;
    status.textContent = "Loading shared rooms…";
    try {
      const result = await request(endpoint());
      if (number === requestNumber) show(result);
    } catch (error) {
      if (number === requestNumber) {
        directory.replaceChildren();
        status.textContent = error.message;
      }
    }
  }

  panel.addEventListener("toggle", () => {
    if (panel.open) void refresh();
    else {
      requestNumber++;
      directory.replaceChildren();
      status.textContent = "";
    }
  });
  return {
    refresh,
    set(next) {
      requestNumber++;
      workload = next;
      directory.replaceChildren();
      status.textContent = "";
      panel.hidden = !workload;
      void refresh();
    },
  };
}
