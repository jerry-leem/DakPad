import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import "./panels.css";

type Preferences = {
  settings: {
    language: string;
    keys: string[];
    receive: boolean;
    failed: number[];
  };
  messages: Record<string, string>;
  mac: boolean;
};
type Page = {
  total: number;
  tags: string[];
  entries: {
    id: string;
    title: string;
    mtime: number;
    tags: string[];
    alarm: string | null;
    hidden: boolean;
    encrypted: boolean;
  }[];
};
const root = document.body;
root.className = "panel";
const alertBox = document.createElement("div");
alertBox.role = "alert";
let prefs = await invoke<Preferences>("preferences");
let m = prefs.messages;
function report(e: unknown) {
  console.error(e);
  alertBox.textContent = m.error;
}
function action(text: string, run: () => Promise<unknown>) {
  const button = document.createElement("button");
  button.textContent = text;
  button.type = "button";
  button.onclick = () => void run().catch(report);
  return button;
}
function select(options: string[], value: string, raw = false) {
  const field = document.createElement("select");
  for (const option of options)
    field.add(new Option(raw ? option : m[option], option));
  field.value = value;
  return field;
}
function settings() {
  const { keys, language, failed } = prefs.settings;
  const form = document.createElement("form");
  const lang = select(["ko", "en"], language);
  const langLabel = document.createElement("label");
  langLabel.append(m.language, lang);
  const heading = document.createElement("h2");
  heading.textContent = m.shortcuts;
  form.append(langLabel, heading);
  const fields = ["new", "toggle", "search", "fold"].map((name, i) => {
    const label = document.createElement("label");
    const shortcut = document.createElement("span");
    const field = select(
      Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
      keys[i],
      true,
    );
    const prefix = prefs.mac ? m.cmd : m.ctrl;
    shortcut.append(
      prefix + " + " + (i < 3 ? (prefs.mac ? m.option : m.alt) + " + " : ""),
      field,
    );
    label.append(m[name], shortcut);
    form.append(label);
    if (failed.includes(i)) {
      const issue = document.createElement("small");
      issue.textContent = m.failed;
      form.append(issue);
    }
    return field;
  });
  const receive = document.createElement("input");
  receive.type = "checkbox";
  receive.checked = prefs.settings.receive;
  const receiveLabel = document.createElement("label");
  receiveLabel.append(receive, m["receive-setting"]);
  form.append(receiveLabel);
  const save = action(m.save, async () => {
    await invoke("configure", {
      settings: {
        language: lang.value,
        keys: fields.map((f) => f.value),
        receive: receive.checked,
      },
    });
  });
  save.className = "primary";
  form.append(save);
  root.replaceChildren(form, alertBox);
}

const input = document.createElement("input");
input.type = "search";
let filter = "all",
  tag: string | null = null,
  sort = "modified",
  serial = 0;
const sidebar = document.createElement("nav");
const list = document.createElement("section");
const counter = document.createElement("output");
async function search(offset = 0) {
  const request = ++serial;
  const trash = filter === "trash";
  const page = await invoke<Page>("search", {
    filter: {
      query: input.value,
      tag,
      trash,
      alarms: filter === "alarms",
      alphabetical: sort === "alphabetical",
      offset,
    },
  });
  if (request !== serial) return;
  const locale = prefs.settings.language;
  const date = new Intl.DateTimeFormat(locale, {
    dateStyle: "medium",
    timeStyle: "short",
  });
  counter.textContent = new Intl.NumberFormat(locale).format(page.total);
  function category(id: string, value: string | null = null) {
    const b = action(value === null ? m[id] : value, async () => {
      filter = id;
      tag = value;
      await search();
    });
    b.setAttribute("aria-pressed", String(id === filter && value === tag));
    return b;
  }
  if (!offset) {
    const heading = document.createElement("h3");
    heading.textContent = m.tags;
    sidebar.replaceChildren(
      category("all"),
      category("alarms"),
      category("trash"),
      heading,
      ...page.tags.map((t) => category("tags", t)),
    );
    list.replaceChildren();
    list.scrollTop = 0;
  }
  list.querySelector(".more")?.remove();
  if (!page.total) list.textContent = m["no-results"];
  for (const entry of page.entries) {
    const row = document.createElement("article");
    const info = document.createElement("div");
    const title = document.createElement("strong");
    title.textContent = entry.encrypted
      ? m["encrypted-note"]
      : entry.hidden
        ? m.masked
        : entry.title || m.empty;
    const detail = document.createElement("small");
    detail.textContent = [
      date.format(entry.mtime),
      ...entry.tags.map((t) => "#" + t),
    ].join("  ·  ");
    info.append(title, detail);
    if (entry.alarm && Number.isFinite(Date.parse(entry.alarm))) {
      const alarm = document.createElement("small");
      alarm.textContent = m.alarm + "  " + date.format(new Date(entry.alarm));
      info.append(alarm);
    }
    row.append(info);
    if (trash) {
      for (const permanent of [false, true])
        row.append(
          action(m[permanent ? "delete" : "restore"], async () => {
            await invoke("from_trash", { id: entry.id, permanent });
            await search();
          }),
        );
    } else {
      row.tabIndex = 0;
      const open = () =>
        void invoke("open_note", { id: entry.id }).catch(report);
      row.ondblclick = open;
      row.onkeydown = (e) => {
        if (e.key === "Enter") open();
      };
    }
    list.append(row);
  }
  if (offset + page.entries.length < page.total) {
    const more = action(m.more, () => search(offset + page.entries.length));
    more.className = "more";
    list.append(more);
  }
}
async function manager() {
  const tools = document.createElement("div");
  tools.className = "tools";
  const add = action(m.new, () => invoke("new_note"));
  add.className = "primary";
  const importHmd = action(m["import-hmd"], () => invoke("import_hmd"));
  input.placeholder = m.query;
  input.setAttribute("aria-label", m.search);
  input.oninput = () => void search().catch(report);
  const order = select(["modified", "alphabetical"], sort);
  order.setAttribute("aria-label", m.sort);
  order.onchange = () => {
    sort = order.value;
    void search().catch(report);
  };
  tools.append(
    input,
    counter,
    order,
    add,
    importHmd,
    action(m.settings, () => invoke("open_panel", { kind: "settings" })),
  );
  const columns = document.createElement("div");
  columns.className = "columns";
  columns.append(sidebar, list);
  root.replaceChildren(tools, columns, alertBox);
  await search();
  input.focus();
}
const isManager = getCurrentWindow().label === "manager";
function render() {
  document.documentElement.lang = prefs.settings.language;
  document.title = m[isManager ? "manager" : "settings"];
  if (isManager) return manager();
  settings();
}
await listen("preferences", async () => {
  prefs = await invoke<Preferences>("preferences");
  m = prefs.messages;
  await render();
});
await listen("storage-error", () => {
  alertBox.textContent = m["storage-error"];
});
if (isManager) {
  await listen("library-change", () => void search().catch(report));
  await listen("focus-panel", () => {
    input.focus();
    input.select();
  });
}
await Promise.resolve(render()).catch(report);
await invoke("ready");
