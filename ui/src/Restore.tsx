import { useEffect, useState } from "react";
import { api, type BackupDetail, type BackupInfo, type BackupItem, type Project, toolLabel } from "./api";
import { type Actions, Modal } from "./ui";

const STATUS = { missing: "目前沒有，會加回", differs: "會取代目前的內容", same: "與目前相同", invalid: "無法還原" };

const selectable = (item: BackupItem) => item.status === "missing" || item.status === "differs";

const formatTime = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString("zh-TW", { dateStyle: "short", timeStyle: "medium" });

function summary({ skills, configs }: BackupInfo) {
  const parts = [];
  if (skills.length > 0) {
    const names = skills.slice(0, 2).join("、");
    parts.push(skills.length > 2 ? `${names} 等 ${skills.length} 個 Skill` : names);
  }
  if (configs.length > 0) parts.push(`${configs.length} 個 MCP 設定檔`);
  return parts.join("；");
}

/** 選一次備份，列出其中每個項目與目前的差異，再還原勾選的部分。 */
export function Restore({ project, run, busy, onClose }: { project: Project; onClose: () => void } & Actions) {
  const [backups, setBackups] = useState<BackupInfo[]>();
  const [backup, setBackup] = useState("");
  const [detail, setDetail] = useState<BackupDetail>();
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [allow, setAllow] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    api.backups(project.id).then(
      (list) => {
        setBackups(list);
        setBackup(list[0]?.id ?? "");
      },
      (error) => setError(String(error)),
    );
  }, [project.id]);

  useEffect(() => {
    if (!backup) return;
    let current = true;
    setDetail(undefined);
    setSelected(new Set());
    setAllow(false);
    setError("");
    api.backupItems(project.id, backup).then(
      (detail) => current && setDetail(detail),
      (error) => current && setError(String(error)),
    );
    return () => void (current = false);
  }, [project.id, backup]);

  const items = detail?.items ?? [];
  const candidates = items.filter(selectable);
  const chosen = items.filter((item) => selected.has(item.key));
  const allSelected = candidates.length > 0 && candidates.every((item) => selected.has(item.key));
  const secrets = chosen.filter((item) => item.secret);
  const tracked = [...new Set(secrets.map((item) => item.target))].filter((file) => detail?.tracked_secrets.includes(file));
  const needsConsent = tracked.length > 0 || (secrets.length > 0 && !!detail?.git_unknown);

  const toggle = (item: BackupItem) => {
    const next = new Set(selected);
    if (!next.delete(item.key)) next.add(item.key);
    setSelected(next);
  };

  const slot = (item: BackupItem) => {
    if (item.kind === "mcp") return `MCP · ${toolLabel(item.slot)}`;
    if (item.slot !== "agents") return `Skill · ${toolLabel(item.slot)}`;
    return `Skill · ${project.global ? "Codex + Vibe" : ".agents 共用"}`;
  };

  const restore = () =>
    run(async () => {
      const report = await api.restore(project.id, backup, [...selected], allow);
      onClose();
      const done = `已還原 ${report.changed} 項${report.skipped > 0 ? `，略過 ${report.skipped} 項` : ""}`;
      if (report.errors.length === 0) return done;
      throw `${done}，失敗 ${report.errors.length} 處\n${report.errors.map((error) => `${error.target}：${error.message}`).join("\n")}`;
    });

  return (
    <Modal
      title={`還原「${project.name}」的備份`}
      wide
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          <button className="primary" disabled={busy || chosen.length === 0 || (needsConsent && !allow)} onClick={() => void restore()}>
            {chosen.length > 0 ? `還原 ${chosen.length} 項` : "還原"}
          </button>
        </>
      }
    >
      {error && <p className="notice error">{error}</p>}
      {backups?.length === 0 && <p className="empty">還沒有備份。套用時若移除或覆蓋了內容，就會產生備份。</p>}
      {backups && backups.length > 0 && (
        <>
          <p className="hint">
            還原前會先備份目前的內容。還原不會改變勾選；若和勾選的內容不同，之後套用前會先提醒，不會直接蓋掉。
          </p>
          <label className="backup-choice">
            備份時間
            <select value={backup} disabled={busy} onChange={(event) => setBackup(event.target.value)}>
              {backups.map((item) => (
                <option key={item.id} value={item.id}>
                  {formatTime(item.created_at)}（{summary(item)}）
                </option>
              ))}
            </select>
          </label>
        </>
      )}
      {detail && (
        <>
          <label className="check">
            <input
              type="checkbox"
              disabled={candidates.length === 0}
              checked={allSelected}
              onChange={() => setSelected(new Set(allSelected ? [] : candidates.map((item) => item.key)))}
            />
            全選
          </label>
          <ul className="pick-list">
            {items.map((item) => (
              <li key={item.key}>
                <label>
                  <input type="checkbox" disabled={!selectable(item)} checked={selected.has(item.key)} onChange={() => toggle(item)} />
                  <div>
                    <strong>{item.name}</strong> <small>{slot(item)}</small>{" "}
                    <small className={`status ${item.status}`}>{STATUS[item.status]}</small>
                    <small className="path">{project.global ? `~/${item.target}` : item.target}</small>
                    {item.message && <p className="status">{item.message}</p>}
                  </div>
                </label>
              </li>
            ))}
          </ul>
        </>
      )}
      {project.global && chosen.some((item) => item.kind === "mcp" && item.slot === "claude") && (
        <p className="notice warning">~/.claude.json 也存有 Claude Code 自己的狀態，執行中會一直改寫。建議先關閉 Claude Code 再還原。</p>
      )}
      {!project.global && secrets.length > 0 && !needsConsent && (
        <p className="notice warning">選取的 MCP 可能含有金鑰，會以明文寫入設定檔。還原不會更新「不納入 Git」的清單，提交前請先檢查。</p>
      )}
      {needsConsent && (
        <div className="notice warning">
          <p>
            {tracked.length > 0
              ? `${tracked.join("、")} 已被 Git 追蹤，而選取的 MCP 可能含有金鑰，提交時會一併送出。`
              : "無法執行 git 來確認設定檔是否已被追蹤。選取的 MCP 可能含有金鑰，若檔案已被追蹤，提交時會一併送出。"}
          </p>
          <label className="check">
            <input type="checkbox" checked={allow} onChange={(event) => setAllow(event.target.checked)} />
            我了解，仍要還原
          </label>
        </div>
      )}
    </Modal>
  );
}
