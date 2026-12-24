import { invoke } from "@tauri-apps/api/core";
import { markdown } from "@codemirror/lang-markdown";
import { GFM } from "@lezer/markdown";
import { syntaxTree } from "@codemirror/language";
import {
  Decoration,
  EditorView,
  WidgetType,
  ViewPlugin,
  ViewUpdate,
} from "@codemirror/view";
import type { Range } from "@codemirror/state";

class Task extends WidgetType {
  position: number;
  constructor(
    position: number,
    readonly checked: boolean,
    readonly label: string,
    readonly locked: boolean,
  ) {
    super();
    this.position = position;
  }
  toDOM(view: EditorView) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = this.checked;
    box.disabled = this.locked;
    box.setAttribute("aria-label", this.label);
    box.onmousedown = (e) => e.preventDefault();
    box.onchange = () =>
      view.dispatch({
        changes: {
          from: this.position,
          to: this.position + 3,
          insert: box.checked ? "[x]" : "[ ]",
        },
      });
    return box;
  }
}

class Link extends WidgetType {
  constructor(
    readonly title: string,
    readonly url: string,
    readonly picture: boolean,
    readonly report: (e: unknown) => void,
  ) {
    super();
  }
  eq(other: Link) {
    return (
      this.url === other.url &&
      this.title === other.title &&
      this.picture === other.picture
    );
  }
  toDOM(view: EditorView) {
    const button = document.createElement("button");
    button.className = "md-link";
    button.textContent = this.title || this.url;
    if (this.picture && this.url.startsWith("../attachments/")) {
      void invoke<ArrayBuffer>("image", { url: this.url })
        .then((data) => {
          if (!button.isConnected) return;
          const image = document.createElement("img");
          image.alt = button.textContent || "";
          image.onload = () => view.requestMeasure();
          image.src = URL.createObjectURL(new Blob([data]));
          button.replaceChildren(image);
        })
        .catch(this.report);
    }
    button.onclick = () =>
      void invoke("open_link", { url: this.url }).catch(this.report);
    return button;
  }
  destroy(dom: HTMLElement) {
    const image = dom.querySelector("img");
    if (image) URL.revokeObjectURL(image.src);
  }
}

export function formatting(
  locked: boolean,
  task: string,
  report: (e: unknown) => void,
) {
  function decorate(view: EditorView) {
    const { state } = view;
    const { doc } = state;
    const current = locked ? -1 : doc.lineAt(state.selection.main.head).number;
    const marks: Range<Decoration>[] = [];
    for (const { from, to } of view.visibleRanges) {
      syntaxTree(state).iterate({
        from,
        to,
        enter(node) {
          const { name, from: start, to: end } = node;
          if (
            start === end ||
            doc.lineAt(start).number === current ||
            doc.lineAt(end).number !== doc.lineAt(start).number
          )
            return;
          const raw = doc.sliceString(start, end);
          if (name === "Link" || name === "Image") {
            const url = node.node.getChild("URL");
            if (!url) return false;
            const label = raw.slice(
              name === "Image" ? 2 : 1,
              raw.lastIndexOf("]("),
            );
            marks.push(
              Decoration.replace({
                widget: new Link(
                  label,
                  doc.sliceString(url.from, url.to),
                  name === "Image",
                  report,
                ),
              }).range(start, end),
            );
            return false;
          }
          if (name === "TaskMarker") {
            marks.push(
              Decoration.replace({
                widget: new Task(start, raw !== "[ ]", task, locked),
              }).range(start, end),
            );
          } else if (
            [
              "HeaderMark",
              "CodeMark",
              "EmphasisMark",
              "StrikethroughMark",
              "QuoteMark",
            ].includes(name)
          ) {
            marks.push(Decoration.replace({}).range(start, end));
          } else if (name === "ListMark" && !/^\d/.test(raw)) {
            marks.push(
              Decoration.mark({ class: "md-bullet" }).range(start, end),
            );
          } else if (
            /^(ATXHeading|SetextHeading|StrongEmphasis|Emphasis|InlineCode|CodeText|Strikethrough|Blockquote)/.test(
              name,
            )
          ) {
            marks.push(
              Decoration.mark({ class: "md-" + name.replace(/\d$/, "") }).range(
                start,
                end,
              ),
            );
          }
        },
      });
    }
    return Decoration.set(marks, true);
  }
  return [
    markdown({ extensions: GFM, addKeymap: false, completeHTMLTags: false }),
    ViewPlugin.fromClass(
      class {
        decorations;
        constructor(view: EditorView) {
          this.decorations = decorate(view);
        }
        update(u: ViewUpdate) {
          if (u.view.composing) {
            const mapped = this.decorations.map(u.changes);
            // map() keeps the same widget instances, so refresh the offset
            // Task widgets bake in or a checkbox click dispatches at a stale
            // position while the document above them grows during composition.
            mapped.between(0, u.state.doc.length, (from, _to, value) => {
              const widget = value.spec.widget;
              if (widget instanceof Task) widget.position = from;
            });
            this.decorations = mapped;
            return;
          }
          if (
            u.docChanged ||
            u.selectionSet ||
            u.viewportChanged ||
            syntaxTree(u.startState) !== syntaxTree(u.state)
          )
            this.decorations = decorate(u.view);
        }
      },
      { decorations: (v) => v.decorations },
    ),
  ];
}
