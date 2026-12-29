import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import type { Actions } from "./ui";

export const MAC = navigator.userAgent.includes("Mac");
const TRAY = MAC ? "選單列" : "系統匣";

type Choice = "minimize" | "close";

// 和主題一樣只屬於這台電腦，所以不放進資料庫與 WebDAV 備份。
const KEYS = { minimize: "minimize-to-tray", close: "close-to-tray" } as const;

const read = (choice: Choice) => localStorage.getItem(KEYS[choice]) === "1";
const send = (value: Record<Choice, boolean>) => invoke<void>("set_tray", value);

/** 開啟時把上次的選擇告訴視窗；失敗時維持一般的最小化與關閉。 */
export function applyTray() {
  const value = { minimize: read("minimize"), close: read("close") };
  if (value.minimize || value.close) send(value).catch((error) => console.error("無法套用視窗設定", error));
}

const GROUPS: { id: Choice; title: string; normal: [string, string]; tray: string }[] = [
  {
    id: "minimize",
    title: "最小化時",
    normal: ["縮到工作列", "一般的最小化。"],
    tray: "工作列不顯示，按系統匣的圖示叫回視窗。",
  },
  {
    id: "close",
    title: "關閉視窗時",
    normal: ["結束程式", "自動備份也會停止。"],
    tray: `程式繼續執行，自動備份照常進行。要結束時，在${TRAY}的圖示${MAC ? "按一下" : "按右鍵"}選「結束」。`,
  },
];

export function TraySettings({ run, busy }: Actions) {
  const [value, setValue] = useState(() => ({ minimize: read("minimize"), close: read("close") }));
  const choose = (id: Choice, on: boolean) =>
    void run(async () => {
      const next = { ...value, [id]: on };
      await send(next);
      localStorage.setItem(KEYS[id], on ? "1" : "0");
      setValue(next);
    });
  return (
    <>
      <h3>視窗</h3>
      {/* macOS 的最小化固定收進 Dock。 */}
      {GROUPS.filter(({ id }) => id === "close" || !MAC).map(({ id, title, normal, tray }) => (
        <div key={id} className="window-choice">
          <p id={`${id}-title`}>{title}</p>
          <div className="modes" role="radiogroup" aria-labelledby={`${id}-title`}>
            {[
              { on: false, label: normal[0], hint: normal[1] },
              { on: true, label: `縮到${TRAY}`, hint: tray },
            ].map(({ on, label, hint }) => (
              <label key={label}>
                <input type="radio" name={`window-${id}`} disabled={busy} checked={value[id] === on} onChange={() => choose(id, on)} />
                <span>
                  <strong>{label}</strong>
                  <small>{hint}</small>
                </span>
              </label>
            ))}
          </div>
        </div>
      ))}
    </>
  );
}
