import { useEffect, useState } from "react";
import { type Agent, api, type McpFormat } from "./api";
import { AgentMark, Icon } from "./icons";
import { TraySettings } from "./tray";
import { type Actions, Confirm, Modal } from "./ui";
import { UpdateSettings, type Updater } from "./update";
import { Webdav } from "./Webdav";

export function Settings({ agents, update, run, busy, onRestored }: { agents: Agent[]; update: Updater; onRestored: () => void } & Actions) {
  const [editing, setEditing] = useState<Agent | "new">();
  const [deleting, setDeleting] = useState<Agent>();
  const [link, setLink] = useState<boolean>();
  const [count, setCount] = useState("");
  const [saved, setSaved] = useState("");
  const [error, setError] = useState<string>();
  useEffect(() => {
    Promise.all([api.linkSkills(), api.backupsKept()]).then(
      ([link, kept]) => {
        setLink(link);
        setCount(String(kept));
        setSaved(String(kept));
      },
      (error) => setError(String(error)),
    );
  }, []);
  const value = Number(count);
  const valid = Number.isInteger(value) && value >= 1 && value <= 100;
  const choose = (next: boolean) =>
    void run(async () => {
      await api.setLinkSkills(next);
      setLink(next);
    });

  return (
    <section className="detail">
      <header className="heading">
        <h2 className="label">設定</h2>
      </header>
      {error && <p className="notice error">{error}</p>}
      <div className="workspace">
        <div className="row spread">
          <div>
            <h3>Agent</h3>
            <p className="hint">勾選的會出現在側邊欄與各頁的開關中。取消勾選只是不顯示，不會移除已加入的內容。</p>
          </div>
          <button disabled={busy} onClick={() => setEditing("new")}>
            <Icon name="plus" />
            新增 Agent
          </button>
        </div>
        <ul className="cards agents">
          {agents.map((agent) => (
            <li key={agent.key} className="card skill-card">
              <div className="top">
                <AgentMark id={agent.key} name={agent.name} />
                <label className="check">
                  <strong>{agent.name}</strong>
                  <input
                    type="checkbox"
                    aria-label={`顯示 ${agent.name}`}
                    disabled={busy}
                    checked={agent.visible}
                    onChange={(event) => void run(() => api.showAgent(agent.key, event.target.checked))}
                  />
                </label>
              </div>
              <dl>
                <dt>全域 Skill</dt>
                <dd className="path">{home(agent.global_dir)}</dd>
                <dt>專案 Skill</dt>
                <dd className="path">{agent.project_dir ?? "不使用"}</dd>
                <dt>全域 MCP</dt>
                <dd className="path">{home(agent.global_mcp?.path)}</dd>
                <dt>專案 MCP</dt>
                <dd className="path">{agent.project_mcp?.path ?? "不使用"}</dd>
              </dl>
              <div className="row spread">
                <span className="row">
                  <small>{agent.custom ? "自訂" : agent.detected ? "已偵測到" : "未偵測到"}</small>
                  {agent.overridden && <span className="tag">已改資料夾</span>}
                </span>
                <span className="row">
                  {agent.custom && (
                    <button className="quiet square" aria-label={`刪除 ${agent.name}`} title="刪除" disabled={busy} onClick={() => setDeleting(agent)}>
                      <Icon name="trash" />
                    </button>
                  )}
                  <button className="quiet square" aria-label={`編輯 ${agent.name}`} title="編輯位置" disabled={busy} onClick={() => setEditing(agent)}>
                    <Icon name="pencil" />
                  </button>
                </span>
              </div>
            </li>
          ))}
        </ul>

        <h3>Skill 放置方式</h3>
        <div className="modes" role="radiogroup" aria-label="Skill 放置方式">
          <label>
            <input type="radio" name="mode" disabled={busy || link === undefined} checked={link === false} onChange={() => choose(false)} />
            <span>
              <strong>複製</strong>
              <small>每個位置各有一份，可以提交到 Git。庫中更新後，要到各頁套用才會換成新版。</small>
            </span>
          </label>
          <label>
            <input type="radio" name="mode" disabled={busy || link === undefined} checked={link === true} onChange={() => choose(true)} />
            <span>
              <strong>連結</strong>
              <small>連到 Skill 庫，更新後立即生效；在專案中修改，等於直接修改庫中的內容。只在這台電腦有效，不適合提交到 Git。</small>
            </span>
          </label>
        </div>
        <p className="hint">只影響之後加入的 Skill，已加入的維持原樣。Antigravity 讀不到連結，以及共用的 .agents/skills，一律使用複製。</p>

        <TraySettings run={run} busy={busy} />

        <h3>本機備份</h3>
        <form
          className="row"
          onSubmit={(event) => {
            event.preventDefault();
            void run(async () => {
              await api.setBackupsKept(value);
              setSaved(count);
              return "已儲存設定";
            });
          }}
        >
          <label className="row">
            每個專案保留的備份次數
            <input type="number" min={1} max={100} value={count} aria-describedby="backups-hint" onChange={(event) => setCount(event.target.value)} />
          </label>
          <button disabled={busy || !valid || count === saved}>儲存</button>
        </form>
        <p className="hint" id="backups-hint">
          可填 1 到 100，「全域」也算一個專案。移除或覆蓋內容時會產生一次備份。調低後不會立刻刪除，之後每次產生備份時最多清掉 2 份最舊的，刪除後無法復原。
        </p>

        <Webdav run={run} busy={busy} onRestored={onRestored} />

        <UpdateSettings update={update} run={run} busy={busy} />
      </div>
      {editing && <AgentDialog agent={editing === "new" ? undefined : editing} run={run} busy={busy} onClose={() => setEditing(undefined)} />}
      {deleting && (
        <Confirm title={`刪除「${deleting.name}」？`} action="刪除" busy={busy} onClose={() => setDeleting(undefined)} onConfirm={() => void run(() => api.deleteAgent(deleting.key)).then(() => setDeleting(undefined))}>
          <p>只刪除這個 Agent 的設定，不會動到它的資料夾。仍有 Skill 或 MCP 使用時無法刪除。</p>
        </Confirm>
      )}
    </section>
  );
}

const home = (path?: string | null) => (path ? `~/${path}` : "不使用");

/** 自訂 Agent 可以沿用的 MCP 格式；副檔名必須相同。 */
const FORMATS: { id: McpFormat; label: string; file: string }[] = [
  { id: "claude", label: "Claude Code", file: "mcp.json" },
  { id: "codex", label: "Codex", file: "config.toml" },
  { id: "antigravity", label: "Antigravity", file: "mcp.json" },
  { id: "vibe", label: "Vibe", file: "config.toml" },
  { id: "copilot", label: "GitHub Copilot", file: "mcp.json" },
  { id: "gemini", label: "Gemini CLI", file: "settings.json" },
  { id: "omp", label: "OMP", file: "mcp.json" },
];

function AgentDialog({ agent, run, busy, onClose }: { agent?: Agent; onClose: () => void } & Actions) {
  const builtin = agent && !agent.custom;
  const [name, setName] = useState(agent?.name ?? "");
  const [global, setGlobal] = useState(agent?.global_dir ? `~/${agent.global_dir}` : "");
  const [project, setProject] = useState(agent?.project_dir ?? "");
  const [format, setFormat] = useState<McpFormat | "">((agent?.global_mcp ?? agent?.project_mcp)?.format ?? "");
  const [globalMcp, setGlobalMcp] = useState(agent?.global_mcp ? `~/${agent.global_mcp.path}` : "");
  const [projectMcp, setProjectMcp] = useState(agent?.project_mcp?.path ?? "");
  const file = FORMATS.find((item) => item.id === format)?.file;
  const mcp = format ? { mcp_format: format, global_mcp: globalMcp, project_mcp: projectMcp } : { mcp_format: null, global_mcp: "", project_mcp: "" };
  const empty = [global, project, mcp.global_mcp, mcp.project_mcp].every((path) => !path.trim());
  // 選了格式卻沒有填位置，等於沒有設定，不要默默存成「不管理」。
  const incomplete = !!format && !globalMcp.trim() && !projectMcp.trim();
  const save = () =>
    void run(async () => {
      await api.saveAgent(agent?.key ?? null, { name, global_dir: global, project_dir: project, ...mcp });
      onClose();
      return "已儲存 Agent";
    });
  return (
    <Modal
      title={agent ? `編輯「${agent.name}」` : "新增 Agent"}
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          <button className="primary" disabled={busy || (!builtin && (!name.trim() || empty || incomplete))} onClick={save}>
            儲存
          </button>
        </>
      }
    >
      {!builtin && (
        <label className="field">
          名稱
          <input value={name} maxLength={40} onChange={(event) => setName(event.target.value)} />
        </label>
      )}
      <label className="field">
        全域的 Skill 資料夾
        <input value={global} placeholder={builtin ? "留空使用預設值" : "~/.my-agent/skills"} onChange={(event) => setGlobal(event.target.value)} />
      </label>
      <label className="field">
        專案的 Skill 資料夾
        <input value={project} placeholder={builtin ? "留空使用預設值" : ".my-agent/skills"} onChange={(event) => setProject(event.target.value)} />
      </label>
      <p className="hint">
        {builtin && "清空後儲存，就會恢復預設值。內建 Agent 的 MCP 設定檔位置固定，不能修改。"}
        全域的位置必須在使用者資料夾內。改了位置後，已加入的項目會列為待套用，套用時才搬到新位置。
      </p>
      {!builtin && (
        <>
          <label className="field">
            MCP 設定檔的格式
            <select value={format} onChange={(event) => setFormat(event.target.value as McpFormat | "")}>
              <option value="">不管理 MCP</option>
              {FORMATS.map((item) => (
                <option key={item.id} value={item.id}>
                  與 {item.label} 相同
                </option>
              ))}
            </select>
          </label>
          {format && (
            <>
              <label className="field">
                全域的 MCP 設定檔
                <input value={globalMcp} placeholder={`~/.my-agent/${file}`} onChange={(event) => setGlobalMcp(event.target.value)} />
              </label>
              <label className="field">
                專案的 MCP 設定檔
                <input value={projectMcp} placeholder={`.my-agent/${file}`} onChange={(event) => setProjectMcp(event.target.value)} />
              </label>
              <p className="hint">至少填一個，留空的不管理。只會改動 MCP 的部分，檔案中的其他設定會保留。</p>
            </>
          )}
        </>
      )}
    </Modal>
  );
}
