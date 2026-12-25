import { invoke } from "@tauri-apps/api/core";

export type McpFormat = "claude" | "codex" | "antigravity" | "vibe" | "copilot" | "gemini" | "omp";
export type ItemStatus = "new" | "same" | "differs" | "invalid";
export type Transport = "stdio" | "http" | "sse";

/** 存放 MCP 的設定檔；多個 Agent 可以共用同一個。 */
export interface McpFile {
  format: McpFormat;
  path: string;
}

export interface Agent {
  key: string;
  name: string;
  global_dir: string | null;
  project_dir: string | null;
  custom: boolean;
  overridden: boolean;
  detected: boolean;
  visible: boolean;
  /** 沒有就不能在那裡管理 MCP。 */
  global_mcp: McpFile | null;
  project_mcp: McpFile | null;
  /** 會從專案的哪些設定檔讀 MCP，含自己的。 */
  project_mcp_reads: string[];
  sse: boolean;
  /** 會讀的所有資料夾，含自己的。 */
  global_reads: string[];
  project_reads: string[];
}

export interface AgentInput {
  name: string;
  global_dir: string;
  project_dir: string;
  /** 只有自訂的 Agent 能改。 */
  mcp_format: McpFormat | null;
  global_mcp: string;
  project_mcp: string;
}

export const agentName = (agents: Agent[], key: string) => agents.find((agent) => agent.key === key)?.name ?? key;

export const agentDir = (agent: Agent, global: boolean) => (global ? agent.global_dir : agent.project_dir);

export const agentReads = (agent: Agent, global: boolean) => (global ? agent.global_reads : agent.project_reads);

export const mcpFile = (agent: Agent, global: boolean) => (global ? agent.global_mcp : agent.project_mcp);

/** 全域只讀自己的設定檔。 */
export const mcpReads = (agent: Agent, global: boolean) => (global ? (agent.global_mcp ? [agent.global_mcp.path] : []) : agent.project_mcp_reads);

/** 說明項目屬於使用該資料夾或設定檔的哪些 Agent。 */
export function slotLabel(agents: Agent[], item: { kind: "skill" | "mcp"; slot: string; target: string }, global: boolean) {
  const uses = (agent: Agent) => (item.kind === "mcp" ? mcpFile(agent, global)?.path === item.target : agentDir(agent, global) === item.slot);
  const names = agents.filter((agent) => agent.visible && uses(agent)).map((agent) => agent.name);
  if (item.kind === "mcp") return `MCP · ${names.join("、") || "其他位置"}`;
  return `Skill · ${item.slot === ".agents/skills" ? "共用資料夾" : names.join("、") || "其他位置"}`;
}

export interface Skill {
  id: number;
  name: string;
  description: string;
  content_hash: string;
  updated_at: number;
  used_by: string[];
}

export interface SkillFile {
  path: string;
  size: number;
}

export interface ImportOutcome {
  name: string;
  status: "added" | "updated" | "unchanged" | "exists" | "failed";
  message: string | null;
}

export interface RepoSkill {
  path: string;
  name: string;
  description: string;
  status: ItemStatus;
  message: string | null;
}

export interface RepoScan {
  id: number;
  url: string;
  skills: RepoSkill[];
}

/** 全域或專案中尚未由 SkillScope 管理的項目。 */
export interface GlobalItem {
  key: string;
  kind: "skill" | "mcp";
  name: string;
  description: string;
  location: string;
  status: ItemStatus;
  /** 相同代表內容相同，可以一起選。 */
  content: string;
  takeover: boolean;
  message: string | null;
}

export interface KeyValue {
  key: string;
  value: string;
  secret: boolean;
}

export interface McpInput {
  name: string;
  transport: Transport;
  command: string;
  args: string[];
  env: KeyValue[];
  cwd: string;
  url: string;
  headers: KeyValue[];
}

export interface Mcp extends McpInput {
  id: number;
  asset_hash: string | null;
  asset_files: SkillFile[];
  updated_at: number;
  used_by: string[];
}

export interface SkillChoice {
  skill_id: number;
  agent: string;
}

export interface McpChoice {
  mcp_id: number;
  agent: string;
}

export interface Project {
  id: number;
  /** 使用者資料夾的全域設定，而不是一個專案。 */
  global: boolean;
  name: string;
  path: string;
  exists: boolean;
  git_exclude: boolean;
  skills: SkillChoice[];
  mcps: McpChoice[];
}

export type Action = "add" | "update" | "remove" | "unchanged" | "conflict";

export interface PlanItem {
  key: string;
  kind: "skill" | "mcp";
  slot: string;
  name: string;
  target: string;
  action: Action;
  conflict: "foreign" | "modified" | "modified_removal" | null;
  linked: boolean;
  note: string | null;
}

export interface FileError {
  target: string;
  message: string;
}

export interface Plan {
  items: PlanItem[];
  errors: FileError[];
  tracked_secrets: string[];
  git_unknown: boolean;
  secret_files: string[];
}

export type Resolution = "overwrite" | "release";

export interface ApplyOptions {
  resolutions: Record<string, Resolution>;
  allow_tracked_secrets: boolean;
}

export interface ApplyReport {
  changed: number;
  skipped: number;
  errors: FileError[];
}

export interface SkillChange {
  skills: number[];
  agents: string[];
  enabled: boolean;
  resolutions: Record<string, Resolution>;
}

export interface SkillChangeReport {
  /** 需要使用者決定的項目；有任何一項時，這次沒有做任何變更。 */
  conflicts: PlanItem[];
  report: ApplyReport;
}

export interface Preset {
  id: number;
  name: string;
  skills: number[];
}

/** 比目前新的版本。 */
export interface Update {
  version: string;
  notes: string;
  published_at: string | null;
}

export interface BackupInfo {
  id: string;
  created_at: number;
  skills: string[];
  configs: string[];
}

export interface BackupItem {
  key: string;
  kind: "skill" | "mcp";
  slot: string;
  name: string;
  target: string;
  status: "missing" | "differs" | "same" | "invalid";
  secret: boolean;
  message: string | null;
}

export interface BackupDetail {
  items: BackupItem[];
  tracked_secrets: string[];
  git_unknown: boolean;
}

export interface WebdavInfo {
  url: string;
  username: string;
  keep: number;
  auto: boolean;
  last_at: number | null;
  last_error: string | null;
}

export interface WebdavInput {
  url: string;
  username: string;
  /** `null` 代表沿用已儲存的。 */
  password: string | null;
  passphrase: string | null;
  keep: number;
  auto: boolean;
}

export interface LibraryBackup {
  id: string;
  local: boolean;
  created_at: number;
  size: number | null;
}

export interface LibraryPreview {
  id: number;
  created_at: number;
  app: string;
  skills: string[];
  mcps: string[];
  presets: string[];
  projects: { name: string; path: string; exists: boolean }[];
}

export const api = {
  skills: () => invoke<Skill[]>("list_skills"),
  importSkills: (path: string, overwrite: boolean) =>
    invoke<ImportOutcome[]>("import_skills", { path, overwrite }),
  scanRepo: (url: string) => invoke<RepoScan>("scan_repo", { url }),
  importRepo: (scanId: number, paths: string[]) =>
    invoke<ImportOutcome[]>("import_repo", { scanId, paths }),
  closeRepo: () => invoke<void>("close_repo"),
  skillFiles: (id: number) => invoke<SkillFile[]>("skill_files", { id }),
  readSkillFile: (id: number, path: string) => invoke<string>("read_skill_file", { id, path }),
  deleteSkills: (ids: number[]) => invoke<void>("delete_skills", { ids }),

  mcps: () => invoke<Mcp[]>("list_mcps"),
  parseMcp: (text: string) => invoke<McpInput[]>("parse_mcp", { text }),
  saveMcp: (id: number | null, input: McpInput) => invoke<number>("save_mcp", { id, input }),
  setMcpAsset: (id: number, path: string) => invoke<void>("set_mcp_asset", { id, path }),
  clearMcpAsset: (id: number) => invoke<void>("clear_mcp_asset", { id }),
  deleteMcp: (id: number) => invoke<void>("delete_mcp", { id }),

  projects: () => invoke<Project[]>("list_projects"),
  addProject: (path: string) => invoke<number>("add_project", { path }),
  updateProject: (project: Project) =>
    invoke<void>("update_project", {
      id: project.id,
      name: project.name,
      gitExclude: project.git_exclude,
    }),
  deleteProject: (id: number) => invoke<void>("delete_project", { id }),
  setSkills: (projectId: number, change: SkillChange) =>
    invoke<SkillChangeReport>("set_skills", { projectId, change }),
  setMcp: (projectId: number, choice: McpChoice, enabled: boolean) =>
    invoke<void>("set_mcp", { projectId, choice, enabled }),

  scanUnmanaged: (projectId: number) => invoke<GlobalItem[]>("scan_unmanaged", { projectId }),
  collect: (projectId: number, keys: string[]) => invoke<ImportOutcome[]>("collect", { projectId, keys }),

  agents: () => invoke<Agent[]>("list_agents"),
  saveAgent: (key: string | null, input: AgentInput) => invoke<string>("save_agent", { key, input }),
  showAgent: (key: string, visible: boolean) => invoke<void>("show_agent", { key, visible }),
  deleteAgent: (key: string) => invoke<void>("delete_agent", { key }),

  presets: () => invoke<Preset[]>("list_presets"),
  savePreset: (id: number | null, name: string, skills: number[]) => invoke<number>("save_preset", { id, name, skills }),
  deletePreset: (id: number) => invoke<void>("delete_preset", { id }),

  linkSkills: () => invoke<boolean>("link_skills"),
  setLinkSkills: (link: boolean) => invoke<void>("set_link_skills", { link }),

  backupsKept: () => invoke<number>("backups_kept"),
  setBackupsKept: (count: number) => invoke<void>("set_backups_kept", { count }),

  webdav: () => invoke<WebdavInfo | null>("webdav"),
  saveWebdav: (input: WebdavInput) => invoke<void>("save_webdav", { input }),
  clearWebdav: () => invoke<void>("clear_webdav"),
  testWebdav: () => invoke<void>("test_webdav"),
  backupWebdav: () => invoke<void>("backup_webdav"),
  autoWebdav: () => invoke<boolean>("auto_webdav"),
  libraryBackups: (local: boolean) => invoke<LibraryBackup[]>("library_backups", { local }),
  /** 密碼不對時為 `null`；沒有指定密碼時用已儲存的。 */
  openLibraryBackup: (local: boolean, id: string, passphrase: string | null) =>
    invoke<LibraryPreview | null>("open_library_backup", { local, id, passphrase }),
  restoreLibrary: (id: number) => invoke<void>("restore_library", { id }),
  closeLibraryBackup: () => invoke<void>("close_library_backup"),

  /** 已是最新版本時為 `null`。 */
  checkUpdate: () => invoke<Update | null>("check_update"),
  openRelease: (version: string) => invoke<void>("open_release", { version }),

  backups: (projectId: number) => invoke<BackupInfo[]>("list_backups", { projectId }),
  backupItems: (projectId: number, backup: string) =>
    invoke<BackupDetail>("backup_items", { projectId, backup }),
  restore: (projectId: number, backup: string, keys: string[], allowTrackedSecrets: boolean) =>
    invoke<ApplyReport>("restore_backup", { projectId, backup, keys, allowTrackedSecrets }),

  plan: (id: number) => invoke<Plan>("plan_project", { id }),
  apply: (id: number, options: ApplyOptions) =>
    invoke<ApplyReport>("apply_project", { id, options }),
  uninstall: (id: number) =>
    invoke<ApplyReport>("uninstall_project", {
      id,
      options: { resolutions: {}, allow_tracked_secrets: false },
    }),
};
