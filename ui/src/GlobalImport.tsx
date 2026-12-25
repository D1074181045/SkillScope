import { useEffect, useState } from "react";
import { api, type GlobalItem, type Project } from "./api";
import { type Actions, Modal } from "./ui";

const KINDS = [
  { id: "skill", label: "Skill" },
  { id: "mcp", label: "MCP" },
] as const;

type Kind = GlobalItem["kind"];

const nameKey = (item: GlobalItem) => `${item.kind}:${item.name.toLowerCase()}`;

/** 只複製又已在庫中的項目，選了也沒有作用。 */
const selectable = (item: GlobalItem) => item.status !== "invalid" && (item.takeover || item.status !== "same");

function note(item: GlobalItem) {
  if (item.status === "invalid") return "無法匯入";
  const parts = [];
  if (item.status === "differs") parts.push("會覆蓋庫中版本");
  if (item.status === "same") parts.push("庫中已有");
  if (!item.takeover) parts.push("只複製，原位置不動");
  return parts.join("，");
}

/** 偵測全域或專案中尚未管理的項目；切回視窗時重查，才能發現剛安裝的。失敗原因會在匯入視窗中顯示。 */
export function useUnmanaged(projectId: number | undefined, data: unknown) {
  const [found, setFound] = useState<{ id?: number; items: GlobalItem[] }>({ items: [] });
  useEffect(() => {
    if (projectId === undefined) return;
    let current = true;
    const detect = () => void api.scanUnmanaged(projectId).then((items) => current && setFound({ id: projectId, items }), () => {});
    detect();
    window.addEventListener("focus", detect);
    return () => {
      current = false;
      window.removeEventListener("focus", detect);
    };
  }, [projectId, data]);
  return found.id === projectId ? found.items : [];
}

/** 列出全域或專案中現有的項目，選擇要匯入庫中並接手管理的；`kind` 限定只列一種。 */
export function GlobalImport({ project, kind, run, busy, onClose }: { project: Project; kind?: Kind; onClose: () => void } & Actions) {
  const [items, setItems] = useState<GlobalItem[]>();
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [error, setError] = useState("");
  const [query, setQuery] = useState("");

  useEffect(() => {
    api.scanUnmanaged(project.id).then(
      (items) => setItems(items.filter((item) => !kind || item.kind === kind)),
      (error) => setError(String(error)),
    );
  }, [project.id, kind]);

  const visible = (items ?? []).filter((item) =>
    `${item.name} ${item.description} ${item.location}`.toLowerCase().includes(query.trim().toLowerCase()),
  );
  const candidates = visible.filter(selectable);

  /** 同名但內容不同的只能選一個版本；全選時以第一個為準。 */
  const choose = (list: GlobalItem[], on: boolean) => {
    const next = new Set(selected);
    const versions = new Map<string, string>();
    for (const item of list) {
      if (!on) {
        next.delete(item.key);
        continue;
      }
      const version = versions.get(nameKey(item)) ?? item.content;
      if (version !== item.content) continue;
      versions.set(nameKey(item), version);
      for (const other of items ?? []) {
        if (nameKey(other) === nameKey(item) && other.content !== item.content) next.delete(other.key);
      }
      next.add(item.key);
    }
    setSelected(next);
  };
  const chosen = new Set((items ?? []).filter((item) => selected.has(item.key)).map(nameKey));
  const allSelected = candidates.length > 0 && candidates.every((item) => chosen.has(nameKey(item)));

  const collect = () =>
    run(async () => {
      const outcomes = await api.collect(project.id, [...selected]);
      onClose();
      const failed = outcomes.filter((item) => item.status === "failed");
      const summary = `已匯入 ${outcomes.length - failed.length} 項`;
      if (failed.length === 0) return summary;
      throw `${summary}，失敗 ${failed.length} 項\n${failed.map((item) => `${item.name}：${item.message}`).join("\n")}`;
    });

  return (
    <Modal
      title={project.global ? "匯入本機的全域項目" : `匯入「${project.name}」中的項目`}
      wide
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          <button className="primary" disabled={busy || selected.size === 0} onClick={() => void collect()}>
            {selected.size > 0 ? `匯入 ${selected.size} 項` : "匯入"}
          </button>
        </>
      }
    >
      <p className="hint">選取的項目會加入庫中，並在原本的 Agent 開啟，之後由 SkillScope 管理。匯入不會改動原本的檔案，沒選的項目也不會動到。</p>
      {error && <p className="notice error">{error}</p>}
      {items?.length === 0 && <p className="empty">沒有尚未管理的項目。</p>}
      {items && items.length > 0 && (
        <div className="row spread">
          <label className="check">
            <input type="checkbox" disabled={candidates.length === 0} checked={allSelected} onChange={() => choose(candidates, !allSelected)} />
            全選
          </label>
          <input type="search" aria-label="搜尋項目" placeholder={`搜尋 ${items.length} 個項目`} value={query} onChange={(event) => setQuery(event.target.value)} />
        </div>
      )}
      {KINDS.map(({ id, label }) => {
        const list = visible.filter((item) => item.kind === id);
        if (list.length === 0) return null;
        return (
          <section key={id} aria-label={label}>
            <h3>{label}</h3>
            <ul className="pick-list">
              {list.map((item) => (
                <li key={item.key}>
                  <label>
                    <input type="checkbox" disabled={!selectable(item)} checked={selected.has(item.key)} onChange={(event) => choose([item], event.target.checked)} />
                    <div>
                      <strong>{item.name}</strong> <small className={`status ${item.status}`}>{note(item)}</small>
                      <small className="path">{project.global ? `~/${item.location}` : item.location}</small>
                      {item.description && <p className={item.kind === "mcp" ? "full" : undefined}>{item.description}</p>}
                      {item.message && <p className="status">{item.message}</p>}
                    </div>
                  </label>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </Modal>
  );
}

const DISMISSED = "dismissed-global-items";

function readDismissed(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(DISMISSED) ?? "[]");
    return Array.isArray(value) ? value : [];
  } catch {
    return [];
  }
}

/** 有庫中還沒有的項目時提示匯入。關閉後不再提示同一批，直到出現新的項目。 */
export function Detected({ project, found, kind, run, busy }: { project?: Project; found: GlobalItem[]; kind?: Kind } & Actions) {
  const [opened, setOpened] = useState(false);
  const [dismissed, setDismissed] = useState(readDismissed);
  const fresh = found.filter((item) => item.status === "new" && (!kind || item.kind === kind));
  // 全域沿用舊版的寫法，已經選過「不再提示」的才不會再出現。
  const names = new Set(fresh.map((item) => (project && !project.global ? `${project.id}/` : "") + nameKey(item)));
  const counts = KINDS.map(({ id, label }) => {
    const total = new Set(fresh.filter((item) => item.kind === id).map(nameKey)).size;
    return total > 0 ? `${total} 個 ${label}` : "";
  }).filter(Boolean);

  const dismiss = () => {
    const next = [...new Set([...readDismissed(), ...names])];
    localStorage.setItem(DISMISSED, JSON.stringify(next));
    setDismissed(next);
  };

  return (
    <>
      {[...names].some((name) => !dismissed.includes(name)) && (
        <div className="detected" role="status">
          <p>
            {project?.global === false ? "這個專案" : "本機"}已有 {counts.join("、")} 尚未加入。
          </p>
          <div className="row">
            <button className="primary" disabled={busy} onClick={() => setOpened(true)}>
              選擇匯入
            </button>
            <button onClick={dismiss}>不再提示</button>
          </div>
        </div>
      )}
      {opened && project && <GlobalImport project={project} kind={kind} run={run} busy={busy} onClose={() => setOpened(false)} />}
    </>
  );
}
