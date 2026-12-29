import { getCurrentWindow } from "@tauri-apps/api/window";
import { useState } from "react";
import { Icon, type IconName } from "./icons";

const THEMES = [
  { id: "system", label: "跟隨系統", icon: "monitor" },
  { id: "light", label: "淺色", icon: "sun" },
  { id: "dark", label: "深色", icon: "moon" },
] as const satisfies { id: string; label: string; icon: IconName }[];

type Theme = (typeof THEMES)[number]["id"];

const KEY = "theme";

const readTheme = (): Theme => THEMES.find(({ id }) => id === localStorage.getItem(KEY))?.id ?? "system";

/** 畫面由 CSS 的 color-scheme 決定；視窗外框與 macOS 的視窗按鈕屬於作業系統，要另外通知。 */
export function applyTheme(theme = readTheme()) {
  document.documentElement.style.colorScheme = theme === "system" ? "" : theme;
  getCurrentWindow()
    .setTheme(theme === "system" ? null : theme)
    .catch((error) => console.error("無法變更視窗的主題", error));
}

export function ThemeSwitch() {
  const [theme, setTheme] = useState(readTheme);
  return (
    <div className="themes" role="radiogroup" aria-label="主題">
      {THEMES.map(({ id, label, icon }) => (
        <label key={id} title={label}>
          <input
            type="radio"
            name="theme"
            aria-label={label}
            checked={theme === id}
            onChange={() => {
              localStorage.setItem(KEY, id);
              setTheme(id);
              applyTheme(id);
            }}
          />
          <Icon name={icon} />
        </label>
      ))}
    </div>
  );
}
