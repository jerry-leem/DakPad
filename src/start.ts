import "./style.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
const label = getCurrentWindow().label;
if (label === "manager" || label === "settings") await import("./panels");
else await import("./main");
