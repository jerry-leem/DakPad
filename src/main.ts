import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { EditorView, keymap, placeholder } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import "./style.css";

type Snapshot = {
  note: { text: string; color: string; folded: boolean; pinned: boolean };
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

function warn(message: string) {
  alertBox.textContent = message;
  alertBox.hidden = false;
}
function report(error: unknown) {
  console.error(error);
  warn(messages.error);
}
function label(id: string, key = id) {
  button(id).title = messages[key];
  button(id).setAttribute("aria-label", messages[key]);
}
function render() {
  title.textContent = note.folded
    ? ""
    : note.text.split("\n", 1)[0].trim() || messages.empty;
  title.title = title.textContent;
  editor.hidden = note.folded || !!snapshot.conflict;
  comparison.hidden = note.folded || !snapshot.conflict;
  button("color").disabled = snapshot.readonly;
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
function publish() {
  if (!view || view.compositionStarted) return;
  const text = view.state.doc.toString();
  if (text === note.text && !composing) return;
  composing = false;
  note.text = text;
  render();
  void invoke("edit", { text, composing: false }).catch(report);
}
function focusEditor() {
  if (note.folded || snapshot.conflict) return;
  view ??= new EditorView({
    parent: editor,
    doc: note.text,
    extensions: [
      history(),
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
for (const id of ["new", "hide", "pin", "color"]) label(id);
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
      event.code === "KeyE" &&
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
  button(choice).textContent = messages[choice];
  button(choice).onclick = () => {
    const versions = snapshot.conflict?.versions;
    void invoke("resolve", { choice, versions }).catch(report);
  };
}
function display() {
  alertBox.hidden = true;
  if (snapshot.invalid) warn(messages.invalid);
  else if (snapshot.readonly && !snapshot.conflict) warn(messages.readonly);
  else if (wayland) warn(messages.unsupported);
  render();
  focusEditor();
}
await listen("storage-error", () => warn(messages["storage-error"]));
await listen("storage-change", async () => {
  const latest = await invoke<Snapshot>("initialize");
  if (composing) return;
  view?.destroy();
  view = undefined;
  snapshot = latest;
  Object.assign(note, latest.note);
  display();
});
display();
await invoke("ready");
requestAnimationFrame(() =>
  requestAnimationFrame(() => void invoke("painted")),
);
