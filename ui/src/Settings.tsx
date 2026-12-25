import { useEffect, useState } from "react";
import { type Agent, api } from "./api";
import { AgentMark, Icon } from "./icons";
import { type Actions, Confirm, Modal } from "./ui";

export function Settings({ agents, run, busy }: { agents: Agent[] } & Actions) {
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
                <dt>全域</dt>
                <dd className="path">{agent.global_dir ? `~/${agent.global_dir}` : "不使用"}</dd>
                <dt>專案</dt>
                <dd className="path">{agent.project_dir ?? "不使用"}</dd>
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
                  <button className="quiet square" aria-label={`編輯 ${agent.name}`} title="編輯資料夾" disabled={busy} onClick={() => setEditing(agent)}>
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

        <h3>備份</h3>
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
      </div>
      {editing && <AgentDialog agent={editing === "new" ? undefined : editing} run={run} busy={busy} onClose={() => setEditing(undefined)} />}
      {deleting && (
        <Confirm title={`刪除「${deleting.name}」？`} action="刪除" busy={busy} onClose={() => setDeleting(undefined)} onConfirm={() => void run(() => api.deleteAgent(deleting.key)).then(() => setDeleting(undefined))}>
          <p>只刪除這個 Agent 的設定，不會動到它的資料夾。仍有 Skill 加入時無法刪除。</p>
        </Confirm>
      )}
    </section>
  );
}

function AgentDialog({ agent, run, busy, onClose }: { agent?: Agent; onClose: () => void } & Actions) {
  const builtin = agent && !agent.custom;
  const [name, setName] = useState(agent?.name ?? "");
  const [global, setGlobal] = useState(agent?.global_dir ? `~/${agent.global_dir}` : "");
  const [project, setProject] = useState(agent?.project_dir ?? "");
  const save = () =>
    void run(async () => {
      await api.saveAgent(agent?.key ?? null, { name, global_dir: global, project_dir: project });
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
          <button className="primary" disabled={busy || (!builtin && (!name.trim() || (!global.trim() && !project.trim())))} onClick={save}>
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
        {builtin ? "清空後儲存，就會恢復預設值。" : "至少填一個；自訂的 Agent 只管理 Skill，不管理 MCP。"}
        全域資料夾必須在使用者資料夾內。改了位置後，已加入的 Skill 會列為待套用，套用時才搬到新位置。
      </p>
    </Modal>
  );
}
