import { invoke } from "@tauri-apps/api/core";
import { EditorView, keymap, placeholder } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import "./style.css";

const { note, messages, wayland } = await invoke<{
  note: { text: string; color: string; folded: boolean; pinned: boolean };
  messages: Record<string, string>;
  wayland: boolean;
}>("initialize");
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
  editor.hidden = note.folded;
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
function publish() {
  if (!view || view.compositionStarted) return;
  const text = view.state.doc.toString();
  if (text === note.text) return;
  note.text = text;
  render();
  void invoke("edit", { text }).catch(report);
}
function focusEditor() {
  if (note.folded) return;
  view ??= new EditorView({
    parent: editor,
    doc: note.text,
    extensions: [
      history(),
      keymap.of([...defaultKeymap, ...historyKeymap]),
      EditorView.lineWrapping,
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
editor.addEventListener("compositionend", () => setTimeout(publish, 0));

async function toggleFold() {
  const folded = !note.folded;
  if (folded) palette.hidePopover?.();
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
button("hide").onclick = () => void invoke("hide").catch(report);
button("pin").hidden = wayland;
if (wayland) warn(messages.unsupported);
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
render();
focusEditor();
await invoke("ready");
requestAnimationFrame(() =>
  requestAnimationFrame(() => void invoke("painted")),
);
