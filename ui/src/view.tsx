import { useState } from "react";
import { Icon, type IconName } from "./icons";

const VIEWS = [
  { id: "cards", label: "卡片", icon: "grid" },
  { id: "rows", label: "詳細列表", icon: "list" },
] as const satisfies { id: string; label: string; icon: IconName }[];

export type View = (typeof VIEWS)[number]["id"];

const KEY = "workspace-view";

/** 全域與各專案共用同一個選擇，並記在這台電腦。 */
export function useView() {
  const [view, setView] = useState<View>(() => VIEWS.find(({ id }) => id === localStorage.getItem(KEY))?.id ?? "cards");
  const choose = (next: View) => {
    localStorage.setItem(KEY, next);
    setView(next);
  };
  return [view, choose] as const;
}

export function ViewSwitch({ view, onChange }: { view: View; onChange: (view: View) => void }) {
  return (
    <div className="views" role="radiogroup" aria-label="顯示方式">
      {VIEWS.map(({ id, label, icon }) => (
        <label key={id} title={label}>
          <input type="radio" name="view" aria-label={label} checked={view === id} onChange={() => onChange(id)} />
          <Icon name={icon} />
        </label>
      ))}
    </div>
  );
}

/** 詳細列表的欄位名稱；欄位與下方各列對齊。單一 Agent 的頁面不必再列出 Agent，沒有 `last`。 */
export const RowHead = ({ detail, last }: { detail: string; last?: string }) => (
  <li className="row-head" aria-hidden="true">
    <span>名稱</span>
    <span>{detail}</span>
    <span>狀態</span>
    {last && <span>{last}</span>}
  </li>
);
