import { type ChangeEvent, type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import type { Skill } from "./api";

/** 多選模式。選取範圍不受搜尋影響；已不在清單中的項目自動排除。 */
export function useSelection(all: Skill[], visible: Skill[]) {
  const [active, setActive] = useState(false);
  const [picked, setPicked] = useState(new Set<number>());
  const anchor = useRef<number>(undefined);

  const stop = useCallback(() => {
    setActive(false);
    setPicked(new Set());
    anchor.current = undefined;
  }, []);

  useEffect(() => {
    if (!active) return;
    const leave = (event: KeyboardEvent) => {
      // Esc 先用來關閉對話框或清除搜尋。
      const { target } = event;
      const searching = target instanceof HTMLInputElement && target.type === "search" && target.value !== "";
      if (event.key === "Escape" && !searching && !document.querySelector("dialog[open]")) stop();
    };
    window.addEventListener("keydown", leave);
    return () => window.removeEventListener("keydown", leave);
  }, [active, stop]);

  /** 按住 Shift 時，從上一次點選的位置選到這裡。 */
  const pick = (skill: Skill, event: ChangeEvent<HTMLInputElement>) => {
    const next = new Set(picked);
    const from = visible.findIndex((item) => item.id === anchor.current);
    const to = visible.indexOf(skill);
    if ((event.nativeEvent as MouseEvent).shiftKey && from >= 0) {
      for (const item of visible.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(item.id);
    } else if (!next.delete(skill.id)) next.add(skill.id);
    anchor.current = skill.id;
    setPicked(next);
  };

  const full = visible.length > 0 && visible.every((skill) => picked.has(skill.id));
  const toggleAll = () => {
    const next = new Set(picked);
    for (const { id } of visible) {
      if (full) next.delete(id);
      else next.add(id);
    }
    setPicked(next);
  };
  const skills = all.filter((skill) => picked.has(skill.id));
  return {
    active,
    start: () => setActive(true),
    stop,
    has: (skill: Skill) => picked.has(skill.id),
    pick,
    skills,
    full,
    toggleAll,
    empty: visible.length === 0,
    outside: skills.filter((skill) => !visible.includes(skill)).length,
  };
}

export type Selection = ReturnType<typeof useSelection>;

export function SelectionBar({ selection, children }: { selection: Selection; children: ReactNode }) {
  const { skills, outside, full, empty } = selection;
  return (
    <div className="apply-bar batch" role="toolbar" aria-label="批次操作">
      <span>
        <label className="check">
          <input type="checkbox" disabled={empty} checked={full} onChange={selection.toggleAll} />
          全選
        </label>
        <b role="status">已選 {skills.length} 個</b>
        {outside > 0 && <small>其中 {outside} 個不在目前的搜尋結果中</small>}
      </span>
      <div className="row">
        {children}
        <button onClick={selection.stop}>完成</button>
      </div>
    </div>
  );
}

/** 確認視窗中的名稱清單；數量多時可捲動。 */
export const Names = ({ skills, note }: { skills: Skill[]; note?: (skill: Skill) => string }) => (
  <ul className="names" tabIndex={0} aria-label="Skill">
    {skills.map((skill) => (
      <li key={skill.id}>
        <strong>{skill.name}</strong> {note && <small>{note(skill)}</small>}
      </li>
    ))}
  </ul>
);
