import { useState } from "react";
import {
  type Agent,
  agentDir,
  agentReads,
  api,
  type GlobalItem,
  type Mcp,
  type Plan,
  type PlanItem,
  type Preset,
  type Project,
  type Skill,
  type Tool,
} from "./api";
import { Detected, GlobalImport, useUnmanaged } from "./GlobalImport";
import { AgentMark, Icon, Info, Tile } from "./icons";
import { ApplyDialog, describe, pendingCount, RemoveDialog } from "./Plan";
import { Restore } from "./Restore";
import { Names, type Selection, SelectionBar, useSelection } from "./selection";
import type { Change } from "./skillChange";
import { type Actions, Confirm, matches, Modal } from "./ui";

interface Props extends Actions {
  project: Project;
  /** 只看全域中的一個 Agent。 */
  agent?: Agent;
  agents: Agent[];
  skills: Skill[];
  mcps: Mcp[];
  presets: Preset[];
  /** 「全域」，供專案標示全域已啟用的 MCP。 */
  global?: Project;
  /** 全域中尚未管理的項目，已由主視窗查過。 */
  found: GlobalItem[];
  plan?: Plan | string;
  change: Change;
  onRemoved: () => void;
}

export const usableAgents = (agents: Agent[], global: boolean) => agents.filter((agent) => agent.visible && agentDir(agent, global));

/** 沿用這裡已經在用的 Agent，第一次才預設全選。 */
export function defaultTargets(project: Project, agents: Agent[]) {
  const used = agents.filter((agent) => project.skills.some((choice) => choice.agent === agent.key));
  return new Set((used.length > 0 ? used : agents).map((agent) => agent.key));
}

/** 全域、全域中的單一 Agent 或一個專案；三者的內容與操作相同。 */
export function Workspace(props: Props) {
  const { project, agent, agents, skills, mcps, presets, plan, change, run, busy } = props;
  const [dialog, setDialog] = useState<"apply" | "remove" | "collect" | "restore" | "add">();
  const [preset, setPreset] = useState<Preset>();
  const [removing, setRemoving] = useState<{ skills: Skill[]; agents: Agent[] }>();
  const [query, setQuery] = useState("");
  const local = useUnmanaged(project.global ? undefined : project.id, skills);
  const all = project.global ? props.found : local;
  const found = agent ? all.filter((item) => (item.kind === "skill" ? item.location.startsWith(`${agent.global_dir}/`) : agent.key === item.key.split(":")[1])) : all;

  const usable = agent ? [agent] : usableAgents(agents, project.global);
  const chosen = (skill: Skill) => project.skills.filter((choice) => choice.skill_id === skill.id).map((choice) => choice.agent);
  // 改為不顯示的 Agent 若仍在使用，還是要看得到才能移除。
  const hidden = agent ? [] : agents.filter((item) => !usable.includes(item) && project.skills.some((choice) => choice.agent === item.key));
  const shown = [...usable, ...hidden];
  const active = skills.filter((skill) => chosen(skill).some((key) => shown.some((item) => item.key === key)));
  const visible = active.filter((skill) => matches(skill, query));
  const selection = useSelection(active, visible);
  const locked = busy || !project.exists;
  const tools = usable.filter((item) => item.mcp);
  const pending = typeof plan === "object" ? pendingCount(plan) : 0;
  const remove = (list: Skill[], from: Agent[]) => {
    if (list.length > 1) setRemoving({ skills: list, agents: from });
    else void change({ project, skills: list, agents: from.map((item) => item.key), enabled: false });
  };

  return (
    <section className="detail">
      <Heading project={project} agent={agent} count={active.length} run={run} busy={busy}>
        <button disabled={busy || !project.exists} onClick={() => setDialog("restore")}>
          <Icon name="undo" />
          還原
        </button>
        <button disabled={busy || !project.exists} onClick={() => setDialog("collect")}>
          <Icon name="download" />
          匯入現有項目
        </button>
        {!project.global && (
          <button className="danger quiet" onClick={() => setDialog("remove")}>
            <Icon name="trash" />
            移除專案
          </button>
        )}
      </Heading>
      {typeof plan === "string" && <p className="notice error">{plan}</p>}
      <div className="workspace">
        <Detected project={project} found={found} run={run} busy={busy} />
        {presets.length > 0 && (
          <div className="row" role="group" aria-label="Preset">
            {presets.map((item) => (
              <PresetChip
                key={item.id}
                preset={item}
                total={item.skills.length}
                active={item.skills.filter((id) => active.some((skill) => skill.id === id)).length}
                busy={busy}
                onAdd={() => {
                  const list = skills.filter((skill) => item.skills.includes(skill.id));
                  if (agent) return void change({ project, skills: list, agents: [agent.key], enabled: true });
                  setPreset(item);
                  setDialog("add");
                }}
                onRemove={() => setRemoving({ skills: active.filter((skill) => item.skills.includes(skill.id)), agents: shown })}
              />
            ))}
          </div>
        )}
        <div className="row spread">
          <h3>Skill</h3>
          <div className="row">
            <div className="with-icon">
              <Icon name="search" />
              <input type="search" aria-label="搜尋已加入的 Skill" placeholder="搜尋已加入的 Skill" value={query} onChange={(event) => setQuery(event.target.value)} />
            </div>
            {active.length > 0 && (
              <button className="toggle" aria-pressed={selection.active} disabled={locked} onClick={selection.active ? selection.stop : selection.start}>
                <Icon name="check" />
                選取
              </button>
            )}
            <button
              className="primary"
              disabled={busy || !project.exists || usable.length === 0}
              onClick={() => {
                setPreset(undefined);
                setDialog("add");
              }}
            >
              <Icon name="plus" />
              加入 Skill
            </button>
          </div>
        </div>
        {active.length === 0 && <p className="empty">{skills.length === 0 ? "Skill 庫是空的，先到「Skill 庫」上傳。" : "還沒有加入 Skill。"}</p>}
        <ul className="cards">
          {visible.map((skill) => (
            <SkillCard
              key={skill.id}
              skill={skill}
              agent={agent}
              agents={shown}
              global={project.global}
              chosen={chosen(skill)}
              items={typeof plan === "object" ? plan.items.filter((item) => item.kind === "skill" && item.name === skill.name) : []}
              busy={locked}
              selection={selection.active ? selection : undefined}
              onChange={(keys, enabled) => void change({ project, skills: [skill], agents: keys, enabled })}
            />
          ))}
        </ul>
        {tools.length > 0 && <McpTable project={project} global={props.global} tools={tools} mcps={mcps} run={run} busy={busy} />}
      </div>
      {selection.active && (
        <SelectionBar selection={selection}>
          {!agent && (
            <BatchSwitches
              agents={shown}
              skills={selection.skills}
              chosen={chosen}
              busy={locked}
              onChange={(target, on) => {
                const list = selection.skills.filter((skill) => chosen(skill).includes(target.key) !== on);
                if (on) void change({ project, skills: list, agents: [target.key], enabled: true });
                else remove(list, [target]);
              }}
            />
          )}
          <button className="danger" disabled={locked || selection.skills.length === 0} onClick={() => remove(selection.skills, shown)}>
            <Icon name="trash" />
            {agent ? "移除" : "全部移除"}
          </button>
        </SelectionBar>
      )}
      {!selection.active && (pending > 0 || (typeof plan === "object" && plan.errors.length > 0)) && (
        <div className="apply-bar">
          <span className="pending">
            <Icon name="clock" />
            <b>{pending}</b> {agent ? "項變更待套用（全域）" : "項變更待套用"}
          </span>
          <button className="primary" disabled={busy} onClick={() => setDialog("apply")}>
            預覽並套用
            <Icon name="arrow" />
          </button>
        </div>
      )}
      {dialog === "add" && (
        <AddDialog
          project={project}
          skills={skills}
          agents={usable}
          single={agent}
          preset={preset}
          busy={busy}
          onClose={() => setDialog(undefined)}
          onAdd={(list, keys) => {
            setDialog(undefined);
            void change({ project, skills: list, agents: keys, enabled: true });
          }}
        />
      )}
      {removing && (
        <Confirm
          title={`移除 ${removing.skills.length} 個 Skill？`}
          action="移除"
          busy={busy}
          onClose={() => setRemoving(undefined)}
          onConfirm={() => {
            setRemoving(undefined);
            void change({ project, skills: removing.skills, agents: removing.agents.map((item) => item.key), enabled: false });
          }}
        >
          <p>
            會從{project.global ? "全域" : `「${project.name}」`}的 {removing.agents.map((item) => item.name).join("、")} 移除。原本的資料夾會搬進備份，Skill 庫與其他位置不受影響。
          </p>
          <Names skills={removing.skills} />
        </Confirm>
      )}
      {dialog === "collect" && <GlobalImport project={project} run={run} busy={busy} onClose={() => setDialog(undefined)} />}
      {dialog === "restore" && <Restore project={project} agents={agents} run={run} busy={busy} onClose={() => setDialog(undefined)} />}
      {dialog === "apply" && typeof plan === "object" && (
        <ApplyDialog
          global={project.global}
          agents={agents}
          plan={plan}
          busy={busy}
          onClose={() => setDialog(undefined)}
          onApply={(options) =>
            void run(async () => {
              const report = await api.apply(project.id, options);
              setDialog(undefined);
              return describe(report);
            })
          }
        />
      )}
      {dialog === "remove" && (
        <RemoveDialog
          project={project}
          busy={busy}
          onClose={() => setDialog(undefined)}
          onRemove={(clean) =>
            void run(async () => {
              const report = clean ? await api.uninstall(project.id) : undefined;
              // 有項目清不掉時保留專案，才能再處理。
              if (report && report.errors.length > 0) describe(report);
              await api.deleteProject(project.id);
              props.onRemoved();
              return report?.skipped ? `已移除專案；${report.skipped} 項手動改過的內容保留在專案中` : "已移除專案";
            })
          }
        />
      )}
    </section>
  );
}

function Heading({ project, agent, count, run, busy, children }: { project: Project; agent?: Agent; count: number; children: React.ReactNode } & Actions) {
  const [name, setName] = useState(project.name);
  const update = (patch: Partial<Project>) => run(() => api.updateProject({ ...project, ...patch }));
  const others = agent?.global_reads.filter((dir) => dir !== agent.global_dir) ?? [];
  return (
    <header className="heading">
      {agent ? <AgentMark id={agent.key} name={agent.name} /> : <Tile kind={project.global ? "global" : "project"} large />}
      <div className="label">
        {project.global ? (
          <h2>{agent ? agent.name : "全域"}</h2>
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
        <small className="path">
          {agent ? `~/${agent.global_dir}` : project.path} · {count} 個 Skill
        </small>
        {others.length > 0 && <small>也會讀取 {others.map((dir) => `~/${dir}`).join("、")}</small>}
        {!project.global && (
          <span className="row">
            <label className="check">
              <input type="checkbox" disabled={busy} checked={project.git_exclude} onChange={(event) => void update({ git_exclude: event.target.checked })} />
              不納入 Git
            </label>
            <Info text="把寫入的內容列在 .git/info/exclude，下次寫入時生效" />
          </span>
        )}
      </div>
      <div className="row">{children}</div>
    </header>
  );
}

function PresetChip(props: { preset: Preset; total: number; active: number; busy: boolean; onAdd: () => void; onRemove: () => void }) {
  const { preset, total, active } = props;
  const full = total > 0 && active === total;
  return (
    <span className={full ? "chip on" : "chip"}>
      <button disabled={props.busy || full || total === 0} title={full ? "已全部加入" : `加入「${preset.name}」的 Skill`} onClick={props.onAdd}>
        <Icon name={full ? "check" : "bookmark"} />
        <span>{preset.name}</span>
        <small>{total === 0 ? "空的" : `${active}/${total}`}</small>
      </button>
      {active > 0 && (
        <button aria-label={`移除「${preset.name}」的 Skill`} title="移除這組 Skill" disabled={props.busy} onClick={props.onRemove}>
          <Icon name="close" />
        </button>
      )}
    </span>
  );
}

const STATUS = { add: "待放入", update: "有新版", conflict: "內容不同", remove: "待移除", unchanged: "已同步" } as const;

/** 最需要處理的狀態；正在移除的舊位置由下方的「待套用」處理。 */
function worst(items: PlanItem[]) {
  const order = ["conflict", "add", "update", "unchanged"] as const;
  return order.find((action) => items.some((item) => item.action === action));
}

function SkillCard(props: {
  skill: Skill;
  agent?: Agent;
  agents: Agent[];
  global: boolean;
  chosen: string[];
  items: PlanItem[];
  busy: boolean;
  /** 多選模式時才有；整張卡片改為勾選。 */
  selection?: Selection;
  onChange: (agents: string[], enabled: boolean) => void;
}) {
  const { skill, agent, agents, global, chosen, items, busy, selection } = props;
  const mine = agent ? items.filter((item) => agentReads(agent, global).includes(item.slot)) : items;
  const state = worst(mine);
  const content = (
    <>
      <div className="top">
        {selection && <input type="checkbox" aria-label={skill.name} checked={selection.has(skill)} onChange={(event) => selection.pick(skill, event)} />}
        <Tile kind="skill" />
        <strong title={skill.name}>{skill.name}</strong>
        {!selection && (
          <button className="quiet square" aria-label={`移除 ${skill.name}`} title={agent ? `從 ${agent.name} 移除` : "從所有 Agent 移除"} disabled={busy} onClick={() => props.onChange(agent ? [agent.key] : chosen, false)}>
            <Icon name="close" />
          </button>
        )}
      </div>
      <p title={skill.description}>{skill.description}</p>
      <div className="row spread">
        <span className="row">
          {state && <span className={`tag ${state}`}>{STATUS[state]}</span>}
          {mine.some((item) => item.linked) && <span className="tag">連結</span>}
        </span>
        {!agent && (
          <span inert={!!selection}>
            <AgentSwitches agents={agents} global={global} chosen={chosen} items={items} label={skill.name} busy={busy} onChange={(key, on) => props.onChange([key], on)} />
          </span>
        )}
      </div>
    </>
  );
  return <li className="card">{selection ? <label className="skill-card selectable">{content}</label> : <div className="skill-card">{content}</div>}</li>;
}

/** 選取範圍的 Agent 開關；只有部分加入時，點一下補齊其餘的。 */
function BatchSwitches(props: { agents: Agent[]; skills: Skill[]; chosen: (skill: Skill) => string[]; busy: boolean; onChange: (agent: Agent, enabled: boolean) => void }) {
  const total = props.skills.length;
  return (
    <span className="agent-switches" role="group" aria-label="選取項目的 Agent">
      {props.agents.map((agent) => {
        const on = props.skills.filter((skill) => props.chosen(skill).includes(agent.key)).length;
        // 不再顯示的 Agent 只能移除。
        const removing = on > 0 && (on === total || !agent.visible);
        const note = total === 0 ? "尚未選取 Skill" : `${on}/${total} 已加入，點一下${removing ? "移除" : on > 0 ? "補齊" : "加入"}`;
        return (
          <button
            key={agent.key}
            aria-pressed={on === 0 ? false : on === total ? true : "mixed"}
            aria-label={`${agent.name}：${note}`}
            title={`${agent.name}：${note}`}
            disabled={props.busy || total === 0 || (on === 0 && !agent.visible)}
            onClick={() => props.onChange(agent, !removing)}
          >
            <AgentMark id={agent.key} name={agent.name} />
          </button>
        );
      })}
    </span>
  );
}

/** 一排 Agent 開關；沒開啟但會從別的資料夾讀到的，另外標示。 */
export function AgentSwitches(props: {
  agents: Agent[];
  global: boolean;
  chosen: string[];
  items: PlanItem[];
  label: string;
  busy: boolean;
  onChange: (agent: string, enabled: boolean) => void;
}) {
  const present = props.items.filter((item) => item.action !== "add" && item.action !== "remove").map((item) => item.slot);
  return (
    <span className="agent-switches" role="group" aria-label={`${props.label} 的 Agent`}>
      {props.agents.map((agent) => {
        const on = props.chosen.includes(agent.key);
        const from = present.find((dir) => agentReads(agent, props.global).includes(dir));
        const reached = !on && from;
        const note = on ? "已加入，點一下移除" : reached ? `沒有加入，但會從 ${from} 讀到` : "點一下加入";
        return (
          <button
            key={agent.key}
            className={reached ? "reached" : undefined}
            aria-pressed={on}
            aria-label={`${agent.name}：${note}`}
            title={`${agent.name}：${note}`}
            disabled={props.busy}
            onClick={() => props.onChange(agent.key, !on)}
          >
            <AgentMark id={agent.key} name={agent.name} />
          </button>
        );
      })}
    </span>
  );
}

/** 選擇要放進哪些 Agent。 */
export function AgentTargets({ global, agents, targets, onChange }: { global: boolean; agents: Agent[]; targets: Set<string>; onChange: (targets: Set<string>) => void }) {
  const shared = !global && targets.has("antigravity") ? agents.filter((agent) => agent.key !== "antigravity" && agent.project_reads.includes(".agents/skills")) : [];
  return (
    <>
      <fieldset className="targets">
        <legend>放進哪些 Agent</legend>
        {agents.map((agent) => (
          <label key={agent.key} className="check">
            <input type="checkbox" checked={targets.has(agent.key)} onChange={() => onChange(toggled(targets, agent.key))} />
            <AgentMark id={agent.key} name={agent.name} />
            {agent.name}
          </label>
        ))}
      </fieldset>
      {shared.length > 0 && (
        <p className="hint">
          專案中的 Antigravity 只讀 .agents/skills，{shared.map((agent) => agent.name).join("、")} 也會讀到。同時開啟時只放這一份，避免重複。
        </p>
      )}
    </>
  );
}

function toggled<T>(set: Set<T>, value: T) {
  const next = new Set(set);
  if (!next.delete(value)) next.add(value);
  return next;
}

/** 選擇要加入的 Skill；不是單一 Agent 的頁面時，另外選擇要放進哪些 Agent。 */
function AddDialog(props: {
  project: Project;
  skills: Skill[];
  agents: Agent[];
  single?: Agent;
  preset?: Preset;
  busy: boolean;
  onClose: () => void;
  onAdd: (skills: Skill[], agents: string[]) => void;
}) {
  const { project, skills, single, preset } = props;
  const has = (skill: Skill, agent: string) => project.skills.some((choice) => choice.skill_id === skill.id && choice.agent === agent);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(new Set(preset?.skills ?? []));
  const [targets, setTargets] = useState(() => (single ? new Set([single.key]) : defaultTargets(project, props.agents)));
  const keys = [...targets];
  const done = (skill: Skill) => keys.length > 0 && keys.every((key) => has(skill, key));
  const visible = skills.filter((skill) => (!preset || preset.skills.includes(skill.id)) && matches(skill, query));
  const chosen = skills.filter((skill) => selected.has(skill.id) && !done(skill));
  const candidates = visible.filter((skill) => !done(skill));
  const full = candidates.length > 0 && candidates.every((skill) => selected.has(skill.id));
  const toggleAll = () => {
    const next = new Set(selected);
    for (const { id } of candidates) {
      if (full) next.delete(id);
      else next.add(id);
    }
    setSelected(next);
  };
  return (
    <Modal
      title={preset ? `加入「${preset.name}」` : `加入 Skill 到${single ? ` ${single.name}` : project.global ? "全域" : `「${project.name}」`}`}
      wide
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button className="primary" disabled={props.busy || chosen.length === 0 || keys.length === 0} onClick={() => props.onAdd(chosen, keys)}>
            {chosen.length > 0 ? `加入 ${chosen.length} 個` : "加入"}
          </button>
        </>
      }
    >
      {!single && <AgentTargets global={project.global} agents={props.agents} targets={targets} onChange={setTargets} />}
      <div className="row spread">
        <label className="check">
          <input type="checkbox" disabled={candidates.length === 0} checked={full} onChange={toggleAll} />
          全選
        </label>
        <input type="search" aria-label="搜尋 Skill" placeholder={`搜尋 ${skills.length} 個 Skill`} value={query} onChange={(event) => setQuery(event.target.value)} />
      </div>
      <ul className="pick-list">
        {visible.map((skill) => (
          <li key={skill.id}>
            <label>
              <input type="checkbox" disabled={done(skill)} checked={done(skill) || selected.has(skill.id)} onChange={() => setSelected((old) => toggled(old, skill.id))} />
              <div>
                <strong>{skill.name}</strong> {done(skill) && <small>已加入</small>}
                <p>{skill.description}</p>
              </div>
            </label>
          </li>
        ))}
      </ul>
      {visible.length === 0 && <p className="empty">沒有符合的 Skill。</p>}
    </Modal>
  );
}

/** 全域與專案有同名 MCP 時使用哪一個；沒有查證過的不說明。 */
const PROJECT_WINS = ["claude", "codex", "vibe"];

function McpTable({ project, global, tools, mcps, run, busy }: { project: Project; global?: Project; tools: Agent[]; mcps: Mcp[] } & Actions) {
  return (
    <>
      <h3>MCP</h3>
      <div className="card matrix">
        <table>
          <thead>
            <tr>
              <th scope="col">
                <span>
                  <Icon name="plug" />
                  名稱
                </span>
              </th>
              {tools.map((tool) => (
                <th scope="col" key={tool.key}>
                  {tool.name}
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
                {tools.map(({ key, name }) => {
                  const tool = key as Tool;
                  const checked = project.mcps.some((choice) => choice.mcp_id === mcp.id && choice.tool === tool);
                  const unsupported = mcp.transport === "sse" && tool !== "claude";
                  const inherited = global?.mcps.some((choice) => choice.mcp_id === mcp.id && choice.tool === tool);
                  return (
                    <td key={key} title={unsupported ? `${name} 不支援 SSE` : undefined}>
                      <input
                        type="checkbox"
                        aria-label={`${mcp.name}：${name}${unsupported ? "（不支援 SSE）" : ""}`}
                        disabled={busy || unsupported}
                        checked={checked}
                        onChange={() => void run(() => api.setMcp(project.id, { mcp_id: mcp.id, tool }, !checked))}
                      />
                      {inherited && (
                        <small className="global-mark" title={`全域已啟用${PROJECT_WINS.includes(key) ? "；同名時使用專案版本" : ""}`}>
                          全域
                        </small>
                      )}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
        {mcps.length === 0 && <p className="empty">MCP 庫是空的。</p>}
      </div>
      <p className="hint">
        MCP 會改到各工具的設定檔，勾選後要按「預覽並套用」才寫入。
        {!project.global && "Codex 與 Vibe 只讀取受信任的專案；Claude Code 第一次使用專案 MCP 時會要求核准。"}
      </p>
    </>
  );
}

