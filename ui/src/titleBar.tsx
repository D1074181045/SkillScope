import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { MAC } from "./tray";

/**
 * 取代系統的標題列：可拖曳視窗、按兩下最大化，右側是視窗按鈕。
 * macOS 沿用系統的紅綠燈按鈕，這裡只負責拖曳。
 */
export function TitleBar() {
  return (
    <div className="titlebar" data-tauri-drag-region>
      {!MAC && <WindowButtons />}
    </div>
  );
}

function WindowButtons() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    // 拖到螢幕邊緣或用快速鍵也會最大化，所以看視窗大小，而不是只看按鈕。
    const check = () => void getCurrentWindow().isMaximized().then(setMaximized, () => {});
    check();
    window.addEventListener("resize", check);
    return () => window.removeEventListener("resize", check);
  }, []);
  const act = (task: Promise<void>) => void task.catch((error) => console.error("無法操作視窗", error));
  const button = (label: string, path: string, run: () => Promise<void>, className?: string) => (
    // 和系統的按鈕一樣不參與 Tab 順序；鍵盤可用 Alt+F4 等系統快速鍵。
    <button type="button" tabIndex={-1} className={className} aria-label={label} title={label} onClick={() => act(run())}>
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d={path} />
      </svg>
    </button>
  );
  return (
    <>
      {button("最小化", "M0 5.5h10", () => getCurrentWindow().minimize())}
      {button(
        maximized ? "還原視窗" : "最大化",
        maximized ? "M.5 2.5h7v7h-7zM2.5 2.5v-2h7v7h-2" : "M.5.5h9v9h-9z",
        () => getCurrentWindow().toggleMaximize(),
      )}
      {button("關閉", "M.5.5l9 9M9.5.5l-9 9", () => getCurrentWindow().close(), "close")}
    </>
  );
}
