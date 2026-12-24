import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { api, type ApplyReport, type GlobalItem, type Mcp, type Plan, type PlanItem, type Project, type Resolution, type Skill, type SkillGroup, skillGroup, TOOLS, type Tool, toolLabel } from "./api";
import { Detected, GlobalImport } from "./GlobalImport";
import { Icon, Info, Tile } from "./icons";
import { Restore } from "./Restore";
import { type Actions, Modal } from "./ui";

type Props = { skills: Skill[]; mcps: Mcp[]; projects: Project[]; found: GlobalItem[] } & Actions;

const pendingCount = (plan: Plan) => plan.items.filter((item) => item.action !== "unchanged").length;

const describe = (report: ApplyReport) => {
  const summary = `已套用 ${report.changed} 項${report.skipped > 0 ? `，略過 ${report.skipped} 項衝突` : ""}`;
  if (report.errors.length === 0) return summary;
  throw `${summary}，失敗 ${report.errors.length} 項\n${report.errors.map((error) => `${error.target}：${error.message}`).join("\n")}`;
};

export function Projects({ skills, mcps, projects, found, run, busy }: Props) {
  const [selectedId, setSelectedId] = useState<number>();
  const [plans, setPlans] = useState<Record<number, Plan | string>>({});
  const [dialog, setDialog] = useState<"apply" | "remove" | "collect" | "restore">();
  const selected = projects.find((project) => project.id === selectedId) ?? projects[0];
  const global = projects.find((project) => project.global);

  // 每次資料更新後重新比對，讓「待套用」保持正確。
  useEffect(() => {
    let current = true;
    for (const project of projects) {
      const store = (plan: Plan | string) => current && setPlans((old) => ({ ...old, [project.id]: plan }));
      api.plan(project.id).then(store, (error) => store(String(error)));
    }
    return () => void (current = false);
  }, [projects, skills, mcps]);

  const add = async () => {
    const path = await open({ directory: true });
    if (!path) return;
    await run(async () => setSelectedId(await api.addProject(path, TOOLS.map((tool) => tool.id))));
  };

  const plan = selected && plans[selected.id];

  return (
    <div className="page">
      <section className="list">
        <header>
          <h2>專案</h2>
          <button disabled={busy} onClick={() => void add()}>
            <Icon name="plus" />
            加入專案資料夾
          </button>
        </header>
        <Detected found={found} run={run} busy={busy} />
        <ul>
          {projects.map((project) => {
            const state = plans[project.id];
            const pending = typeof state === "object" ? pendingCount(state) : 0;
            return (
              <li key={project.id} className={project.global ? "global" : undefined}>
                <button aria-current={project === selected || undefined} onClick={() => setSelectedId(project.id)}>
                  <Icon name={project.global ? "globe" : "folder"} />
                  <span className="label">
                    <strong>{project.name}</strong>
                    {project.global ? <small>套用到所有專案</small> : <small className="path">{project.path}</small>}
                  </span>
                  {pending > 0 && <span className="badge">{pending} 待套用</span>}
                </button>
              </li>
            );
          })}
        </ul>
        {!projects.some((project) => !project.global) && <p className="empty">先加入一個專案資料夾，再勾選要啟用的 Skill 與 MCP。</p>}
      </section>
      <section className="detail">
        {selected && (
          <>
            <Settings
              key={selected.id}
              project={selected}
              run={run}
              busy={busy}
              onRemove={() => setDialog("remove")}
              onCollect={() => setDialog("collect")}
              onRestore={() => setDialog("restore")}
            />
            {typeof plan === "string" && <p className="notice error">{plan}</p>}
            <Matrix project={selected} global={selected.global ? undefined : global} skills={skills} mcps={mcps} run={run} busy={busy} />
            <div className="apply-bar">
              {typeof plan === "object" && pendingCount(plan) > 0 ? (
                <span className="pending">
                  <Icon name="clock" />
                  <b>{pendingCount(plan)}</b> 項變更待套用
                </span>
              ) : (
                <span>{typeof plan === "object" && "已與勾選的內容一致"}</span>
              )}
              <button
                className="primary"
                disabled={busy || typeof plan !== "object" || (pendingCount(plan) === 0 && plan.errors.length === 0)}
                onClick={() => setDialog("apply")}
              >
                預覽並套用
                <Icon name="arrow" />
              </button>
            </div>
          </>
        )}
      </section>
      {dialog === "collect" && <GlobalImport run={run} busy={busy} onClose={() => setDialog(undefined)} />}
      {dialog === "restore" && selected && <Restore project={selected} run={run} busy={busy} onClose={() => setDialog(undefined)} />}
      {dialog === "apply" && selected && typeof plan === "object" && (
        <ApplyDialog
          global={selected.global}
          plan={plan}
          busy={busy}
          onClose={() => setDialog(undefined)}
          onApply={(options) =>
            void run(async () => {
              const report = await api.apply(selected.id, options);
              setDialog(undefined);
              return describe(report);
            })
          }
        />
      )}
      {dialog === "remove" && selected && (
        <RemoveDialog
          project={selected}
          busy={busy}
          onClose={() => setDialog(undefined)}
          onRemove={(clean) =>
            void run(async () => {
              const report = clean ? await api.uninstall(selected.id) : undefined;
              // 有項目清不掉時保留專案，才能再處理。
              if (report && report.errors.length > 0) describe(report);
              await api.deleteProject(selected.id);
              setDialog(undefined);
              return report?.skipped ? `已移除專案；${report.skipped} 項手動改過的內容保留在專案中` : "已移除專案";
            })
          }
        />
      )}
    </div>
  );
}

function Settings({ project, run, busy, onRemove, onCollect, onRestore }: { project: Project; onRemove: () => void; onCollect: () => void; onRestore: () => void } & Actions) {
  const [name, setName] = useState(project.name);
  const update = (patch: Partial<Project>) => run(() => api.updateProject({ ...project, ...patch }));
  const toggle = (tool: Tool) =>
    update({ tools: project.tools.includes(tool) ? project.tools.filter((id) => id !== tool) : [...project.tools, tool] });
  return (
    <>
      <header className="heading">
        <Tile kind={project.global ? "global" : "project"} large />
        <div className="label">
          {project.global ? (
            <h2>全域</h2>
          ) : (
            <label className="title">
              <input
                aria-label="專案名稱"
                value={name}
                onChange={(event) => setName(event.target.value)}
                onBlur={() => {
                  if (!name.trim()) setName(project.name);
                  else if (name.trim() !== project.name) void update({ name });
                }}
                onKeyDown={(event) => event.key === "Enter" && event.currentTarget.blur()}
              />
              <Icon name="pencil" />
            </label>
          )}
          <small className="path">{project.path}</small>
        </div>
        <button disabled={busy || !project.exists} onClick={onRestore}>
          <Icon name="undo" />
          還原
        </button>
        {project.global ? (
          <button disabled={busy} onClick={onCollect}>
            <Icon name="download" />
            匯入本機項目
          </button>
        ) : (
          <button className="danger quiet" onClick={onRemove}>
            <Icon name="trash" />
            移除專案
          </button>
        )}
      </header>
      <section className="settings">
        <h3>使用的工具</h3>
        <div className="tools">
          {TOOLS.map((tool) => (
            <label key={tool.id}>
              <input type="checkbox" disabled={busy} checked={project.tools.includes(tool.id)} onChange={() => void toggle(tool.id)} />
              {tool.label}
            </label>
          ))}
        </div>
        {!project.global && (
          <div className="row">
            <label className="check">
              <input type="checkbox" disabled={busy} checked={project.git_exclude} onChange={(event) => void update({ git_exclude: event.target.checked })} />
              不納入 Git
            </label>
            <Info text="寫入 .git/info/exclude，下次套用時生效" />
          </div>
        )}
      </section>
    </>
  );
}

/** 同名時實際生效的版本；沒有查證過的工具不說明。 */
const WINNER: Partial<Record<Tool, { skill?: string; mcp?: string }>> = {
  claude: { skill: "同名時使用全域版本", mcp: "同名時使用專案版本" },
  codex: { mcp: "同名時使用專案版本" },
  vibe: { skill: "同名時使用專案版本", mcp: "同名時使用專案版本" },
};

function GlobalMark({ kind, tools }: { kind: "skill" | "mcp"; tools: Tool[] }) {
  if (tools.length === 0) return null;
  const detail = tools.map((tool) => {
    const winner = WINNER[tool]?.[kind];
    return toolLabel(tool) + (winner ? `（${winner}）` : "");
  });
  return (
    <small className="global-mark" title={`全域已啟用：${detail.join("、")}`}>
      全域
    </small>
  );
}

function Matrix({ project, global, skills, mcps, run, busy }: { project: Project; global?: Project; skills: Skill[]; mcps: Mcp[] } & Actions) {
  const tools = TOOLS.filter((tool) => project.tools.includes(tool.id));
  const groups: { id: SkillGroup; tools: Tool[]; label: string }[] = [];
  for (const { id, label } of tools) {
    const group = groups.find((group) => group.id === skillGroup(id, project.global));
    if (group) {
      group.tools.push(id);
      group.label += ` + ${label}`;
    } else {
      groups.push({ id: skillGroup(id, project.global), tools: [id], label });
    }
  }
  const globalSkill = (skill: number, tool: Tool) =>
    global?.tools.includes(tool) && global.skills.some((choice) => choice.skill_id === skill && choice.group === skillGroup(tool, true));
  const globalMcp = (mcp: number, tool: Tool) =>
    global?.tools.includes(tool) && global.mcps.some((choice) => choice.mcp_id === mcp && choice.tool === tool);
  if (tools.length === 0) return <p className="empty">請至少勾選一個工具。</p>;

  return (
    <div className="matrix">
      <div className="card">
        <table>
          <thead>
            <tr>
              <th scope="col">
                <span>
                  <Icon name="layers" />
                  Skill
                </span>
              </th>
              {groups.map((group) => (
                <th scope="col" key={group.id}>
                  {group.label}{" "}
                  {group.tools.length > 1 && (
                    <Info text={`${group.tools.map(toolLabel).join("、")} 讀取同一個 .agents/skills 資料夾，因此共用一個開關`} />
                  )}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {skills.map((skill) => (
              <tr key={skill.id}>
                <th scope="row" title={skill.description}>
                  <span>
                    <Tile kind="skill" />
                    {skill.name}
                  </span>
                </th>
                {groups.map((group) => {
                  const checked = project.skills.some((choice) => choice.skill_id === skill.id && choice.group === group.id);
                  return (
                    <td key={group.id}>
                      <input
                        type="checkbox"
                        aria-label={`${skill.name}：${group.label}`}
                        disabled={busy}
                        checked={checked}
                        onChange={() => void run(() => api.setSkill(project.id, { skill_id: skill.id, group: group.id }, !checked))}
                      />
                      <GlobalMark kind="skill" tools={group.tools.filter((tool) => globalSkill(skill.id, tool))} />
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
        {skills.length === 0 && <p className="empty">Skill 庫是空的。</p>}
      </div>
      <div className="card">
        <table>
          <thead>
            <tr>
              <th scope="col">
                <span>
                  <Icon name="plug" />
                  MCP
                </span>
              </th>
              {tools.map((tool) => (
                <th scope="col" key={tool.id}>
                  {tool.label}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {mcps.map((mcp) => (
              <tr key={mcp.id}>
                <th scope="row">
                  <span>
                    <Tile kind="mcp" />
                    {mcp.name}
                  </span>
                </th>
                {tools.map((tool) => {
                  const checked = project.mcps.some((choice) => choice.mcp_id === mcp.id && choice.tool === tool.id);
                  const unsupported = mcp.transport === "sse" && tool.id !== "claude";
                  return (
                    <td key={tool.id} title={unsupported ? `${tool.label} 不支援 SSE` : undefined}>
                      <input
                        type="checkbox"
                        aria-label={`${mcp.name}：${tool.label}${unsupported ? "（不支援 SSE）" : ""}`}
                        disabled={busy || unsupported}
                        checked={checked}
                        onChange={() => void run(() => api.setMcp(project.id, { mcp_id: mcp.id, tool: tool.id }, !checked))}
                      />
                      <GlobalMark kind="mcp" tools={globalMcp(mcp.id, tool.id) ? [tool.id] : []} />
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
        {mcps.length === 0 && <p className="empty">MCP 庫是空的。</p>}
      </div>
      {!project.global && <p className="hint">Codex 與 Vibe 只讀取受信任的專案；Claude Code 第一次使用專案 MCP 時會要求核准。</p>}
    </div>
  );
}

const ACTION_LABEL = { add: "新增", update: "更新", remove: "移除", unchanged: "未變更", conflict: "衝突" };
const CONFLICT_LABEL = {
  foreign: "已有同名項目，不是由 SkillScope 寫入",
  modified: "寫入後被手動改過，更新會蓋掉修改",
  modified_removal: "寫入後被手動改過，移除會刪掉修改",
};

function slotLabel(item: PlanItem, global: boolean) {
  if (item.kind === "mcp") return `MCP · ${toolLabel(item.slot)}`;
  if (item.slot !== "agents") return `Skill · ${toolLabel(item.slot)}`;
  return `Skill · ${global ? "Codex + Vibe" : ".agents 共用"}`;
}

function ApplyDialog(props: {
  global: boolean;
  plan: Plan;
  busy: boolean;
  onClose: () => void;
  onApply: (options: { resolutions: Record<string, Resolution>; allow_tracked_secrets: boolean }) => void;
}) {
  const { plan } = props;
  const [choices, setChoices] = useState<Record<string, Resolution | "skip">>({});
  const [allow, setAllow] = useState(false);
  const items = plan.items.filter((item) => item.action !== "unchanged");
  const touchesClaude = props.global && items.some((item) => item.kind === "mcp" && item.slot === "claude");
  const needsConsent = plan.tracked_secrets.length > 0 || plan.git_unknown;
  const resolutions = Object.fromEntries(
    Object.entries(choices).filter((entry): entry is [string, Resolution] => entry[1] !== "skip"),
  );
  return (
    <Modal
      title="預覽變更"
      wide
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button
            className="primary"
            disabled={props.busy || items.length === 0 || (needsConsent && !allow)}
            onClick={() => props.onApply({ resolutions, allow_tracked_secrets: allow })}
          >
            套用
          </button>
        </>
      }
    >
      {plan.errors.map((error) => (
        <p className="notice error" key={error.target}>
          {error.target}：{error.message}（不處理此項目）
        </p>
      ))}
      {touchesClaude && (
        <p className="notice warning">~/.claude.json 也存有 Claude Code 自己的狀態，執行中會一直改寫。建議先關閉 Claude Code 再套用。</p>
      )}
      {props.global && plan.secret_files.length > 0 && (
        <p className="notice warning">
          機密值會以明文寫入 {plan.secret_files.map((file) => `~/${file}`).join("、")}，所有專案都會使用。
        </p>
      )}
      <ul className="plan">
        {items.map((item) => (
          <li key={item.key}>
            <span className={`tag ${item.action}`}>{ACTION_LABEL[item.action]}</span>
            <div>
              <strong>{item.name}</strong> <small>{slotLabel(item, props.global)}</small>
              <small className="path">{props.global ? `~/${item.target}` : item.target}</small>
              {item.note && <small>{item.note}</small>}
              {item.conflict && (
                <label>
                  {CONFLICT_LABEL[item.conflict]}
                  <select
                    value={choices[item.key] ?? "skip"}
                    onChange={(event) => setChoices((old) => ({ ...old, [item.key]: event.target.value as Resolution | "skip" }))}
                  >
                    <option value="skip">略過，維持現狀</option>
                    <option value="overwrite">{item.conflict === "modified_removal" ? "備份後移除" : "備份後覆蓋"}</option>
                    {item.conflict === "modified_removal" && <option value="release">保留檔案，不再管理</option>}
                  </select>
                </label>
              )}
            </div>
          </li>
        ))}
      </ul>
      {needsConsent && (
        <div className="notice warning">
          <p>
            {plan.git_unknown
              ? "無法執行 git 來確認設定檔是否已被追蹤。將寫入的內容含有機密值，若檔案已被追蹤，提交時會一併送出。"
              : `${plan.tracked_secrets.join("、")} 已被 Git 追蹤，而將寫入的內容含有機密值，提交時會一併送出。`}
          </p>
          <label className="check">
            <input type="checkbox" checked={allow} onChange={(event) => setAllow(event.target.checked)} />
            我了解，仍要寫入
          </label>
        </div>
      )}
    </Modal>
  );
}

function RemoveDialog(props: { project: Project; busy: boolean; onClose: () => void; onRemove: (clean: boolean) => void }) {
  const { project } = props;
  const [clean, setClean] = useState(project.exists);
  return (
    <Modal
      title={`移除「${project.name}」？`}
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button className="danger" disabled={props.busy} onClick={() => props.onRemove(clean)}>
            移除
          </button>
        </>
      }
    >
      <p>專案資料夾本身不會被刪除。</p>
      <label className="check">
        <input type="checkbox" disabled={!project.exists} checked={clean} onChange={(event) => setClean(event.target.checked)} />
        同時移除 SkillScope 寫入的 Skill 與 MCP 設定
      </label>
      {!clean && <p className="notice warning">寫入的內容會留在專案中。使用附檔的 MCP 將無法啟動，因為附檔會隨之清除。</p>}
    </Modal>
  );
}
