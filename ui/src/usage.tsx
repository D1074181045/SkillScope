import { type ReactNode, useState } from "react";
import { createPortal } from "react-dom";
import type { Preset, Project } from "./api";
import { Icon, type IconName } from "./icons";
import { matches, Modal } from "./ui";

/** 最多直接顯示幾個；名稱比圖示長，太多會擠成好幾行。 */
const LIMIT = 3;
/** 超過這個數量才顯示搜尋框。 */
const SEARCH_OVER = 10;

interface Target {
  id: number;
  icon: IconName;
  name: string;
  /** 視窗中名稱下方的說明。 */
  note?: string;
  open: () => void;
}

/** 一排可前往的標籤；超過上限的收進「…」，在視窗中列出全部。 */
function Links(props: { icon: IconName; label: string; more: string; title: string; search: string; items: Target[] }) {
  const { label, more, items } = props;
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  return (
    <Row icon={props.icon} label={label}>
      {items.slice(0, LIMIT).map((item) => (
        <button key={item.id} type="button" title={[item.name, item.note].filter(Boolean).join("：")} onClick={item.open}>
          <Icon name={item.icon} />
          <span>{item.name}</span>
        </button>
      ))}
      {items.length > LIMIT && (
        <button type="button" aria-haspopup="dialog" aria-label={more} title={more} onClick={() => setOpen(true)}>
          …
        </button>
      )}
      {/* MCP 的詳細頁是表單；視窗留在裡面時，在搜尋框按 Enter 會變成儲存。 */}
      {open &&
        createPortal(
          <Modal
            title={props.title}
            onClose={() => setOpen(false)}
            footer={
              <button type="button" className="primary" onClick={() => setOpen(false)}>
                關閉
              </button>
            }
          >
            {items.length > SEARCH_OVER && (
              <div className="with-icon">
                <Icon name="search" />
                <input type="search" aria-label={props.search} placeholder={props.search} value={query} onChange={(event) => setQuery(event.target.value)} />
              </div>
            )}
            <ul className="places">
              {items
                .filter((item) => matches({ name: item.name, description: item.note }, query))
                .map((item) => (
                  <li key={item.id}>
                    <button type="button" onClick={item.open}>
                      <Icon name={item.icon} />
                      <span className="label">
                        <strong>{item.name}</strong>
                        {item.note && <small>{item.note}</small>}
                      </span>
                    </button>
                  </li>
                ))}
            </ul>
          </Modal>,
          document.body,
        )}
    </Row>
  );
}

const Row = ({ icon, label, children }: { icon: IconName; label: string; children?: ReactNode }) => (
  <span className="usage" role="group" aria-label={label}>
    <Icon name={icon} />
    {label}
    {children}
  </span>
);

/** 列出使用這個 Skill 或 MCP 的位置，點一下前往該頁。 */
export function Usage(props: { name: string; projects: Project[]; used: (project: Project) => boolean; onOpen: (project: Project) => void }) {
  // 全域影響所有專案，固定排第一；其餘維持側邊欄的順序。
  const places = props.projects.filter(props.used).sort((a, b) => Number(b.global) - Number(a.global));
  if (places.length === 0) return <Row icon="folder" label="尚未使用" />;
  return (
    <Links
      icon="folder"
      label="使用於"
      more={`共用於 ${places.length} 個位置`}
      title={`「${props.name}」使用於 ${places.length} 個位置`}
      search="搜尋名稱或路徑"
      items={places.map((project) => ({
        id: project.id,
        icon: project.global ? "globe" : "folder",
        name: project.name,
        // 專案可能同名，要靠路徑分辨；全域只有一個，不必顯示。
        note: project.global ? undefined : project.path,
        open: () => props.onOpen(project),
      }))}
    />
  );
}

/** 列出包含這個 Skill 的 Preset，點一下前往；沒有時不佔位置。 */
export function InPresets({ name, presets, onOpen }: { name: string; presets: Preset[]; onOpen: (preset: Preset) => void }) {
  if (presets.length === 0) return null;
  return (
    <Links
      icon="bookmark"
      label="Preset"
      more={`共在 ${presets.length} 個 Preset 中`}
      title={`「${name}」在 ${presets.length} 個 Preset 中`}
      search="搜尋 Preset"
      items={presets.map((preset) => ({ id: preset.id, icon: "bookmark", name: preset.name, open: () => onOpen(preset) }))}
    />
  );
}
