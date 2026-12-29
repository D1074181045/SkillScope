import { COLOR, MONO } from "./agentIcons";

const PATHS = {
  grid: "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z",
  list: "M8 6h12M8 12h12M8 18h12M4 6v.01M4 12v.01M4 18v.01",
  layers: "M12 3 21 8l-9 5-9-5zM3 12l9 5 9-5M3 16l9 5 9-5",
  folder: "M3 18V6a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z",
  upload: "M3 18V6a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1zM12 16v-5M9.5 13 12 10.5l2.5 2.5",
  plug: "M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3",
  globe: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18",
  plus: "M12 5v14M5 12h14",
  close: "M6 6l12 12M18 6 6 18",
  check: "M5 12.5l4.5 4.5L19 7.5",
  pencil: "M4 20l1-4.5L16.5 4a1.4 1.4 0 0 1 2 0L20 5.5a1.4 1.4 0 0 1 0 2L8.5 19zM14.5 6l3.5 3.5",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5",
  info: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8v.01",
  clock: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3.5 2",
  arrow: "M4 12h16M14 6l6 6-6 6",
  file: "M6 3h8l5 5v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5",
  link: "M10 14a4 4 0 0 0 5.7 0l3.5-3.5a4 4 0 0 0-5.7-5.7L12 6.3M14 10a4 4 0 0 0-5.7 0l-3.5 3.5a4 4 0 0 0 5.7 5.7L12 17.7",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l4.5 4.5",
  calendar: "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4",
  sliders: "M3 6h5M12 6h9M3 12h10M17 12h4M3 18h4M11 18h10M10 4a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM15 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM9 16a2 2 0 1 0 0 4 2 2 0 0 0 0-4z",
  braces: "M9 4H8a2 2 0 0 0-2 2v3a3 3 0 0 1-2.5 3A3 3 0 0 1 6 15v3a2 2 0 0 0 2 2h1M15 4h1a2 2 0 0 1 2 2v3a3 3 0 0 0 2.5 3A3 3 0 0 0 18 15v3a2 2 0 0 1-2 2h-1",
  eye: "M2.5 12C5 7.5 8.3 5.5 12 5.5s7 2 9.5 6.5c-2.5 4.5-5.8 6.5-9.5 6.5S5 16.5 2.5 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
  "eye-off": "M2.5 12C5 7.5 8.3 5.5 12 5.5s7 2 9.5 6.5c-2.5 4.5-5.8 6.5-9.5 6.5S5 16.5 2.5 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM4 4l16 16",
  chevron: "M6 9l6 6 6-6",
  more: "M5 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM12 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM19 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2z",
  monitor: "M3 5h18v11H3zM8 20h8M12 16v4",
  sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4",
  moon: "M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5z",
  undo: "M8 5 4 9l4 4M4 9h10a5.5 5.5 0 0 1 0 11H8",
  bookmark: "M6 4h12v17l-6-4.5L6 21z",
  download: "M12 4v11M7.5 10.5 12 15l4.5-4.5M4 19h16",
} as const;

export type IconName = keyof typeof PATHS;

/** 裝飾用圖示；含意由旁邊的文字或按鈕的 aria-label 說明。 */
export const Icon = ({ name }: { name: IconName }) => (
  <svg className="icon" viewBox="0 0 24 24" aria-hidden="true">
    <path d={PATHS[name]} />
  </svg>
);

const TILES = { skill: "layers", mcp: "plug", project: "folder", global: "globe", preset: "bookmark" } as const;

/** 帶底色的項目圖示；同一種項目共用同一個。 */
export const Tile = ({ kind, large }: { kind: keyof typeof TILES; large?: boolean }) => (
  <span className={`tile ${kind}${large ? " large" : ""}`}>
    <Icon name={TILES[kind]} />
  </span>
);

/** Agent 的圖示；完整名稱由旁邊的文字或 title 說明。自訂的 Agent 沒有圖示，用名稱開頭的字。 */
export const AgentMark = ({ id, name, mono }: { id: string; name: string; mono?: boolean }) => {
  const color = mono ? undefined : COLOR[id];
  const shape = MONO[id];
  return (
    <span className="agent-mark" aria-hidden="true">
      {color ? (
        <img src={color} alt="" draggable={false} />
      ) : shape ? (
        <svg viewBox={shape.box ?? "0 0 24 24"}>
          <path d={shape.path} fill="currentColor" fillRule="evenodd" />
        </svg>
      ) : /^[!-~]{2}/.test(name) ? (
        name.slice(0, 2)
      ) : (
        [...name][0]
      )}
    </span>
  );
};

/** 補充說明；滑鼠停留時顯示。 */
export const Info = ({ text }: { text: string }) => (
  <span className="info" role="img" aria-label={text} title={text}>
    <Icon name="info" />
  </span>
);
