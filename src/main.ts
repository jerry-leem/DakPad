import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { EditorView, keymap, placeholder } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
const { formatting } = await import("./markdown");

type Snapshot = {
  note: {
    text: string;
    color: string;
    folded: boolean;
    pinned: boolean;
    content_hidden: boolean;
    encrypted: boolean;
  };
  settings: { keys: string[]; language: string };
  locked: boolean;
  unlocked: boolean;
  tags: string[] | null;
  font: string | null;
  alarm: { at: string; repeat: string } | null;
  messages: Record<string, string>;
  wayland: boolean;
  invalid: boolean;
  readonly: boolean;
  conflict: { first: string; second: string; versions: string[] } | null;
};
let snapshot = await invoke<Snapshot>("initialize");
const { note, messages, wayland } = snapshot;
const comparison = document.querySelector<HTMLElement>("#conflict")!;
const title = document.querySelector<HTMLElement>("#title")!;
const editor = document.querySelector("main")!;
const alertBox = document.querySelector<HTMLElement>("[role=alert]")!;
const button = (id: string) =>
  document.querySelector<HTMLButtonElement>("#" + id)!;

function unlocked() {
  return note.encrypted && snapshot.unlocked;
}
function sealed() {
  return note.encrypted && !unlocked();
}

function warn(message: string) {
  alertBox.textContent = message;
  alertBox.hidden = false;
}
function report(error: unknown) {
  console.error(error);
  if (error === "locked-note") warn(messages["encrypted-attachment-blocked"]);
  else if (error === "encrypted-note") warn(messages["encrypted-send-blocked"]);
  else warn(messages.error);
}
function label(id: string, key = id) {
  button(id).title = messages[key];
  button(id).setAttribute("aria-label", messages[key]);
}
function render() {
  const hidden = note.content_hidden;
  const sealedNote = sealed();
  cover.hidden = !hidden || note.folded;
  unlockCover.hidden = !sealedNote;
  button("options").hidden = hidden || sealedNote;
  button("encrypt").hidden = note.encrypted;
  button("lock-note").hidden = !note.encrypted || sealedNote;
  button("decrypt").hidden = !note.encrypted || sealedNote;
  button("attach").disabled = snapshot.readonly;
  button("to-trash").disabled = snapshot.invalid || !!snapshot.conflict;
  editor.style.fontFamily = snapshot.font
    ? JSON.stringify(snapshot.font) + ", system-ui"
    : "";
  title.textContent =
    note.folded || hidden
      ? ""
      : note.text.split("\n", 1)[0].trim() || messages.empty;
  title.title = title.textContent;
  editor.hidden = hidden || note.folded || !!snapshot.conflict || sealedNote;
  comparison.hidden = hidden || note.folded || !snapshot.conflict;
  button("color").disabled = snapshot.readonly || sealedNote;
  if (snapshot.conflict) {
    comparison.querySelector("strong")!.textContent = messages.conflict;
    const [first, second] = comparison.querySelectorAll("pre");
    first.textContent = snapshot.conflict.first;
    second.textContent = snapshot.conflict.second;
  }
  document.body.classList.toggle("tile", note.folded);
  document.body.dataset.color = note.color;
  for (const swatch of palette.querySelectorAll("button")) {
    swatch.setAttribute(
      "aria-pressed",
      String(swatch.dataset.color === note.color),
    );
  }
  button("pin").setAttribute("aria-pressed", String(note.pinned && !wayland));
  button("fold").setAttribute("aria-expanded", String(!note.folded));
  label("fold", note.folded ? "expand" : "fold");
}

let view: EditorView | undefined;
let composing = false;
let editEpoch = 0;
function publish() {
  if (!view || view.compositionStarted) return;
  const text = view.state.doc.toString();
  if (text === note.text && !composing) return;
  composing = false;
  note.text = text;
  render();
  editEpoch++;
  void invoke("edit", { text, composing: false }).catch(report);
}
function focusEditor() {
  if (note.folded || note.content_hidden || snapshot.conflict || sealed())
    return;
  view ??= new EditorView({
    parent: editor,
    doc: note.text,
    extensions: [
      history(),
      formatting(snapshot.readonly, messages.task, report),
      keymap.of(snapshot.readonly ? [] : [...defaultKeymap, ...historyKeymap]),
      EditorView.lineWrapping,
      EditorView.editable.of(!snapshot.readonly),
      placeholder(messages.placeholder),
      EditorView.contentAttributes.of({
        "aria-label": messages.editor,
        spellcheck: "false",
      }),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) publish();
      }),
    ],
  });
  view.focus();
}
// WebKit can send a handled Korean IME backspace as keyCode 229 with isComposing=false.
editor.addEventListener(
  "keydown",
  (event) => {
    if (event.keyCode === 229) event.stopPropagation();
  },
  true,
);
editor.addEventListener("compositionstart", () => {
  composing = true;
  void invoke("edit", { text: note.text, composing: true }).catch(report);
});
editor.addEventListener("compositionend", () => setTimeout(publish, 0));

async function toggleFold() {
  const folded = !note.folded;
  if (folded) {
    palette.hidePopover?.();
    menu.hidePopover?.();
    publish();
  }
  await invoke("fold", { folded });
  note.folded = folded;
  render();
  focusEditor();
}
const palette = document.querySelector<HTMLElement>("#palette")!;
for (const color of ["yellow", "green", "blue", "pink", "purple", "gray"]) {
  const swatch = document.createElement("button");
  swatch.dataset.color = color;
  swatch.title = messages[color];
  swatch.setAttribute("aria-label", messages[color]);
  swatch.onclick = () =>
    void invoke("color", { color })
      .then(() => {
        note.color = color;
        palette.hidePopover();
        render();
        focusEditor();
      })
      .catch(report);
  palette.append(swatch);
}
const menu = document.querySelector<HTMLElement>("#menu")!;
const cover = document.querySelector<HTMLElement>("#cover")!;
const unlockCover = document.querySelector<HTMLElement>("#unlock-cover")!;
const field = (id: string) =>
  document.querySelector<HTMLInputElement>("#" + id)!;
const repeat = document.querySelector<HTMLSelectElement>("#repeat")!;
const form = document.querySelector<HTMLFormElement>("#properties")!;
function translate() {
  document.documentElement.lang = snapshot.settings.language;
  for (const id of ["new", "hide", "pin", "color", "options"]) label(id);
  for (const swatch of palette.querySelectorAll("button")) {
    swatch.title = messages[swatch.dataset.color!];
    swatch.setAttribute("aria-label", swatch.title);
  }
  for (const el of document.querySelectorAll<HTMLElement>("[data-label]"))
    el.textContent = messages[el.dataset.label!];
  for (const id of [
    "manager",
    "settings",
    "attach",
    "send",
    "send-address",
    "close-send",
    "conceal",
    "reveal",
    "save",
    "to-trash",
    "first",
    "second",
    "both",
    "encrypt",
    "lock-note",
    "decrypt",
    "unlock",
    "cancel",
  ])
    button(id).textContent = messages[id];
  cover.querySelector("p")!.textContent = messages.privacy;
  field("address").placeholder = messages.address;
  field("tags").placeholder = messages["tag-hint"];
  field("font").placeholder = messages.default;
  field("passphrase").placeholder = messages.passphrase;
  field("passphrase-confirm").placeholder = messages["passphrase-confirm"];
  field("unlock-passphrase").placeholder = messages.passphrase;
  repeat.replaceChildren(
    ...["none", "daily", "weekly", "monthly", "yearly"].map(
      (id) => new Option(messages[id], id),
    ),
  );
}
menu.onbeforetoggle = (event) => {
  if (event.newState !== "open") return;
  form.hidden = snapshot.invalid || !!snapshot.conflict;
  field("tags").value = snapshot.tags?.join(", ") ?? "";
  field("font").value = snapshot.font ?? "";
  field("lock").checked = snapshot.locked;
  field("alarm").value = snapshot.alarm?.at ?? "";
  repeat.value = snapshot.alarm?.repeat ?? "none";
  for (const el of [field("tags"), field("font"), field("alarm"), repeat])
    el.disabled = snapshot.locked;
};
form.onsubmit = (event) => {
  event.preventDefault();
  publish();
  let at = field("alarm").value;
  if (at.length === 16) at += ":00";
  const props = {
    tags: [
      ...new Set(
        field("tags")
          .value.split(",")
          .map((t) => t.trim())
          .filter(Boolean),
      ),
    ],
    font: field("font").value.trim() || null,
    readonly: field("lock").checked,
    at: at || null,
    repeat: repeat.value,
  };
  void invoke("change", { props })
    .then(() => menu.hidePopover())
    .catch(report);
};
for (const kind of ["manager", "settings"])
  button(kind).onclick = () => {
    menu.hidePopover();
    void invoke("open_panel", { kind }).catch(report);
  };
button("to-trash").onclick = () => {
  publish();
  menu.hidePopover();
  void invoke("trash").catch(report);
};
const sendDialog = document.querySelector<HTMLDialogElement>("#send-dialog")!;
const peerList = document.querySelector<HTMLElement>("#peers")!;
const sendStatus = document.querySelector<HTMLOutputElement>("#send-status")!;
async function send(addr: string) {
  if (!addr.trim()) return;
  publish();
  sendStatus.textContent = messages.sending;
  try {
    await invoke("send_note", { addr });
    sendStatus.textContent = messages.sent;
  } catch (error) {
    console.error(error);
    sendStatus.textContent =
      error === "encrypted-note"
        ? messages["encrypted-send-blocked"]
        : messages["send-failed"];
  }
}
button("send").onclick = async () => {
  menu.hidePopover();
  publish();
  peerList.replaceChildren();
  sendStatus.textContent = messages.searching;
  sendDialog.showModal();
  const found = await invoke<{ name: string; addr: string }[]>("peers").catch(
    (error) => {
      console.error(error);
      return [];
    },
  );
  sendStatus.textContent = found.length ? "" : messages["no-peers"];
  for (const peer of found) {
    const item = document.createElement("button");
    item.textContent = `${peer.name} (${peer.addr})`;
    item.onclick = () => void send(peer.addr);
    peerList.append(item);
  }
};
button("send-address").onclick = () => void send(field("address").value);
button("close-send").onclick = () => sendDialog.close();
button("conceal").onclick = button("reveal").onclick = () => {
  publish();
  menu.hidePopover();
  const hidden = !note.content_hidden;
  void invoke("conceal", { hidden })
    .then(() => {
      note.content_hidden = hidden;
      if (hidden) {
        view?.destroy();
        view = undefined;
      }
      display();
    })
    .catch(report);
};
const encryptDialog =
  document.querySelector<HTMLDialogElement>("#encrypt-dialog")!;
const encryptError =
  document.querySelector<HTMLOutputElement>("#encrypt-error")!;
const unlockError = document.querySelector<HTMLOutputElement>("#unlock-error")!;
const encryptWarnings =
  document.querySelector<HTMLElement>("#encrypt-warnings")!;
let encryptMode = "set";
function dialogError(target: HTMLOutputElement, error: unknown) {
  console.error(error);
  target.textContent =
    error === "wrong-passphrase"
      ? messages["wrong-passphrase"]
      : messages.error;
}
function openEncrypt(mode: "set" | "decrypt") {
  encryptMode = mode;
  field("passphrase").value = "";
  field("passphrase-confirm").value = "";
  encryptError.textContent = "";
  const set = mode === "set";
  encryptWarnings.hidden = !set;
  field("passphrase-confirm").hidden = !set;
  button("encrypt-apply").textContent = set
    ? messages["encrypt-apply"]
    : messages.decrypt;
  encryptDialog.showModal();
  field("passphrase").focus();
}
button("encrypt").onclick = () => {
  menu.hidePopover();
  openEncrypt("set");
};
button("decrypt").onclick = () => {
  menu.hidePopover();
  openEncrypt("decrypt");
};
button("cancel").onclick = () => encryptDialog.close();
button("encrypt-apply").onclick = () => {
  const passphrase = field("passphrase").value;
  if (encryptMode === "set") {
    if (!passphrase) {
      encryptError.textContent = messages["passphrase-empty"];
      return;
    }
    if (passphrase !== field("passphrase-confirm").value) {
      encryptError.textContent = messages["passphrase-mismatch"];
      return;
    }
  }
  const command = encryptMode === "set" ? "encrypt_note" : "decrypt_note";
  void invoke(command, { passphrase })
    .then(() => encryptDialog.close())
    .catch((error) => dialogError(encryptError, error));
};
button("unlock").onclick = () => {
  unlockError.textContent = "";
  const passphrase = field("unlock-passphrase").value;
  void invoke("unlock_note", { passphrase })
    .then(() => {
      field("unlock-passphrase").value = "";
    })
    .catch((error) => dialogError(unlockError, error));
};
button("lock-note").onclick = () => {
  menu.hidePopover();
  publish();
  void invoke("lock_note")
    .then(() => {
      unlockError.textContent = "";
    })
    .catch(report);
};
async function attach(file?: File) {
  if (snapshot.readonly || note.content_hidden || note.folded) return;
  let paste: number[] | null = null;
  if (file) {
    const bitmap = await createImageBitmap(file);
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    canvas.getContext("2d")!.drawImage(bitmap, 0, 0);
    bitmap.close();
    const blob = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((b) => (b ? resolve(b) : reject())),
    );
    paste = Array.from(new Uint8Array(await blob.arrayBuffer()));
  }
  const link = await invoke<string | null>("attach", { paste });
  if (link && view && !snapshot.readonly) {
    view.dispatch(view.state.replaceSelection(link));
    view.focus();
  }
}
button("attach").onclick = () => {
  menu.hidePopover();
  void attach().catch(report);
};
editor.addEventListener(
  "paste",
  (event) => {
    const image = Array.from(event.clipboardData?.files ?? []).find((f) =>
      f.type.startsWith("image/"),
    );
    if (!image) return;
    event.preventDefault();
    event.stopPropagation();
    void attach(image).catch(report);
  },
  true,
);
button("new").onclick = () => void invoke("new_note").catch(report);
button("hide").onclick = () => {
  publish();
  void invoke("hide").catch(report);
};
button("pin").hidden = wayland;
button("pin").onclick = () => {
  const pinned = !note.pinned;
  void invoke("pin", { pinned })
    .then(() => {
      note.pinned = pinned;
      render();
    })
    .catch(report);
};
button("fold").onclick = title.ondblclick = () =>
  void toggleFold().catch(report);
document.addEventListener(
  "keydown",
  (event) => {
    if (
      (event.ctrlKey || event.metaKey) &&
      event.code === "Key" + snapshot.settings.keys[3] &&
      !event.altKey &&
      !event.shiftKey &&
      !event.isComposing
    ) {
      event.preventDefault();
      if (!event.repeat) void toggleFold().catch(report);
    }
  },
  true,
);

title.onmousedown = (event) => {
  if (event.button !== 0) return;
  document.onmousemove = (move) => {
    if (!(move.buttons & 1)) {
      document.onmousemove = null;
      return;
    }
    if (
      Math.hypot(move.clientX - event.clientX, move.clientY - event.clientY) > 3
    ) {
      document.onmousemove = null;
      void invoke("drag").catch(report);
    }
  };
};
for (const choice of ["first", "second", "both"]) {
  button(choice).onclick = () => {
    const versions = snapshot.conflict?.versions;
    void invoke("resolve", { choice, versions }).catch(report);
  };
}
function display() {
  translate();
  alertBox.hidden = true;
  if (snapshot.invalid) warn(messages.invalid);
  else if (snapshot.readonly && !snapshot.conflict) warn(messages.readonly);
  else if (wayland) warn(messages.unsupported);
  render();
  focusEditor();
}
await listen("storage-error", () => warn(messages["storage-error"]));
let pending = false;
async function refresh() {
  const epoch = editEpoch;
  const latest = await invoke<Snapshot>("initialize");
  if (!latest) return;
  if (composing) {
    pending = true;
    return;
  }
  Object.assign(messages, latest.messages);
  // IPC is FIFO: an edit sent while this refresh was in flight was processed
  // after initialize, so the snapshot text is older than the local one.
  if (epoch !== editEpoch) latest.note.text = note.text;
  // Rebuild the view only for what it bakes in at construction: doc, readonly, language.
  const keep =
    view &&
    latest.note.text === note.text &&
    latest.readonly === snapshot.readonly &&
    latest.settings.language === snapshot.settings.language;
  snapshot = latest;
  Object.assign(note, latest.note);
  if (!keep) {
    view?.destroy();
    view = undefined;
  }
  display();
}
await listen("storage-change", refresh);
await listen("preferences", refresh);
editor.addEventListener("compositionend", () =>
  setTimeout(() => {
    if (pending) {
      pending = false;
      void refresh().catch(report);
    }
  }, 0),
);
display();
await invoke("ready");
requestAnimationFrame(() =>
  requestAnimationFrame(() => void invoke("painted")),
);
