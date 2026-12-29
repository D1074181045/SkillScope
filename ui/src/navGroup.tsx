import { type ReactNode, useState } from "react";
import { Icon } from "./icons";
import { type ListItem, ListDialog, PlaceRow } from "./listDialog";

/** 側邊欄的一組最多直接顯示幾個。 */
const LIMIT = 5;

export interface NavItem<P extends string> extends ListItem {
  id: P;
  icon: ReactNode;
  /** 數量，或待套用的標示。 */
  count: ReactNode;
  /** 有需要處理的變更；收起來會被漏看，所以一律顯示。 */
  pinned?: boolean;
}

/** 側邊欄的一組頁面；超過上限的收進「…」，在視窗中列出全部。 */
export function NavGroup<P extends string>(props: { items: NavItem<P>[]; page: string; title: string; search: string; link: (item: NavItem<P>) => ReactNode; onOpen: (id: P) => void }) {
  const { items, page, title } = props;
  const [open, setOpen] = useState(false);
  const shown = items.filter((item, index) => index < LIMIT || item.pinned || item.id === page);
  const rest = items.length - shown.length;
  return (
    <>
      {shown.map(props.link)}
      {rest > 0 && (
        <button aria-haspopup="dialog" title={title} onClick={() => setOpen(true)}>
          <Icon name="more" />
          <span className="name">還有 {rest} 個</span>
        </button>
      )}
      {open && (
        <ListDialog title={title} search={props.search} items={items} onClose={() => setOpen(false)}>
          {(item) => (
            <PlaceRow
              icon={item.icon}
              name={item.name}
              note={item.description}
              current={item.id === page}
              extra={item.count}
              onOpen={() => {
                setOpen(false);
                props.onOpen(item.id);
              }}
            />
          )}
        </ListDialog>
      )}
    </>
  );
}
