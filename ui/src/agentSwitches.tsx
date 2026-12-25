import type { Agent } from "./api";
import { AgentMark } from "./icons";
import { Modal } from "./ui";

/** 一個 Agent 在某個 Skill 或 MCP 上的狀態。 */
export interface AgentState {
  agent: Agent;
  on: boolean;
  /** 沒有開啟，但會從別的位置讀到。 */
  reached?: boolean;
  /** 不能開啟的原因。 */
  blocked?: string;
  status: string;
  /** 點一下會做什麼。 */
  hint?: string;
}

/** 最多直接顯示幾個，其餘按「…」查看。 */
const LIMIT = 5;

const rank = (state: AgentState) => (state.on ? 0 : state.reached ? 1 : state.blocked ? 3 : 2);

/** 一排 Agent 開關；有 `onMore` 時，超過上限的收進「…」。 */
export function AgentSwitches(props: { states: AgentState[]; label: string; busy: boolean; onChange: (agent: string, enabled: boolean) => void; onMore?: () => void }) {
  const { states, onMore } = props;
  const short = !!onMore && states.length > LIMIT;
  // 已加入的排前面，才不會被收起來；同一組內維持原本的順序。
  const sorted = short ? [...states].sort((a, b) => rank(a) - rank(b)) : states;
  const shown = short ? sorted.slice(0, LIMIT) : sorted;
  const more = `全部 ${states.length} 個 Agent，已開啟 ${states.filter((state) => state.on).length} 個`;
  return (
    <span className="agent-switches" role="group" aria-label={`${props.label} 的 Agent`}>
      {shown.map(({ agent, on, reached, blocked, status, hint }) => {
        const note = `${agent.name}：${[status, hint].filter(Boolean).join("，")}`;
        return (
          <button
            key={agent.key}
            className={reached ? "reached" : undefined}
            aria-pressed={on}
            aria-label={note}
            title={note}
            disabled={props.busy || !!blocked}
            onClick={() => props.onChange(agent.key, !on)}
          >
            <AgentMark id={agent.key} name={agent.name} mono />
          </button>
        );
      })}
      {short && (
        <button className={sorted.slice(LIMIT).some((state) => state.on) ? "more reached" : "more"} aria-haspopup="dialog" aria-label={more} title={more} onClick={onMore}>
          <span className="agent-mark">…</span>
        </button>
      )}
    </span>
  );
}

/** 列出全部可用的 Agent 供開關。 */
export function AgentPicker(props: { name: string; states: AgentState[]; note: string; busy: boolean; onChange: (agent: string, enabled: boolean) => void; onClose: () => void }) {
  return (
    <Modal
      title={`「${props.name}」的 Agent`}
      onClose={props.onClose}
      footer={
        <button className="primary" onClick={props.onClose}>
          完成
        </button>
      }
    >
      <p className="hint">{props.note}</p>
      <ul className="agent-list">
        {props.states.map(({ agent, on, blocked, status }) => (
          <li key={agent.key}>
            <label>
              <input type="checkbox" checked={on} disabled={props.busy || !!blocked} onChange={() => props.onChange(agent.key, !on)} />
              <AgentMark id={agent.key} name={agent.name} />
              <span>
                <strong>{agent.name}</strong>
                {status && <small>{status}</small>}
              </span>
            </label>
          </li>
        ))}
      </ul>
    </Modal>
  );
}
