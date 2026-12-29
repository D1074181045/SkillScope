import { getCurrentWebview } from "@tauri-apps/api/webview";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { TitleBar } from "./titleBar";

/** 各頁共用的操作：執行、顯示結果，並在完成後重新載入資料。 */
export interface Actions {
  run: (task: () => Promise<string | void>) => Promise<boolean>;
  busy: boolean;
}

/** 依名稱與描述搜尋。 */
export const matches = (item: { name: string; description?: string }, query: string) =>
  `${item.name} ${item.description ?? ""}`.toLowerCase().includes(query.trim().toLowerCase());

export function Modal(props: {
  title: string;
  wide?: boolean;
  onClose: () => void;
  children: ReactNode;
  footer: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog
      ref={ref}
      className={props.wide ? "wide" : undefined}
      aria-label={props.title}
      onCancel={(event) => {
        event.preventDefault();
        props.onClose();
      }}
    >
      <h2>{props.title}</h2>
      <div className="modal-body">{props.children}</div>
      <footer>{props.footer}</footer>
      {/* 開著對話框時，外面的標題列無法操作；少了這個就不能移動或關閉視窗。 */}
      <TitleBar />
    </dialog>
  );
}

export function Confirm(props: {
  title: string;
  action: string;
  busy: boolean;
  onClose: () => void;
  onConfirm: () => void;
  children: ReactNode;
}) {
  return (
    <Modal
      title={props.title}
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button className="danger" disabled={props.busy} onClick={props.onConfirm}>
            {props.action}
          </button>
        </>
      }
    >
      {props.children}
    </Modal>
  );
}

export function UsedBy({ projects }: { projects: string[] }) {
  if (projects.length === 0) return <p>目前沒有任何地方使用。</p>;
  return (
    <p>
      使用中的位置：{projects.join("、")}。刪除後，已寫入的內容會列為「待套用」，到這些頁面套用時才移除。
    </p>
  );
}

/** 視窗拖放；回傳目前是否有檔案懸停。 */
export function useFileDrop(onDrop: (paths: string[]) => void) {
  const [over, setOver] = useState(false);
  const handler = useRef(onDrop);
  handler.current = onDrop;
  useEffect(() => {
    const unlisten = getCurrentWebview().onDragDropEvent(({ payload }) => {
      setOver(payload.type === "enter" || payload.type === "over");
      if (payload.type === "drop") handler.current(payload.paths);
    });
    return () => void unlisten.then((stop) => stop());
  }, []);
  return over;
}

export const formatDate = (seconds: number) => new Date(seconds * 1000).toLocaleDateString("zh-TW");

export const formatTime = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString("zh-TW", { dateStyle: "short", timeStyle: "medium" });

export const formatSize = (bytes: number) =>
  bytes < 1024 ? `${bytes} B` : bytes < 1 << 20 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / (1 << 20)).toFixed(1)} MB`;
