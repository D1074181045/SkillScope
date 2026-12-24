import { useEffect, useState } from "react";
import { api } from "./api";
import { type Actions, Modal } from "./ui";

export function Settings({ run, busy, onClose }: Actions & { onClose: () => void }) {
  const [count, setCount] = useState("");
  const [error, setError] = useState<string>();
  useEffect(() => {
    api.backupsKept().then((value) => setCount(String(value)), (error) => setError(String(error)));
  }, []);
  const value = Number(count);
  const valid = Number.isInteger(value) && value >= 1 && value <= 100;

  const save = async () => {
    const saved = await run(async () => {
      await api.setBackupsKept(value);
      return "已儲存設定";
    });
    if (saved) onClose();
  };

  return (
    <Modal
      title="設定"
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          <button className="primary" disabled={busy || !valid} onClick={() => void save()}>
            儲存
          </button>
        </>
      }
    >
      <label className="row spread">
        每個專案保留的備份次數
        <input
          type="number"
          min={1}
          max={100}
          value={count}
          aria-describedby="backups-hint"
          onChange={(event) => setCount(event.target.value)}
        />
      </label>
      <p className="hint" id="backups-hint">
        可填 1 到 100，「全域」也算一個專案。套用時若移除或覆蓋了內容，就會產生一次備份。
        調低後不會立刻刪除，之後每次產生備份時最多清掉 2 份最舊的，刪除後無法復原。
      </p>
      {error && <p className="notice error">{error}</p>}
    </Modal>
  );
}
