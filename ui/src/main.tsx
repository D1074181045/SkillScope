import { StrictMode, useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { api, type GlobalItem, type Mcp, type Project, type Skill } from "./api";
import { Icon, type IconName } from "./icons";
import { Mcps } from "./Mcps";
import { Projects } from "./Projects";
import { Settings } from "./Settings";
import { Skills } from "./Skills";
import "./style.css";
import { applyTheme, ThemeSwitch } from "./theme";
import type { Actions } from "./ui";

type Page = "projects" | "skills" | "mcps";

function App() {
  const [page, setPage] = useState<Page>("projects");
  const [data, setData] = useState<{ skills: Skill[]; mcps: Mcp[]; projects: Project[] }>();
  const [found, setFound] = useState<GlobalItem[]>([]);
  const [settings, setSettings] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; error: boolean }>();

  const reload = useCallback(async () => {
    const [skills, mcps, projects] = await Promise.all([api.skills(), api.mcps(), api.projects()]);
    setData({ skills, mcps, projects });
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

  // 偵測本機的全域項目；切回視窗時重查，才能發現剛安裝的。失敗原因會在匯入視窗中顯示。
  useEffect(() => {
    if (!data) return;
    let current = true;
    const detect = () => void api.scanGlobal().then((items) => current && setFound(items), () => {});
    detect();
    window.addEventListener("focus", detect);
    return () => {
      current = false;
      window.removeEventListener("focus", detect);
    };
  }, [data]);

  useEffect(() => {
    if (!message || message.error) return;
    const timer = setTimeout(() => setMessage(undefined), 5000);
    return () => clearTimeout(timer);
  }, [message]);

  const pages: { id: Page; label: string; icon: IconName; count?: number }[] = [
    { id: "projects", label: "專案", icon: "folder", count: data?.projects.filter((project) => !project.global).length },
    { id: "skills", label: "Skill 庫", icon: "layers", count: data?.skills.length },
    { id: "mcps", label: "MCP 庫", icon: "plug", count: data?.mcps.length },
  ];
  const actions = { run, busy, found };

  return (
    <>
      <nav>
        <h1>
          <Icon name="layers" />
          SkillScope
        </h1>
        {pages.map(({ id, label, icon, count }) => (
          <button key={id} aria-current={page === id ? "page" : undefined} onClick={() => setPage(id)}>
            <Icon name={icon} />
            <span>{label}</span>
            <span className="count">{count}</span>
          </button>
        ))}
        <button className="open-settings" onClick={() => setSettings(true)}>
          <Icon name="sliders" />
          <span>設定</span>
        </button>
        <ThemeSwitch />
      </nav>
      <main>
        {data && page === "projects" && <Projects {...data} {...actions} />}
        {data && page === "skills" && <Skills skills={data.skills} {...actions} />}
        {data && page === "mcps" && <Mcps mcps={data.mcps} {...actions} />}
      </main>
      {settings && <Settings run={run} busy={busy} onClose={() => setSettings(false)} />}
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

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
