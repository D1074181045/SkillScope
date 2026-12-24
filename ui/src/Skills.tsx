import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { api, type GlobalItem, type ImportOutcome, type Skill, type SkillFile } from "./api";
import { Detected } from "./GlobalImport";
import { RepoImport } from "./RepoImport";
import { type Actions, Confirm, formatDate, formatSize, Modal, UsedBy, useFileDrop } from "./ui";

const count = (list: ImportOutcome[], status: ImportOutcome["status"]) =>
  list.filter((item) => item.status === status).length;

export function Skills({ skills, found, run, busy }: { skills: Skill[]; found: GlobalItem[] } & Actions) {
  const [selectedId, setSelectedId] = useState<number>();
  const [query, setQuery] = useState("");
  const [deleting, setDeleting] = useState(false);
  const [fromUrl, setFromUrl] = useState(false);
  const [overwrite, setOverwrite] = useState<{ paths: string[]; names: string[] }>();
  const selected = skills.find((skill) => skill.id === selectedId) ?? skills[0];

  const importPaths = (paths: string[], replace: boolean) =>
    run(async () => {
      const outcomes: ImportOutcome[] = [];
      const existing: { paths: string[]; names: string[] } = { paths: [], names: [] };
      for (const path of paths) {
        const result = await api.importSkills(path, replace);
        outcomes.push(...result);
        const names = result.filter((item) => item.status === "exists").map((item) => item.name);
        if (names.length > 0) {
          existing.paths.push(path);
          existing.names.push(...names);
        }
      }
      setOverwrite(existing.names.length > 0 ? existing : undefined);
      const failed = outcomes.filter((item) => item.status === "failed");
      const summary = `新增 ${count(outcomes, "added")}、更新 ${count(outcomes, "updated")}、未變更 ${count(outcomes, "unchanged")}`;
      if (failed.length > 0) {
        const reasons = failed.map((item) => `${item.name}：${item.message}`).join("\n");
        throw `${summary}、失敗 ${failed.length}\n${reasons}`;
      }
      return summary;
    });

  const over = useFileDrop((paths) => void importPaths(paths, false));

  const pick = async (directory: boolean) => {
    const paths = await open({
      directory,
      multiple: true,
      filters: directory ? undefined : [{ name: "Skill", extensions: ["zip", "skill", "md"] }],
    });
    if (paths) await importPaths(paths, false);
  };

  const visible = skills.filter((skill) =>
    `${skill.name} ${skill.description}`.toLowerCase().includes(query.trim().toLowerCase()),
  );

  return (
    <div className={over ? "page drop" : "page"}>
      <section className="list">
        <header>
          <h2>Skill 庫</h2>
          <div className="row">
            <button className="primary" disabled={busy} onClick={() => void pick(true)}>
              上傳資料夾
            </button>
            <button disabled={busy} onClick={() => void pick(false)}>
              上傳檔案
            </button>
            <button disabled={busy} onClick={() => setFromUrl(true)}>
              從網址加入
            </button>
          </div>
          <input type="search" aria-label="搜尋 Skill" placeholder="搜尋" value={query} onChange={(event) => setQuery(event.target.value)} />
        </header>
        <Detected found={found} kind="skill" run={run} busy={busy} />
        <ul>
          {visible.map((skill) => (
            <li key={skill.id}>
              <button aria-current={skill === selected || undefined} onClick={() => setSelectedId(skill.id)}>
                <strong>{skill.name}</strong>
                <small>{skill.description}</small>
              </button>
            </li>
          ))}
        </ul>
        {skills.length === 0 && (
          <p className="empty">把含有 SKILL.md 的資料夾、.zip 或 SKILL.md 拖進視窗即可上傳，也可以從 GitHub 網址挑選。</p>
        )}
      </section>
      <section className="detail">
        {selected && (
          <>
            <header>
              <div>
                <h2>{selected.name}</h2>
                <p>{selected.description}</p>
                <small>
                  更新於 {formatDate(selected.updated_at)} · {selected.used_by.length > 0 ? `使用於 ${selected.used_by.join("、")}` : "尚未使用"}
                </small>
              </div>
              <button className="danger" onClick={() => setDeleting(true)}>
                刪除
              </button>
            </header>
            <Files key={selected.content_hash} id={selected.id} />
          </>
        )}
      </section>
      {deleting && selected && (
        <Confirm
          title={`刪除「${selected.name}」？`}
          action="刪除"
          busy={busy}
          onClose={() => setDeleting(false)}
          onConfirm={() => void run(() => api.deleteSkill(selected.id)).then(() => setDeleting(false))}
        >
          <UsedBy projects={selected.used_by} />
        </Confirm>
      )}
      {fromUrl && <RepoImport run={run} busy={busy} onClose={() => setFromUrl(false)} />}
      {overwrite && (
        <Modal
          title="已有同名的 Skill"
          onClose={() => setOverwrite(undefined)}
          footer={
            <>
              <button onClick={() => setOverwrite(undefined)}>保留原本的</button>
              <button className="primary" disabled={busy} onClick={() => void importPaths(overwrite.paths, true)}>
                覆蓋
              </button>
            </>
          }
        >
          <p>{overwrite.names.join("、")} 的內容與庫中不同。覆蓋後無法還原舊版本。</p>
        </Modal>
      )}
    </div>
  );
}

function Files({ id }: { id: number }) {
  const [files, setFiles] = useState<SkillFile[]>([]);
  const [path, setPath] = useState("SKILL.md");
  const [text, setText] = useState("");

  useEffect(() => {
    api.skillFiles(id).then(setFiles, () => setFiles([]));
  }, [id]);
  useEffect(() => {
    let current = true;
    const show = (value: unknown) => current && setText(String(value));
    api.readSkillFile(id, path).then(show, show);
    return () => void (current = false);
  }, [id, path]);

  return (
    <div className="files">
      <ul>
        {files.map((file) => (
          <li key={file.path}>
            <button aria-current={file.path === path || undefined} onClick={() => setPath(file.path)}>
              <span>{file.path}</span>
              <small>{formatSize(file.size)}</small>
            </button>
          </li>
        ))}
      </ul>
      <pre tabIndex={0}>{text}</pre>
    </div>
  );
}
