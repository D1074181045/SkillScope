import { useEffect } from "react";
import { api } from "./api";

const HOUR = 60 * 60 * 1000;

/** 開啟後與每小時檢查一次是否該備份；要不要備份由核心判斷。 */
export function useAutoBackup(onError: (message: string) => void) {
  useEffect(() => {
    let warned = false;
    const check = () =>
      void api.autoWebdav().catch((error) => {
        // 離線時每小時都會失敗，只提示一次；設定頁會留下最近的原因。
        if (!warned) onError(`自動備份到 WebDAV 失敗：${error}`);
        warned = true;
      });
    // 稍等一下，不和開啟時的讀取搶資源。
    const first = setTimeout(check, 10_000);
    const timer = setInterval(check, HOUR);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [onError]);
}
