import { getVersion } from "@tauri-apps/api/app";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { api, type Update } from "./api";
import { type Actions, formatTime, Modal } from "./ui";

const HOUR = 60 * 60 * 1000;

// 和主題一樣只屬於這台電腦，所以不放進資料庫與 WebDAV 備份。
const AUTO = "update-auto";
const STATE = "update-state";

interface State {
  /** 檢查時的版本。更新程式後就不同，舊的結果要作廢，否則會提示已經裝好的版本。 */
  from: string;
  checkedAt: number;
  found: Update | null;
  /** 使用者選擇略過的版本；之後有更新的才再提示。 */
  skipped?: string;
}

function readState(): State | undefined {
  try {
    return JSON.parse(localStorage.getItem(STATE) ?? "null") ?? undefined;
  } catch {
    return undefined;
  }
}

/** 檢查新版本；自動檢查每天最多一次，失敗時不打擾，留待下次再試。 */
export function useUpdate() {
  const [current, setCurrent] = useState<string>();
  const [auto, setAuto] = useState(() => localStorage.getItem(AUTO) !== "0");
  const [saved, setSaved] = useState(readState);
  const [open, setOpen] = useState(false);
  const state = saved && saved.from === current ? saved : undefined;
  const latest = useRef(state);
  latest.current = state;

  const save = useCallback((next: State) => {
    localStorage.setItem(STATE, JSON.stringify(next));
    setSaved(next);
  }, []);
  const check = useCallback(
    async (from: string) => {
      const found = await api.checkUpdate();
      save({ from, checkedAt: Date.now(), found, skipped: latest.current?.skipped });
      return found;
    },
    [save],
  );

  useEffect(() => void getVersion().then(setCurrent, () => {}), []);
  useEffect(() => {
    if (!current || !auto) return;
    const run = () => {
      if (Date.now() - (latest.current?.checkedAt ?? 0) >= 24 * HOUR) check(current).catch(() => {});
    };
    // 稍等一下，不和開啟時的讀取搶資源。
    const first = setTimeout(run, 20_000);
    const timer = setInterval(run, HOUR);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [current, auto, check]);

  const found = state?.found ?? undefined;
  return {
    current,
    auto,
    checkedAt: state?.checkedAt,
    found,
    /** 要主動提示的版本；略過的只在設定頁看得到。 */
    available: found && found.version !== state?.skipped ? found : undefined,
    open: open && !!found,
    setOpen,
    setAuto: (on: boolean) => {
      localStorage.setItem(AUTO, on ? "1" : "0");
      setAuto(on);
    },
    check: async () => {
      if (current && (await check(current))) setOpen(true);
      else return "目前已是最新版本";
    },
    skip: () => {
      if (state?.found) save({ ...state, skipped: state.found.version });
      setOpen(false);
    },
  };
}

export type Updater = ReturnType<typeof useUpdate>;

export function UpdateSettings({ update, run, busy }: { update: Updater } & Actions) {
  const { current, auto, checkedAt, found } = update;
  return (
    <>
      <h3>版本更新</h3>
      <div className="row spread">
        <span>
          目前版本 {current ?? "…"}
          {found && `，有新版本 ${found.version}`}
        </span>
        <span className="row">
          {found && (
            <button disabled={busy} onClick={() => update.setOpen(true)}>
              查看新版本
            </button>
          )}
          <button disabled={busy || !current} onClick={() => void run(update.check)}>
            檢查更新
          </button>
        </span>
      </div>
      <label className="check">
        <input type="checkbox" checked={auto} onChange={(event) => update.setAuto(event.target.checked)} />
        每天自動檢查一次
      </label>
      <p className="hint">
        從 GitHub 讀取最新的版本資訊，不會傳送 Skill、MCP 或設定的內容，也不會自動下載或安裝。{checkedAt && `上次檢查：${formatTime(checkedAt / 1000)}。`}
      </p>
    </>
  );
}

export function UpdateDialog({ update, run, busy }: { update: Updater } & Actions) {
  const { current, found } = update;
  if (!update.open || !found) return null;
  const published = found.published_at ? Date.parse(found.published_at) : NaN;
  return (
    <Modal
      title={`有新版本 ${found.version}`}
      onClose={() => update.setOpen(false)}
      footer={
        <>
          <button onClick={() => update.setOpen(false)}>稍後</button>
          <button onClick={update.skip}>略過這個版本</button>
          <button className="primary" disabled={busy} onClick={() => void run(() => api.openRelease(found.version))}>
            開啟下載頁
          </button>
        </>
      }
    >
      <p>
        目前版本 {current}
        {!Number.isNaN(published) && `，新版本發布於 ${new Date(published).toLocaleDateString("zh-TW")}`}。
      </p>
      <Notes text={found.notes} />
      <p className="hint">會用瀏覽器開啟 GitHub 的發布頁。安裝前請先完全結束 SkillScope，包含縮在系統匣的。</p>
    </Modal>
  );
}

/** 只處理發布說明會用到的標題、清單、粗體與程式碼；其他內容照原文顯示，不當成 HTML。 */
function Notes({ text }: { text: string }) {
  const lines = text.split(/\r?\n/).filter((line) => line.trim());
  if (lines.length === 0) return null;
  return (
    <div className="notes">
      {lines.map((line, index) => {
        const heading = /^#{1,6}\s+(.*)/.exec(line);
        if (heading) return <h3 key={index}>{inline(heading[1] ?? "")}</h3>;
        const item = /^\s*[-*]\s+(.*)/.exec(line);
        return (
          <p key={index} className={item ? "item" : undefined}>
            {inline(item?.[1] ?? line)}
          </p>
        );
      })}
    </div>
  );
}

const inline = (text: string): ReactNode[] =>
  text.split(/(\*\*[^*]+\*\*|`[^`]+`)/).map((part, index) => {
    if (part.startsWith("**") && part.length > 4) return <strong key={index}>{part.slice(2, -2)}</strong>;
    if (part.startsWith("`") && part.length > 2) return <code key={index}>{part.slice(1, -1)}</code>;
    return part;
  });
