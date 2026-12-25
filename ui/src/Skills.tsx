import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { type Agent, api, type GlobalItem, type ImportOutcome, type Plan, type Preset, type Project, type Skill, type SkillFile } from "./api";
import { PresetDialog, SendDialog } from "./Batch";
import { Detected } from "./GlobalImport";
import { Icon, Tile } from "./icons";
import { RepoImport } from "./RepoImport";
import { Names, SelectionBar, useSelection } from "./selection";
import type { Change } from "./skillChange";
import { type Actions, Confirm, formatDate, formatSize, matches, Modal, UsedBy, useFileDrop } from "./ui";
import { AgentSwitches } from "./agentSwitches";
import { skillStates } from "./Workspace";

const count = (list: ImportOutcome[], status: ImportOutcome["status"]) =>
  list.filter((item) => item.status === status).length;

interface Props extends Actions {
  skills: Skill[];
  agents: Agent[];
  presets: Preset[];
  projects: Project[];
  global?: Project;
  /** 全域的比對結果。 */
  plan?: Plan | string;
  found: GlobalItem[];
  change: Change;
}

export function Skills({ skills, agents, presets, projects, global, plan, found, change, run, busy }: Props) {
  const [selectedId, setSelectedId] = useState<number>();
  const [query, setQuery] = useState("");
  const [deleting, setDeleting] = useState<Skill[]>();
  const [batch, setBatch] = useState<"send" | "preset">();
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

  const visible = skills.filter((skill) => matches(skill, query));
  const selection = useSelection(skills, visible);
  const groups = presets.filter((preset) => selected && preset.skills.includes(selected.id)).map((preset) => preset.name);

  return (
    <div className={over ? "page drop" : "page"}>
      <section className="list">
        <header>
          <h2>Skill 庫</h2>
          <button className="primary" disabled={busy} onClick={() => void pick(true)}>
            <Icon name="upload" />
            上傳資料夾
          </button>
          <div className="row">
            <button disabled={busy} onClick={() => void pick(false)}>
              <Icon name="file" />
              上傳檔案
            </button>
            <button disabled={busy} onClick={() => setFromUrl(true)}>
              <Icon name="link" />
              從網址加入
            </button>
          </div>
          <div className="search">
            <div className="with-icon">
              <Icon name="search" />
              <input type="search" aria-label="搜尋 Skill" placeholder="搜尋 Skill" value={query} onChange={(event) => setQuery(event.target.value)} />
            </div>
            {skills.length > 0 && (
              <button className="toggle" aria-pressed={selection.active} disabled={busy} onClick={selection.active ? selection.stop : selection.start}>
                選取
              </button>
            )}
          </div>
        </header>
        <Detected project={global} found={found} kind="skill" run={run} busy={busy} />
        <ul>
          {visible.map((skill) => {
            const label = (
              <>
                <Tile kind="skill" />
                <span className="label">
                  <strong>{skill.name}</strong>
                  <small>{skill.description}</small>
                </span>
              </>
            );
            return (
              <li key={skill.id}>
                {selection.active ? (
                  <label className="selectable">
                    <input
                      type="checkbox"
                      aria-label={skill.name}
                      checked={selection.has(skill)}
                      onChange={(event) => {
                        selection.pick(skill, event);
                        setSelectedId(skill.id);
                      }}
                    />
                    {label}
                  </label>
                ) : (
                  <button aria-current={skill === selected || undefined} onClick={() => setSelectedId(skill.id)}>
                    {label}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
        {skills.length === 0 && (
          <p className="empty">把含有 SKILL.md 的資料夾、.zip 或 SKILL.md 拖進視窗即可上傳，也可以從 GitHub 網址挑選。</p>
        )}
      </section>
      <section className="detail">
        {selected && (
          <>
            <header className="heading">
              <Tile kind="skill" large />
              <div className="label">
                <h2>{selected.name}</h2>
                <p title={selected.description}>{selected.description}</p>
              </div>
              <button className="danger quiet" onClick={() => setDeleting([selected])}>
                <Icon name="trash" />
                刪除
              </button>
            </header>
            <div className="meta">
              <span>
                <Icon name="calendar" />
                更新於 {formatDate(selected.updated_at)}
              </span>
              <span>
                <Icon name="folder" />
                {selected.used_by.length > 0 ? `使用於 ${selected.used_by.join("、")}` : "尚未使用"}
              </span>
              {groups.length > 0 && (
                <span>
                  <Icon name="bookmark" />
                  {groups.join("、")}
                </span>
              )}
              {global && (
                <span>
                  <Icon name="globe" />
                  全域
                  <AgentSwitches
                    states={skillStates(
                      agents.filter((agent) => agent.visible && agent.global_dir),
                      true,
                      global.skills.filter((choice) => choice.skill_id === selected.id).map((choice) => choice.agent),
                      typeof plan === "object" ? plan.items.filter((item) => item.kind === "skill" && item.name === selected.name) : [],
                    )}
                    label={selected.name}
                    busy={busy}
                    onChange={(agent, enabled) => void change({ project: global, skills: [selected], agents: [agent], enabled })}
                  />
                </span>
              )}
            </div>
            <Files key={selected.content_hash} id={selected.id} />
          </>
        )}
        {selection.active && (
          <SelectionBar selection={selection}>
            <button className="primary" disabled={busy || selection.skills.length === 0} onClick={() => setBatch("send")}>
              <Icon name="plus" />
              加入到…
            </button>
            <button disabled={busy || selection.skills.length === 0} onClick={() => setBatch("preset")}>
              <Icon name="bookmark" />
              加入 Preset
            </button>
            <button className="danger" disabled={busy || selection.skills.length === 0} onClick={() => setDeleting(selection.skills)}>
              <Icon name="trash" />
              刪除
            </button>
          </SelectionBar>
        )}
      </section>
      {deleting && (
        <Confirm
          title={deleting.length === 1 ? `刪除「${deleting[0]?.name}」？` : `從庫中刪除 ${deleting.length} 個 Skill？`}
          action="刪除"
          busy={busy}
          onClose={() => setDeleting(undefined)}
          onConfirm={() => void run(() => api.deleteSkills(deleting.map((skill) => skill.id))).then(() => setDeleting(undefined))}
        >
          <UsedBy projects={[...new Set(deleting.flatMap((skill) => skill.used_by))]} />
          {deleting.length > 1 && <Names skills={deleting} note={(skill) => (skill.used_by.length > 0 ? `使用於 ${skill.used_by.join("、")}` : "尚未使用")} />}
          <p>庫中的內容沒有備份，刪除後無法復原。</p>
        </Confirm>
      )}
      {batch === "send" && (
        <SendDialog
          skills={selection.skills}
          projects={projects}
          agents={agents}
          busy={busy}
          onClose={() => setBatch(undefined)}
          onAdd={(project, keys) => {
            setBatch(undefined);
            void change({ project, skills: selection.skills, agents: keys, enabled: true });
          }}
        />
      )}
      {batch === "preset" && <PresetDialog skills={selection.skills} presets={presets} run={run} busy={busy} onClose={() => setBatch(undefined)} />}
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
  const [content, setContent] = useState<{ text: string; error: boolean }>();

  useEffect(() => {
    api.skillFiles(id).then(setFiles, () => setFiles([]));
  }, [id]);
  useEffect(() => {
    let current = true;
    const show = (error: boolean) => (value: unknown) => current && setContent({ text: String(value), error });
    api.readSkillFile(id, path).then(show(false), show(true));
    return () => void (current = false);
  }, [id, path]);

  return (
    <div className="files card">
      <div>
        <div className="card-head">
          <Icon name="folder" />
          檔案
        </div>
        <ul>
          {files.map((file) => (
            <li key={file.path}>
              <button title={file.path} aria-current={file.path === path || undefined} onClick={() => setPath(file.path)}>
                <Icon name="file" />
                <span className="label">
                  <span>{file.path}</span>
                  <small>{formatSize(file.size)}</small>
                </span>
              </button>
            </li>
          ))}
        </ul>
      </div>
      <div>
        <div className="card-head">
          <Icon name="file" />
          <span>{path}</span>
        </div>
        {content?.error && <p className="empty">{content.text}</p>}
        {content && !content.error && <Code text={content.text} markdown={/\.md$/i.test(path)} />}
      </div>
    </div>
  );
}

/** 帶行號的檔案內容；Markdown 另外標示標題與 frontmatter 的欄位名稱。 */
function Code({ text, markdown }: { text: string; markdown: boolean }) {
  const lines = useMemo(() => {
    const list = text.replace(/\r?\n$/, "").split(/\r?\n/);
    const front = markdown && list[0] === "---" ? list.indexOf("---", 1) : -1;
    let fenced = false;
    // 每行保留換行字元，複製出來的內容才會與原檔相同。
    return list.map((line, index) => {
      const key = index < front ? /^[\w-]+:/.exec(line)?.[0] : undefined;
      if (key) {
        return (
          <span key={index}>
            <b>{key}</b>
            {`${line.slice(key.length)}\n`}
          </span>
        );
      }
      if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
      const heading = markdown && !fenced && index > front && /^#{1,6}\s/.test(line);
      return (
        <span key={index} className={heading ? "heading-line" : undefined}>
          {`${line}\n`}
        </span>
      );
    });
  }, [text, markdown]);
  return (
    <pre className="code" tabIndex={0}>
      {lines}
    </pre>
  );
}
