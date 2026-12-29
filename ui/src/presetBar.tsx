import { useState } from "react";
import type { Preset, Skill } from "./api";
import { Icon } from "./icons";
import { ListDialog } from "./listDialog";

/** 最多直接顯示幾個，其餘按「…」查看。 */
const LIMIT = 3;

interface Item extends Preset {
  description: string;
  members: { skill: Skill; on: boolean }[];
  used: number;
}

/** 全域與專案頁上方的 Preset；可以一次加入或移除整組 Skill。 */
export function PresetBar(props: { presets: Preset[]; skills: Skill[]; active: Skill[]; busy: boolean; onAdd: (preset: Preset) => void; onRemove: (preset: Preset) => void }) {
  const { presets, skills, active, busy, onAdd, onRemove } = props;
  const [open, setOpen] = useState(false);
  const items = presets.map((preset): Item => {
    const members = skills.filter((skill) => preset.skills.includes(skill.id)).map((skill) => ({ skill, on: active.includes(skill) }));
    return { ...preset, members, description: members.map(({ skill }) => skill.name).join(" "), used: members.filter(({ on }) => on).length };
  });
  // 只在進入頁面時排一次：操作後就重排，原本的位置會換成別的 Preset，容易按錯。
  const [order] = useState(() => [...items].sort((a, b) => Number(b.used > 0) - Number(a.used > 0)).map((item) => item.id));
  const place = (item: Item) => (order.includes(item.id) ? order.indexOf(item.id) : order.length);
  const sorted = [...items].sort((a, b) => place(a) - place(b));
  const more = `全部 ${items.length} 個 Preset，已用到 ${items.filter((item) => item.used > 0).length} 個`;

  return (
    <div className="row" role="group" aria-label="Preset">
      {sorted.slice(0, LIMIT).map((item) => (
        <Chip key={item.id} item={item} busy={busy} onAdd={() => onAdd(item)} onRemove={() => onRemove(item)} />
      ))}
      {sorted.length > LIMIT && (
        <span className={sorted.slice(LIMIT).some((item) => item.used > 0) ? "chip on" : "chip"}>
          <button aria-haspopup="dialog" aria-label={more} title={more} onClick={() => setOpen(true)}>
            …
          </button>
        </span>
      )}
      {open && (
        <ListDialog wide title={`全部 ${items.length} 個 Preset`} search="搜尋 Preset 或 Skill" items={sorted} onClose={() => setOpen(false)}>
          {(item) => (
            <div className="preset-row">
              <Icon name="bookmark" />
              <div className="label">
                <span>
                  <strong>{item.name}</strong> <small>{progress(item)}</small>
                </span>
                <span className="members">
                  {item.members.map(({ skill, on }) => (
                    <small key={skill.id} className={on ? "on" : undefined} title={on ? "已加入" : "尚未加入"}>
                      {on && <Icon name="check" />}
                      <span>{skill.name}</span>
                    </small>
                  ))}
                </span>
              </div>
              <span className="row">
                {item.used > 0 && (
                  <button className="danger quiet" aria-label={`移除「${item.name}」的 Skill`} disabled={busy} onClick={() => onRemove(item)}>
                    移除
                  </button>
                )}
                <button aria-label={`加入「${item.name}」的 Skill`} disabled={busy || full(item) || item.members.length === 0} onClick={() => onAdd(item)}>
                  {full(item) ? "已加入" : item.used > 0 ? "補齊" : "加入"}
                </button>
              </span>
            </div>
          )}
        </ListDialog>
      )}
    </div>
  );
}

const full = (item: Item) => item.members.length > 0 && item.used === item.members.length;

const progress = (item: Item) => (item.members.length === 0 ? "空的" : `${item.used}/${item.members.length}`);

function Chip({ item, busy, onAdd, onRemove }: { item: Item; busy: boolean; onAdd: () => void; onRemove: () => void }) {
  const done = full(item);
  return (
    <span className={done ? "chip on" : "chip"}>
      <button disabled={busy || done || item.members.length === 0} title={done ? "已全部加入" : `加入「${item.name}」的 Skill`} onClick={onAdd}>
        <Icon name={done ? "check" : "bookmark"} />
        <span>{item.name}</span>
        <small>{progress(item)}</small>
      </button>
      {item.used > 0 && (
        <button aria-label={`移除「${item.name}」的 Skill`} title="移除這組 Skill" disabled={busy} onClick={onRemove}>
          <Icon name="close" />
        </button>
      )}
    </span>
  );
}
