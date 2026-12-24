import { getCurrentWebview } from "@tauri-apps/api/webview";
import { type ReactNode, useEffect, useRef, useState } from "react";

/** 各頁共用的操作：執行、顯示結果，並在完成後重新載入資料。 */
export interface Actions {
  run: (task: () => Promise<string | void>) => Promise<boolean>;
  busy: boolean;
}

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
  if (projects.length === 0) return <p>目前沒有專案使用。</p>;
  return (
    <p>
      使用中的專案：{projects.join("、")}。刪除後，這些專案在下次套用時會一併移除已寫入的內容。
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

export const formatDate = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString("zh-TW", { dateStyle: "medium", timeStyle: "short" });

export const formatSize = (bytes: number) =>
  bytes < 1024 ? `${bytes} B` : bytes < 1 << 20 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / (1 << 20)).toFixed(1)} MB`;
