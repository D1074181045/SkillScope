import { type ReactNode, useState } from "react";
import type { Preset, Project } from "./api";
import { Icon, type IconName } from "./icons";
import { type ListItem, ListDialog, PlaceRow } from "./listDialog";

/** 最多直接顯示幾個；名稱比圖示長，太多會擠成好幾行。 */
const LIMIT = 3;

interface Target extends ListItem {
  icon: IconName;
  open: () => void;
}

/** 一排可前往的標籤；超過上限的收進「…」，在視窗中列出全部。 */
function Links(props: { icon: IconName; label: string; more: string; title: string; search: string; items: Target[] }) {
  const { label, more, items } = props;
  const [open, setOpen] = useState(false);
  return (
    <Row icon={props.icon} label={label}>
      {items.slice(0, LIMIT).map((item) => (
        <button key={item.id} type="button" title={[item.name, item.description].filter(Boolean).join("：")} onClick={item.open}>
          <Icon name={item.icon} />
          <span>{item.name}</span>
        </button>
      ))}
      {items.length > LIMIT && (
        <button type="button" aria-haspopup="dialog" aria-label={more} title={more} onClick={() => setOpen(true)}>
          …
        </button>
      )}
      {open && (
        <ListDialog title={props.title} search={props.search} items={items} onClose={() => setOpen(false)}>
          {(item) => <PlaceRow icon={<Icon name={item.icon} />} name={item.name} note={item.description} onOpen={item.open} />}
        </ListDialog>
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
        description: project.global ? undefined : project.path,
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
