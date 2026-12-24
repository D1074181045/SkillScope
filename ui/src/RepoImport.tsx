import { useEffect, useState } from "react";
import { api, type RepoScan, type RepoSkill } from "./api";
import { type Actions, Modal } from "./ui";

const STATUS_LABEL = { new: "", same: "庫中已有", differs: "會覆蓋庫中版本", invalid: "無法使用" };

const selectable = (skill: RepoSkill) => skill.status === "new" || skill.status === "differs";

const nameKey = (skill: RepoSkill) => skill.name.toLowerCase();

/** 貼上儲存庫網址，列出其中的 Skill，再選擇要加入哪些。 */
export function RepoImport({ run, busy, onClose }: { onClose: () => void } & Actions) {
  const [url, setUrl] = useState("");
  const [scan, setScan] = useState<RepoScan>();
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [query, setQuery] = useState("");

  useEffect(() => () => void api.closeRepo(), []);

  const search = () =>
    run(async () => {
      setScan(undefined);
      setSelected(new Set());
      setQuery("");
      setScan(await api.scanRepo(url));
    });

  const visible = (scan?.skills ?? []).filter((skill) =>
    `${skill.name} ${skill.description} ${skill.path}`.toLowerCase().includes(query.trim().toLowerCase()),
  );

  /** 同名的 Skill 在庫中只能有一個：選了其中一個就取消另一個，全選時取第一個。 */
  const choose = (skills: RepoSkill[], on: boolean) => {
    const next = new Set(selected);
    const names = new Set<string>();
    for (const skill of skills) {
      if (!on) {
        next.delete(skill.path);
        continue;
      }
      if (names.has(nameKey(skill))) continue;
      names.add(nameKey(skill));
      for (const other of scan?.skills ?? []) {
        if (nameKey(other) === nameKey(skill)) next.delete(other.path);
      }
      next.add(skill.path);
    }
    setSelected(next);
  };
  const candidates = visible.filter(selectable);
  const chosen = new Set(scan?.skills.filter((skill) => selected.has(skill.path)).map(nameKey));
  const allSelected = candidates.length > 0 && candidates.every((skill) => chosen.has(nameKey(skill)));

  const add = () =>
    scan &&
    run(async () => {
      const outcomes = await api.importRepo(scan.id, [...selected]);
      onClose();
      const failed = outcomes.filter((item) => item.status === "failed");
      const summary = `已加入 ${outcomes.length - failed.length} 個 Skill`;
      if (failed.length === 0) return summary;
      throw `${summary}，失敗 ${failed.length} 個\n${failed.map((item) => `${item.name}：${item.message}`).join("\n")}`;
    });

  return (
    <Modal
      title="從網址加入 Skill"
      wide
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          <button className="primary" disabled={busy || selected.size === 0} onClick={() => void add()}>
            {selected.size > 0 ? `加入 ${selected.size} 個` : "加入"}
          </button>
        </>
      }
    >
      <form
        className="repo-url"
        onSubmit={(event) => {
          event.preventDefault();
          void search();
        }}
      >
        <input
          autoFocus
          aria-label="儲存庫網址"
          placeholder="https://github.com/owner/repo"
          spellCheck={false}
          value={url}
          onChange={(event) => setUrl(event.target.value)}
        />
        <button className={scan ? undefined : "primary"} disabled={busy || !url.trim()}>
          {busy && !scan ? "讀取中…" : "列出 Skill"}
        </button>
      </form>
      {!scan && <p className="hint">也可以貼上分支或子資料夾的網址。目前支援公開的儲存庫。</p>}
      {scan && (
        <>
          <div className="row spread">
            <label className="check">
              <input type="checkbox" disabled={candidates.length === 0} checked={allSelected} onChange={() => choose(candidates, !allSelected)} />
              全選
            </label>
            <input type="search" aria-label="搜尋儲存庫中的 Skill" placeholder={`搜尋 ${scan.skills.length} 個 Skill`} value={query} onChange={(event) => setQuery(event.target.value)} />
          </div>
          <ul className="repo-skills">
            {visible.map((skill) => (
              <li key={skill.path}>
                <label>
                  <input
                    type="checkbox"
                    disabled={!selectable(skill)}
                    checked={selected.has(skill.path)}
                    onChange={(event) => choose([skill], event.target.checked)}
                  />
                  <div>
                    <strong>{skill.name || "（根目錄）"}</strong>{" "}
                    <small className={`status ${skill.status}`}>{STATUS_LABEL[skill.status]}</small>
                    <small className="path">{skill.path || "/"}</small>
                    <p>{skill.message ?? skill.description}</p>
                  </div>
                </label>
              </li>
            ))}
          </ul>
        </>
      )}
    </Modal>
  );
}
