import { type ReactNode, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "./icons";
import { matches, Modal } from "./ui";

/** 超過這個數量才顯示搜尋框。 */
const SEARCH_OVER = 10;

export interface ListItem {
  id: number | string;
  name: string;
  /** 名稱以外，搜尋時也要比對的文字。 */
  description?: string;
}

/** 「…」開啟的視窗，列出全部項目；項目多時可以搜尋。 */
export function ListDialog<T extends ListItem>(props: { title: string; search: string; items: T[]; wide?: boolean; onClose: () => void; children: (item: T) => ReactNode }) {
  const [query, setQuery] = useState("");
  const found = props.items.filter((item) => matches(item, query));
  // 移到 body：留在 MCP 詳細頁的表單裡，在搜尋框按 Enter 會變成儲存；留在側邊欄則會套用到它的按鈕樣式。
  return createPortal(
    <Modal
      title={props.title}
      wide={props.wide}
      onClose={props.onClose}
      footer={
        <button type="button" className="primary" onClick={props.onClose}>
          關閉
        </button>
      }
    >
      {props.items.length > SEARCH_OVER && (
        <div className="with-icon">
          <Icon name="search" />
          <input type="search" aria-label={props.search} placeholder={props.search} value={query} onChange={(event) => setQuery(event.target.value)} />
        </div>
      )}
      {found.length === 0 && <p className="hint">找不到符合的項目。</p>}
      <ul className="places">
        {found.map((item) => (
          <li key={item.id}>{props.children(item)}</li>
        ))}
      </ul>
    </Modal>,
    document.body,
  );
}

/** 視窗中可前往的一列。 */
export const PlaceRow = (props: { icon: ReactNode; name: string; note?: string; current?: boolean; extra?: ReactNode; onOpen: () => void }) => (
  <button type="button" aria-current={props.current ? "page" : undefined} onClick={props.onOpen}>
    {props.icon}
    <span className="label">
      <strong>{props.name}</strong>
      {props.note && <small>{props.note}</small>}
    </span>
    {props.extra}
  </button>
);
