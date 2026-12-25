import { open } from "@tauri-apps/plugin-dialog";
import { type ReactNode, useState } from "react";
import { api, type GlobalItem, type KeyValue, type Mcp, type McpInput, type Transport, type Project } from "./api";
import { Detected } from "./GlobalImport";
import { Icon, Tile } from "./icons";
import { type Actions, Confirm, Modal, UsedBy } from "./ui";
import { Usage } from "./usage";

const TRANSPORTS: { id: Transport; label: string; note?: string }[] = [
  { id: "stdio", label: "stdio（本機程式）" },
  { id: "http", label: "HTTP（遠端）" },
  { id: "sse", label: "SSE（遠端）", note: "，Codex、Antigravity 與 Vibe 不支援" },
];

const EMPTY: McpInput = {
  name: "",
  transport: "stdio",
  command: "",
  args: [],
  env: [],
  cwd: "",
  url: "",
  headers: [],
};

interface Props extends Actions {
  mcps: Mcp[];
  projects: Project[];
  global?: Project;
  found: GlobalItem[];
  /** 前往使用某個 MCP 的位置。 */
  onOpen: (project: Project) => void;
}

export function Mcps({ mcps, projects, global, found, onOpen, run, busy }: Props) {
  const [selected, setSelected] = useState<number | "new">();
  const [pasting, setPasting] = useState(false);
  const [draft, setDraft] = useState<McpInput>(EMPTY);
  const [draftKey, setDraftKey] = useState(0);
  const current = selected === "new" ? undefined : (mcps.find((mcp) => mcp.id === selected) ?? mcps[0]);
  const creating = selected === "new" || mcps.length === 0;

  const create = (input: McpInput) => {
    setDraft(input);
    setDraftKey((key) => key + 1);
    setSelected("new");
  };

  return (
    <div className="page">
      <section className="list">
        <header>
          <h2>MCP 庫</h2>
          <div className="row">
            <button className="primary" onClick={() => create(EMPTY)}>
              <Icon name="plus" />
              新增
            </button>
            <button onClick={() => setPasting(true)}>
              <Icon name="file" />
              貼上 JSON
            </button>
          </div>
        </header>
        <Detected project={global} found={found} kind="mcp" run={run} busy={busy} />
        <ul>
          {mcps.map((mcp) => (
            <li key={mcp.id}>
              <button title={mcp.url || [mcp.command, ...mcp.args].join(" ")} aria-current={(!creating && mcp === current) || undefined} onClick={() => setSelected(mcp.id)}>
                <Tile kind="mcp" />
                <span className="label">
                  <strong>{mcp.name}</strong>
                  <small>{TRANSPORTS.find((item) => item.id === mcp.transport)?.label}</small>
                </span>
              </button>
            </li>
          ))}
        </ul>
      </section>
      <section className="detail">
        {creating ? (
          <Editor key={`new-${draftKey}`} initial={draft} run={run} busy={busy} onSaved={setSelected} />
        ) : (
          current && (
            <Editor key={current.id} initial={current} mcp={current} run={run} busy={busy} onSaved={setSelected}>
              <Usage
                name={current.name}
                projects={projects}
                used={(project) => project.mcps.some((choice) => choice.mcp_id === current.id)}
                onOpen={onOpen}
              />
            </Editor>
          )
        )}
      </section>
      {pasting && (
        <Paste
          run={run}
          busy={busy}
          onClose={() => setPasting(false)}
          onSingle={(input) => {
            setPasting(false);
            create(input);
          }}
        />
      )}
    </div>
  );
}

function Paste(props: { onClose: () => void; onSingle: (input: McpInput) => void } & Actions) {
  const [text, setText] = useState("");
  const submit = () =>
    props.run(async () => {
      const list = await api.parseMcp(text);
      // 單一項目先帶入表單供確認；多個項目直接逐一存入。
      if (list.length === 1 && list[0]) return props.onSingle(list[0]);
      const failed: string[] = [];
      for (const input of list) {
        await api.saveMcp(null, input).catch((error) => failed.push(`${input.name}：${error}`));
      }
      props.onClose();
      const summary = `新增 ${list.length - failed.length} 個 MCP`;
      if (failed.length > 0) throw `${summary}，失敗 ${failed.length} 個\n${failed.join("\n")}`;
      return summary;
    });
  return (
    <Modal
      title="貼上 MCP 設定"
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button className="primary" disabled={props.busy || !text.trim()} onClick={() => void submit()}>
            解析
          </button>
        </>
      }
    >
      <textarea
        aria-label="MCP JSON"
        rows={14}
        spellCheck={false}
        placeholder={'{\n  "mcpServers": {\n    "名稱": { "command": "npx", "args": ["-y", "套件"] }\n  }\n}'}
        value={text}
        onChange={(event) => setText(event.target.value)}
      />
    </Modal>
  );
}

function Editor(props: { initial: McpInput; mcp?: Mcp; onSaved: (id: number) => void; children?: ReactNode } & Actions) {
  const { mcp, run, busy } = props;
  const pickInput = ({ name, transport, command, args, env, cwd, url, headers }: McpInput): McpInput => ({
    name, transport, command, args, env, cwd, url, headers,
  });
  const [input, setInput] = useState(() => pickInput(props.initial));
  const [args, setArgs] = useState(props.initial.args.join("\n"));
  const [deleting, setDeleting] = useState(false);
  const set = (patch: Partial<McpInput>) => setInput((old) => ({ ...old, ...patch }));

  const save = () =>
    run(async () => {
      const lines = args.split("\n").map((line) => line.replace(/\r$/, ""));
      while (lines.at(-1) === "") lines.pop();
      const id = await api.saveMcp(mcp?.id ?? null, { ...input, args: lines });
      props.onSaved(id);
      return "已儲存";
    });

  const upload = async (directory: boolean) => {
    const path = await open({ directory, multiple: false });
    if (path && mcp) await run(() => api.setMcpAsset(mcp.id, path).then(() => "附檔已更新"));
  };

  const text = (label: string, key: "name" | "command" | "cwd", placeholder = "") => (
    <label className={key === "name" ? "half" : undefined}>
      {label}
      <input value={input[key]} placeholder={placeholder} spellCheck={false} onChange={(event) => set({ [key]: event.target.value })} />
    </label>
  );

  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <header className="heading">
        <Tile kind="mcp" large />
        <h2 className="label">{mcp ? mcp.name : "新增 MCP"}</h2>
        <div className="row">
          {mcp && (
            <button type="button" className="danger quiet" onClick={() => setDeleting(true)}>
              <Icon name="trash" />
              刪除
            </button>
          )}
          <button className="primary" disabled={busy}>
            <Icon name="check" />
            儲存
          </button>
        </div>
      </header>
      {props.children && <div className="meta">{props.children}</div>}
      <div className="fields">
        <h3 className="section">
          <Icon name="sliders" />
          基本設定
        </h3>
        {text("名稱", "name", "英數字、-、_")}
        <label className="half">
          類型
          <span className="select">
            <select value={input.transport} onChange={(event) => set({ transport: event.target.value as Transport })}>
              {TRANSPORTS.map(({ id, label, note }) => (
                <option key={id} value={id}>
                  {label}
                  {note}
                </option>
              ))}
            </select>
            <Icon name="chevron" />
          </span>
        </label>
        {input.transport === "stdio" ? (
          <>
            {text("指令", "command", "npx、uvx、node 或執行檔路徑")}
            <label>
              參數（一行一個）
              <textarea rows={4} value={args} spellCheck={false} onChange={(event) => setArgs(event.target.value)} />
            </label>
            {text("工作目錄（選填，Claude Code 不支援）", "cwd")}
            <Pairs label="環境變數" list={input.env} onChange={(env) => set({ env })} />
            <section className="card" aria-label="附檔">
              <div className="card-head">
                <Icon name="upload" />
                附檔
              </div>
              <div className="card-body">
                {mcp ? (
                  <>
                    <p>
                      {mcp.asset_files.length > 0 ? (
                        <>
                          已上傳：{mcp.asset_files.map((file) => file.path).join("、")}。以 <code>{"{{MCP_DIR}}"}</code> 代表附檔資料夾，例如{" "}
                          <code>{`{{MCP_DIR}}/${mcp.asset_files.find((file) => !file.path.endsWith("/"))?.path ?? "server.js"}`}</code>。
                        </>
                      ) : (
                        "若 MCP 是自己寫的程式，可以上傳到 SkillScope 保管。"
                      )}
                    </p>
                    <div className="row">
                      <button type="button" disabled={busy} onClick={() => void upload(true)}>
                        上傳資料夾
                      </button>
                      <button type="button" disabled={busy} onClick={() => void upload(false)}>
                        上傳檔案或 .zip
                      </button>
                      {mcp.asset_hash && (
                        <button type="button" disabled={busy} onClick={() => void run(() => api.clearMcpAsset(mcp.id))}>
                          移除附檔
                        </button>
                      )}
                    </div>
                  </>
                ) : (
                  <p>儲存後即可上傳附檔。</p>
                )}
              </div>
            </section>
          </>
        ) : (
          <>
            <label>
              URL
              <span className="with-icon">
                <Icon name="link" />
                <input value={input.url} placeholder="https://" spellCheck={false} onChange={(event) => set({ url: event.target.value })} />
              </span>
            </label>
            <Pairs label="標頭" list={input.headers} onChange={(headers) => set({ headers })} />
          </>
        )}
      </div>
      {deleting && mcp && (
        <Confirm
          title={`刪除「${mcp.name}」？`}
          action="刪除"
          busy={busy}
          onClose={() => setDeleting(false)}
          onConfirm={() => void run(() => api.deleteMcp(mcp.id))}
        >
          <UsedBy projects={mcp.used_by} />
        </Confirm>
      )}
    </form>
  );
}

function Pairs(props: { label: string; list: KeyValue[]; onChange: (list: KeyValue[]) => void }) {
  const { label, list, onChange } = props;
  const [shown, setShown] = useState<number>();
  const update = (index: number, patch: Partial<KeyValue>) =>
    onChange(list.map((pair, i) => (i === index ? { ...pair, ...patch } : pair)));
  return (
    <section className="card" aria-label={label}>
      <div className="card-head">
        <Icon name="braces" />
        {label}
        <button type="button" onClick={() => onChange([...list, { key: "", value: "", secret: false }])}>
          <Icon name="plus" />
          新增{label}
        </button>
      </div>
      {list.length > 0 && (
        <table className="pairs">
          <thead>
            <tr>
              <th scope="col">名稱</th>
              <th scope="col">值</th>
              <th scope="col">機密</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {list.map((pair, index) => (
              <tr key={index}>
                <td>
                  <input aria-label={`${label}名稱`} value={pair.key} spellCheck={false} onChange={(event) => update(index, { key: event.target.value })} />
                </td>
                <td>
                  <div className={pair.secret ? "secret" : undefined}>
                    <input
                      aria-label={`${label}值`}
                      type={pair.secret && shown !== index ? "password" : "text"}
                      autoComplete="off"
                      spellCheck={false}
                      value={pair.value}
                      onChange={(event) => update(index, { value: event.target.value })}
                    />
                    {pair.secret && (
                      <button
                        type="button"
                        className="quiet square"
                        aria-label="顯示內容"
                        aria-pressed={shown === index}
                        onClick={() => setShown(shown === index ? undefined : index)}
                      >
                        <Icon name={shown === index ? "eye" : "eye-off"} />
                      </button>
                    )}
                  </div>
                </td>
                <td>
                  <input
                    type="checkbox"
                    aria-label="機密"
                    checked={pair.secret}
                    onChange={(event) => {
                      setShown(undefined);
                      update(index, { secret: event.target.checked });
                    }}
                  />
                </td>
                <td>
                  <button
                    type="button"
                    className="quiet square"
                    aria-label={`移除${label}`}
                    onClick={() => {
                      setShown(undefined);
                      onChange(list.filter((_, i) => i !== index));
                    }}
                  >
                    <Icon name="close" />
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
