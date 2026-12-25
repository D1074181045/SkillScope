import { useCallback, useEffect, useState } from "react";
import { api, type LibraryBackup, type LibraryPreview, type WebdavInfo } from "./api";
import { type Actions, Confirm, formatSize, formatTime, Modal } from "./ui";

const EMPTY = { url: "", username: "", password: "", passphrase: "", again: "", keep: "10", auto: true };
const MIN_PASSPHRASE = 8;

/** 設定頁的 WebDAV 區塊；密碼只寫入、不讀回。 */
export function Webdav({ run, busy, onRestored }: { onRestored: () => void } & Actions) {
  const [info, setInfo] = useState<WebdavInfo | null>();
  const [form, setForm] = useState(EMPTY);
  const [dialog, setDialog] = useState<"restore" | "clear">();
  const [error, setError] = useState("");

  const load = useCallback(async (reset: boolean) => {
    const info = await api.webdav();
    setInfo(info);
    if (reset) setForm(info ? { ...EMPTY, url: info.url, username: info.username, keep: String(info.keep), auto: info.auto } : EMPTY);
  }, []);
  useEffect(() => void load(true).catch((error) => setError(String(error))), [load]);

  const set = (patch: Partial<typeof EMPTY>) => setForm((old) => ({ ...old, ...patch }));
  const keep = Number(form.keep);
  const changed = info
    ? form.url !== info.url || form.username !== info.username || form.keep !== String(info.keep) || form.auto !== info.auto || !!form.password || !!form.passphrase
    : true;
  const mismatch = form.passphrase !== form.again;
  const valid =
    !!form.url.trim() &&
    Number.isInteger(keep) &&
    keep >= 1 &&
    keep <= 100 &&
    !mismatch &&
    (form.passphrase ? [...form.passphrase].length >= MIN_PASSPHRASE : !!info);

  const save = () =>
    void run(async () => {
      await api.saveWebdav({
        url: form.url,
        username: form.username,
        // 第一次設定時允許空白：有些伺服器不需要密碼。
        password: form.password || (info ? null : ""),
        passphrase: form.passphrase || null,
        keep,
        auto: form.auto,
      });
      await load(true);
      return "已儲存 WebDAV 設定";
    });
  const backup = () =>
    void run(async () => {
      try {
        await api.backupWebdav();
      } finally {
        await load(false);
      }
      return "已備份到 WebDAV";
    });

  return (
    <>
      <h3>WebDAV 備份</h3>
      <p className="hint">
        把 Skill、MCP（含金鑰）、Preset、自訂 Agent、專案清單與勾選加密後，存到你的 WebDAV。會建立 SkillScope 資料夾，不會動到其他檔案。
      </p>
      {error && <p className="notice error">{error}</p>}
      <form
        className="webdav"
        onSubmit={(event) => {
          event.preventDefault();
          save();
        }}
      >
        <label className="field wide">
          網址
          <input value={form.url} placeholder="https://nas.example.com/dav" spellCheck={false} onChange={(event) => set({ url: event.target.value })} />
        </label>
        <label className="field">
          帳號
          <input value={form.username} autoComplete="off" spellCheck={false} onChange={(event) => set({ username: event.target.value })} />
        </label>
        <label className="field">
          WebDAV 密碼
          <input type="password" autoComplete="new-password" value={form.password} placeholder={info ? "已儲存，留空不變更" : ""} onChange={(event) => set({ password: event.target.value })} />
        </label>
        <label className="field">
          備份密碼
          <input
            type="password"
            autoComplete="new-password"
            value={form.passphrase}
            placeholder={info ? "已儲存，留空不變更" : `至少 ${MIN_PASSPHRASE} 個字`}
            aria-describedby="passphrase-hint"
            onChange={(event) => set({ passphrase: event.target.value })}
          />
        </label>
        <label className="field">
          再輸入一次備份密碼
          <input type="password" autoComplete="new-password" value={form.again} aria-invalid={mismatch} onChange={(event) => set({ again: event.target.value })} />
        </label>
        <p className="hint wide" id="passphrase-hint">
          {mismatch && form.again && <strong className="mismatch">兩次輸入的備份密碼不同。</strong>}
          備份密碼用來加密內容，換電腦還原時需要它，<strong>忘記就無法還原</strong>。更換後，舊的備份仍要用舊密碼。兩組密碼都以明文存在這台電腦的資料庫中。
        </p>
        <div className="row wide">
          <label className="check">
            <input type="checkbox" checked={form.auto} onChange={(event) => set({ auto: event.target.checked })} />
            每天自動備份
          </label>
          <label className="row">
            保留份數
            <input type="number" min={1} max={100} value={form.keep} onChange={(event) => set({ keep: event.target.value })} />
          </label>
        </div>
        <p className="hint wide">自動備份只在程式開啟、內容有變更時進行，一天最多一次。超過保留份數時，每次備份最多清掉 2 份最舊的。</p>
        <div className="row wide">
          <button className={changed ? "primary" : undefined} disabled={busy || !changed || !valid}>
            儲存
          </button>
          {info && (
            <>
              <button type="button" disabled={busy || changed} onClick={() => void run(async () => (await api.testWebdav(), "連線正常"))}>
                測試連線
              </button>
              <button type="button" className={changed ? undefined : "primary"} disabled={busy || changed} onClick={backup}>
                立即備份
              </button>
            </>
          )}
          <button type="button" disabled={busy} onClick={() => setDialog("restore")}>
            從備份還原…
          </button>
          {info && (
            <button type="button" className="danger quiet" disabled={busy} onClick={() => setDialog("clear")}>
              清除設定
            </button>
          )}
        </div>
      </form>
      {info && (
        <p className="hint" role="status">
          {info.last_at ? `上次備份：${formatTime(info.last_at)}` : "還沒有備份過。"}
        </p>
      )}
      {info?.last_error && <p className="notice error">最近一次備份失敗：{info.last_error}</p>}
      {dialog === "restore" && (
        <RestoreLibrary
          configured={!!info}
          run={run}
          busy={busy}
          onClose={() => setDialog(undefined)}
          onRestored={() => {
            setDialog(undefined);
            onRestored();
          }}
        />
      )}
      {dialog === "clear" && (
        <Confirm
          title="清除 WebDAV 設定？"
          action="清除"
          busy={busy}
          onClose={() => setDialog(undefined)}
          onConfirm={() =>
            void run(async () => {
              await api.clearWebdav();
              await load(true);
              setDialog(undefined);
              return "已清除 WebDAV 設定";
            })
          }
        >
          <p>會刪除這台電腦上的網址、帳號與兩組密碼，並停止自動備份。WebDAV 上的備份會留著，之後仍可用備份密碼還原。</p>
        </Confirm>
      )}
    </>
  );
}

/** 先選備份並確認內容，再整份取代。 */
function RestoreLibrary({ configured, run, busy, onClose, onRestored }: { configured: boolean; onClose: () => void; onRestored: () => void } & Actions) {
  const [local, setLocal] = useState(!configured);
  const [backups, setBackups] = useState<LibraryBackup[]>();
  const [backup, setBackup] = useState("");
  const [passphrase, setPassphrase] = useState<string>();
  const [preview, setPreview] = useState<LibraryPreview>();
  const [error, setError] = useState("");

  useEffect(() => {
    let current = true;
    setBackups(undefined);
    setBackup("");
    setPreview(undefined);
    setPassphrase(undefined);
    setError("");
    api.libraryBackups(local).then(
      (list) => {
        if (!current) return;
        setBackups(list);
        setBackup(list[0]?.id ?? "");
      },
      (error) => current && setError(String(error)),
    );
    return () => void (current = false);
  }, [local]);
  // 關閉時釋放記憶體中解開的內容。
  useEffect(() => () => void api.closeLibraryBackup(), []);

  const open = () =>
    void run(async () => {
      const found = await api.openLibraryBackup(local, backup, passphrase || null);
      if (found) setPreview(found);
      else {
        setPassphrase("");
        throw passphrase === undefined ? "已儲存的備份密碼解不開這份備份，請輸入當時的密碼；若確定密碼正確，代表檔案已損壞" : "備份密碼不正確，或檔案已損壞";
      }
    });
  const restore = () =>
    void run(async () => {
      await api.restoreLibrary(preview!.id);
      onRestored();
      return "已還原。各頁的「待套用」要按「預覽並套用」才會寫入 Agent";
    });
  const missing = preview?.projects.filter((project) => !project.exists) ?? [];

  return (
    <Modal
      title="從備份還原"
      wide
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          {preview ? (
            <>
              <button disabled={busy} onClick={() => setPreview(undefined)}>
                上一步
              </button>
              <button className="danger" disabled={busy} onClick={restore}>
                取代目前的庫
              </button>
            </>
          ) : (
            <button className="primary" disabled={busy || !backup || passphrase === ""} onClick={open}>
              查看內容
            </button>
          )}
        </>
      }
    >
      {preview ? (
        <>
          <p>
            {formatTime(preview.created_at)} 的備份，由 {preview.app} 版建立。
          </p>
          <dl className="contents">
            <Names label="Skill" names={preview.skills} />
            <Names label="MCP" names={preview.mcps} />
            <Names label="Preset" names={preview.presets} />
            <Names label="專案" names={preview.projects.map((project) => project.name)} />
          </dl>
          <p className="notice warning">
            目前的 Skill 庫、MCP 庫、Preset、自訂 Agent、專案清單與勾選會整份換成上面的內容，備份之後新增的會消失。取代前會先在這台電腦留一個還原點。
          </p>
          <p className="hint">不會直接改動 Agent 的檔案，差異會列為「待套用」。例外是以連結放入的 Skill，會立即變成備份中的版本。</p>
          {missing.length > 0 && (
            <p className="notice">這台電腦找不到以下專案的資料夾，還原後請移除，再加入正確的位置：{missing.map((project) => project.path).join("、")}</p>
          )}
        </>
      ) : (
        <>
          <div className="row" role="radiogroup" aria-label="備份的來源">
            <label className="check">
              <input type="radio" name="source" disabled={busy || !configured} checked={!local} onChange={() => setLocal(false)} />
              WebDAV
            </label>
            <label className="check">
              <input type="radio" name="source" disabled={busy} checked={local} onChange={() => setLocal(true)} />
              這台電腦的還原點
            </label>
          </div>
          {!configured && <p className="hint">要從 WebDAV 還原，請先在設定中填入網址、帳號與當時的備份密碼。</p>}
          {error && <p className="notice error">{error}</p>}
          {!backups && !error && <p className="empty">讀取中…</p>}
          {backups?.length === 0 && <p className="empty">{local ? "還沒有還原點。每次從備份還原前會自動建立，最多保留 3 個。" : "WebDAV 上還沒有備份。"}</p>}
          {backups && backups.length > 0 && (
            <label className="backup-choice">
              備份時間
              <select
                value={backup}
                disabled={busy}
                onChange={(event) => {
                  setBackup(event.target.value);
                  setPassphrase(undefined);
                }}
              >
                {backups.map((item) => (
                  <option key={item.id} value={item.id}>
                    {formatTime(item.created_at)}
                    {item.size !== null && `（${formatSize(item.size)}）`}
                  </option>
                ))}
              </select>
            </label>
          )}
          {passphrase !== undefined && (
            <label className="field">
              這份備份的密碼
              <input type="password" autoComplete="off" autoFocus value={passphrase} onChange={(event) => setPassphrase(event.target.value)} />
            </label>
          )}
        </>
      )}
    </Modal>
  );
}

const Names = ({ label, names }: { label: string; names: string[] }) => (
  <>
    <dt>
      {label} <small>{names.length}</small>
    </dt>
    <dd>{names.length > 0 ? names.join("、") : "沒有"}</dd>
  </>
);
