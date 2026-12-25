import { useCallback, useState } from "react";
import { type Agent, api, type ApplyReport, type PlanItem, type Project, type Resolution, type Skill, slotLabel } from "./api";
import { ConflictChoice, type Choice, resolved } from "./Plan";
import { type Actions, Modal } from "./ui";

export interface Request {
  project: Project;
  skills: Skill[];
  agents: string[];
  enabled: boolean;
}

export type Change = (request: Request) => Promise<boolean>;

function describe({ skills, enabled }: Request, report: ApplyReport) {
  const names = skills.length === 1 ? skills[0]?.name : `${skills.length} 個 Skill`;
  if (report.errors.length > 0) {
    throw `${names} 有 ${report.errors.length} 處沒有完成，已列為待套用\n${report.errors.map((error) => `${error.target}：${error.message}`).join("\n")}`;
  }
  return `${enabled ? "已加入" : "已移除"} ${names}`;
}

/** 開關 Skill 並立即寫入；遇到不是 SkillScope 寫入或被改過的內容才詢問。 */
export function useSkillChange(agents: Agent[], run: Actions["run"], busy: boolean) {
  const [pending, setPending] = useState<{ request: Request; conflicts: PlanItem[] }>();

  const send = useCallback(
    (request: Request, resolutions: Record<string, Resolution>) =>
      run(async () => {
        const { conflicts, report } = await api.setSkills(request.project.id, {
          skills: request.skills.map((skill) => skill.id),
          agents: request.agents,
          enabled: request.enabled,
          resolutions,
        });
        setPending(conflicts.length > 0 ? { request, conflicts } : undefined);
        if (conflicts.length === 0) return describe(request, report);
      }),
    [run],
  );
  const change = useCallback<Change>((request) => send(request, {}), [send]);

  const dialog = pending && (
    <ConflictDialog
      {...pending}
      agents={agents}
      busy={busy}
      onClose={() => setPending(undefined)}
      onConfirm={(choices) => {
        // 同一個 Skill 只要有一處選擇略過，就整個不動，避免只做一半。
        const skipped = new Set(pending.conflicts.filter((item) => (choices[item.key] ?? "skip") === "skip").map((item) => item.name));
        const skills = pending.request.skills.filter((skill) => !skipped.has(skill.name));
        if (skills.length === 0) setPending(undefined);
        else void send({ ...pending.request, skills }, resolved(choices));
      }}
    />
  );
  return { change, dialog };
}

function ConflictDialog(props: {
  request: Request;
  conflicts: PlanItem[];
  agents: Agent[];
  busy: boolean;
  onClose: () => void;
  onConfirm: (choices: Record<string, Choice>) => void;
}) {
  const { global } = props.request.project;
  const [choices, setChoices] = useState<Record<string, Choice>>({});
  const others = new Set(props.request.skills.map((skill) => skill.name));
  for (const item of props.conflicts) others.delete(item.name);
  return (
    <Modal
      title="這些位置已有其他內容"
      wide
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button className="primary" disabled={props.busy} onClick={() => props.onConfirm(choices)}>
            繼續
          </button>
        </>
      }
    >
      <p>目前還沒有寫入任何內容。選「略過」的 Skill 會維持原狀{others.size > 0 && `；其餘 ${others.size} 個沒有衝突，會照常處理`}。</p>
      <ul className="plan">
        {props.conflicts.map((item) => (
          <li key={item.key}>
            <span className="tag conflict">衝突</span>
            <div>
              <strong>{item.name}</strong> <small>{slotLabel(props.agents, item, global)}</small>
              <small className="path">{global ? `~/${item.target}` : item.target}</small>
              <ConflictChoice item={item} value={choices[item.key]} onChange={(choice) => setChoices((old) => ({ ...old, [item.key]: choice }))} />
            </div>
          </li>
        ))}
      </ul>
    </Modal>
  );
}
