import { StrictMode, useCallback, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { api, type Mcp, type Project, type Skill } from "./api";
import { Mcps } from "./Mcps";
import { Projects } from "./Projects";
import { Skills } from "./Skills";
import "./style.css";
import type { Actions } from "./ui";

type Page = "projects" | "skills" | "mcps";

function App() {
  const [page, setPage] = useState<Page>("projects");
  const [data, setData] = useState<{ skills: Skill[]; mcps: Mcp[]; projects: Project[] }>();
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
  useEffect(() => {
    if (!message || message.error) return;
    const timer = setTimeout(() => setMessage(undefined), 5000);
    return () => clearTimeout(timer);
  }, [message]);

  const pages: { id: Page; label: string; count?: number }[] = [
    { id: "projects", label: "專案", count: data?.projects.length },
    { id: "skills", label: "Skill 庫", count: data?.skills.length },
    { id: "mcps", label: "MCP 庫", count: data?.mcps.length },
  ];
  const actions = { run, busy };

  return (
    <>
      <nav>
        <h1>SkillScope</h1>
        {pages.map(({ id, label, count }) => (
          <button key={id} aria-current={page === id ? "page" : undefined} onClick={() => setPage(id)}>
            <span>{label}</span>
            <span className="count">{count}</span>
          </button>
        ))}
      </nav>
      <main>
        {data && page === "projects" && <Projects {...data} {...actions} />}
        {data && page === "skills" && <Skills skills={data.skills} {...actions} />}
        {data && page === "mcps" && <Mcps mcps={data.mcps} {...actions} />}
      </main>
      {message && (
        <div className={message.error ? "toast error" : "toast"} role={message.error ? "alert" : "status"}>
          <span>{message.text}</span>
          <button aria-label="關閉訊息" onClick={() => setMessage(undefined)}>
            ✕
          </button>
        </div>
      )}
    </>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
