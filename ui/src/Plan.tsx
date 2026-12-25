import { useState } from "react";
import { type Agent, type ApplyReport, type Plan, type PlanItem, type Project, type Resolution, slotLabel } from "./api";
import { Modal } from "./ui";

const ACTION_LABEL = { add: "新增", update: "更新", remove: "移除", unchanged: "未變更", conflict: "衝突" };
const CONFLICT_LABEL = {
  foreign: "已有同名項目，不是由 SkillScope 寫入",
  modified: "寫入後被手動改過，更新會蓋掉修改",
  modified_removal: "寫入後被手動改過，移除會刪掉修改",
};

export type Choice = Resolution | "skip";

/** 去掉「略過」，只留下要處理的。 */
export const resolved = (choices: Record<string, Choice>) =>
  Object.fromEntries(Object.entries(choices).filter((entry): entry is [string, Resolution] => entry[1] !== "skip"));

export function ConflictChoice({ item, value, onChange }: { item: PlanItem; value?: Choice; onChange: (choice: Choice) => void }) {
  if (!item.conflict) return null;
  return (
    <label>
      {CONFLICT_LABEL[item.conflict]}
      <select value={value ?? "skip"} onChange={(event) => onChange(event.target.value as Choice)}>
        <option value="skip">略過，維持現狀</option>
        <option value="overwrite">{item.conflict === "modified_removal" ? "備份後移除" : "備份後覆蓋"}</option>
        {item.conflict === "modified_removal" && <option value="release">保留檔案，不再管理</option>}
      </select>
    </label>
  );
}

export const pendingCount = (plan: Plan) => plan.items.filter((item) => item.action !== "unchanged").length;

export function describe(report: ApplyReport) {
  const summary = `已套用 ${report.changed} 項${report.skipped > 0 ? `，略過 ${report.skipped} 項衝突` : ""}`;
  if (report.errors.length === 0) return summary;
  throw `${summary}，失敗 ${report.errors.length} 項\n${report.errors.map((error) => `${error.target}：${error.message}`).join("\n")}`;
}

export function ApplyDialog(props: {
  global: boolean;
  agents: Agent[];
  plan: Plan;
  busy: boolean;
  onClose: () => void;
  onApply: (options: { resolutions: Record<string, Resolution>; allow_tracked_secrets: boolean }) => void;
}) {
  const { plan } = props;
  const [choices, setChoices] = useState<Record<string, Choice>>({});
  const [allow, setAllow] = useState(false);
  const items = plan.items.filter((item) => item.action !== "unchanged");
  const touchesClaude = props.global && items.some((item) => item.kind === "mcp" && item.target === ".claude.json");
  const needsConsent = plan.tracked_secrets.length > 0 || plan.git_unknown;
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
            onClick={() => props.onApply({ resolutions: resolved(choices), allow_tracked_secrets: allow })}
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
              <strong>{item.name}</strong> <small>{slotLabel(props.agents, item, props.global)}</small>
              <small className="path">{props.global ? `~/${item.target}` : item.target}</small>
              {item.note && <small>{item.note}</small>}
              <ConflictChoice item={item} value={choices[item.key]} onChange={(choice) => setChoices((old) => ({ ...old, [item.key]: choice }))} />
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

export function RemoveDialog(props: { project: Project; busy: boolean; onClose: () => void; onRemove: (clean: boolean) => void }) {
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
      {!clean && <p className="notice warning">寫入的內容會留在專案中。使用附檔的 MCP 將無法啟動，因為附檔會隨之清除；以連結放入的 Skill，日後從庫中刪除時也會失效。</p>}
    </Modal>
  );
}
