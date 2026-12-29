import { open } from "@tauri-apps/plugin-dialog";
import { type ReactNode, StrictMode, useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { type Agent, api, type Mcp, type Plan, type Preset, type Project, type Skill } from "./api";
import { useUnmanaged } from "./GlobalImport";
import { useAutoBackup } from "./autoBackup";
import logo from "./logo.png";
import { AgentMark, Icon, type IconName } from "./icons";
import { Mcps } from "./Mcps";
import { NavGroup, type NavItem } from "./navGroup";
import { pendingCount } from "./Plan";
import { Presets } from "./Presets";
import { Settings } from "./Settings";
import { useSkillChange } from "./skillChange";
import { Skills } from "./Skills";
import "./style.css";
import { applyTheme, ThemeSwitch } from "./theme";
import { TitleBar } from "./titleBar";
import { applyTray } from "./tray";
import type { Actions } from "./ui";
import { UpdateDialog, useUpdate } from "./update";
import { Workspace } from "./Workspace";

type Page = "skills" | "mcps" | "presets" | "settings" | "global" | `agent:${string}` | `project:${number}`;

interface Data {
  skills: Skill[];
  mcps: Mcp[];
  projects: Project[];
  agents: Agent[];
  presets: Preset[];
}

function App() {
  const [page, setPage] = useState<Page>("skills");
  const [presetId, setPresetId] = useState<number>();
  const [data, setData] = useState<Data>();
  const [plans, setPlans] = useState<Record<number, Plan | string>>({});
  const [busy, setBusy] = useState(false);
  // 還原後重新建立設定頁，才會讀到新的設定。
  const [restored, setRestored] = useState(0);
  const [message, setMessage] = useState<{ text: string; error: boolean }>();

  const reload = useCallback(async () => {
    const [skills, mcps, projects, agents, presets] = await Promise.all([api.skills(), api.mcps(), api.projects(), api.agents(), api.presets()]);
    setData({ skills, mcps, projects, agents, presets });
  }, []);

  const run = useCallback<Actions["run"]>(
    async (task) => {
      setBusy(true);
      try {
        const text = await task();
        setMessage(text ? { text, error: false } : undefined);
        return true;
      } catch (error) {
        setMessage({ text: String(error), error: true });
        return false;
      } finally {
        await reload().catch((error) => setMessage({ text: String(error), error: true }));
        setBusy(false);
      }
    },
    [reload],
  );

  useEffect(() => void run(async () => {}), [run]);
  useAutoBackup(useCallback((text: string) => setMessage({ text, error: true }), []));

  const update = useUpdate();

  // 每次資料更新後重新比對，讓狀態與「待套用」保持正確。
  useEffect(() => {
    if (!data) return;
    let current = true;
    for (const project of data.projects) {
      const store = (plan: Plan | string) => current && setPlans((old) => ({ ...old, [project.id]: plan }));
      api.plan(project.id).then(store, (error) => store(String(error)));
    }
    return () => void (current = false);
  }, [data]);

  useEffect(() => {
    if (!message || message.error) return;
    const timer = setTimeout(() => setMessage(undefined), 5000);
    return () => clearTimeout(timer);
  }, [message]);

  const agents = data?.agents ?? [];
  const global = data?.projects.find((project) => project.global);
  const found = useUnmanaged(global?.id, data);
  const { change, dialog } = useSkillChange(agents, run, busy);

  const add = async () => {
    const path = await open({ directory: true });
    if (path) await run(async () => setPage(`project:${await api.addProject(path)}`));
  };

  const go = (id: Page, preset?: number) => {
    setPresetId(preset);
    setPage(id);
  };
  const link = (id: Page, icon: ReactNode, label: string, count?: ReactNode) => (
    <button key={id} aria-current={page === id ? "page" : undefined} title={label} onClick={() => go(id)}>
      {icon}
      <span className="name">{label}</span>
      {count}
    </button>
  );
  const number = (value?: number) => <span className="count">{value}</span>;
  const used = (project: Project, agent?: string) =>
    new Set(project.skills.filter((choice) => !agent || choice.agent === agent).map((choice) => choice.skill_id)).size;
  const pending = (id?: number) => {
    const plan = id === undefined ? undefined : plans[id];
    const total = typeof plan === "object" ? pendingCount(plan) : 0;
    return total > 0 && <span className="badge" title={`${total} 項變更待套用`}>{total}</span>;
  };
  const group = { page, onOpen: go, link: (item: NavItem<Page>) => link(item.id, item.icon, item.name, item.count) };
  const library: { id: Page; label: string; icon: IconName; count?: number }[] = [
    { id: "skills", label: "Skill 庫", icon: "layers", count: data?.skills.length },
    { id: "mcps", label: "MCP 庫", icon: "plug", count: data?.mcps.length },
    { id: "presets", label: "Preset", icon: "bookmark", count: data?.presets.length },
  ];
  const projects = data?.projects.filter((project) => !project.global) ?? [];
  const inAgent = page.startsWith("agent:") ? agents.find((agent) => `agent:${agent.key}` === page) : undefined;
  const workspace = page === "global" || inAgent ? global : projects.find((project) => `project:${project.id}` === page);
  const actions = { run, busy };
  const openPlace = (project: Project) => setPage(project.global ? "global" : `project:${project.id}`);

  return (
    <>
      <nav>
        <h1 data-tauri-drag-region="deep">
          <img src={logo} alt="" />
          SkillScope
        </h1>
        <div className="nav-scroll">
          {library.map(({ id, label, icon, count }) => link(id, <Icon name={icon} />, label, number(count)))}
          {global && (
            <>
              <h2>全域</h2>
              {link("global", <Icon name="globe" />, "所有 Agent", pending(global.id) || number(used(global)))}
              <NavGroup
                items={agents
                  .filter((agent) => agent.visible && (agent.global_dir || agent.global_mcp))
                  .map((agent) => ({
                    id: `agent:${agent.key}` as const,
                    icon: <AgentMark id={agent.key} name={agent.name} />,
                    name: agent.name,
                    count: number(used(global, agent.key)),
                  }))}
                title="全域的所有 Agent"
                search="搜尋 Agent"
                {...group}
              />
            </>
          )}
          <h2>專案</h2>
          <NavGroup
            items={projects.map((project) => {
              const waiting = pending(project.id);
              return {
                id: `project:${project.id}` as const,
                icon: <Icon name="folder" />,
                name: project.name,
                // 專案可能同名，要靠路徑分辨。
                description: project.path,
                count: waiting || number(used(project)),
                pinned: !!waiting,
              };
            })}
            title="所有專案"
            search="搜尋名稱或路徑"
            {...group}
          />
          <button disabled={busy} onClick={() => void add()}>
            <Icon name="plus" />
            <span className="name">加入專案資料夾</span>
          </button>
        </div>
        {update.available && (
          <button className="update" title={`有新版本 ${update.available.version}`} onClick={() => update.setOpen(true)}>
            <Icon name="download" />
            <span className="name">有新版本 {update.available.version}</span>
          </button>
        )}
        {link("settings", <Icon name="sliders" />, "設定")}
        <ThemeSwitch />
      </nav>
      <main>
        {data && page === "skills" && <Skills {...data} global={global} found={found} change={change} onOpen={openPlace} onOpenPreset={(preset) => go("presets", preset.id)} {...actions} />}
        {data && page === "mcps" && <Mcps {...data} global={global} found={found} onOpen={openPlace} {...actions} />}
        {data && page === "presets" && <Presets {...data} initial={presetId} {...actions} />}
        {data && page === "settings" && <Settings key={restored} agents={agents} update={update} onRestored={() => setRestored((count) => count + 1)} {...actions} />}
        {data && workspace && (
          <Workspace
            key={page}
            {...data}
            project={workspace}
            agent={inAgent}
            global={workspace.global ? undefined : global}
            found={found}
            plan={plans[workspace.id]}
            change={change}
            onRemoved={() => setPage("global")}
            {...actions}
          />
        )}
      </main>
      <TitleBar />
      {dialog}
      <UpdateDialog update={update} {...actions} />
      {message && <Toast key={message.text} {...message} onClose={() => setMessage(undefined)} />}
    </>
  );
}

/** 用 popover 顯示在最上層，才不會被開啟中的對話框蓋住。 */
function Toast({ text, error, onClose }: { text: string; error: boolean; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => ref.current?.showPopover(), []);
  return (
    <div ref={ref} popover="manual" className={error ? "toast error" : "toast"} role={error ? "alert" : "status"}>
      <span>{text}</span>
      <button aria-label="關閉訊息" onClick={onClose}>
        <Icon name="close" />
      </button>
    </div>
  );
}

// 先套用再顯示畫面，避免開啟時閃過另一種配色。
applyTheme();
applyTray();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
