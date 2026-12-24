import { invoke } from "@tauri-apps/api/core";

export type Tool = "claude" | "codex" | "antigravity" | "vibe";
export type SkillGroup = "claude" | "agents" | "antigravity";
export type ItemStatus = "new" | "same" | "differs" | "invalid";
export type Transport = "stdio" | "http" | "sse";

export const TOOLS: { id: Tool; label: string }[] = [
  { id: "claude", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "antigravity", label: "Antigravity" },
  { id: "vibe", label: "Vibe" },
];

export const toolLabel = (id: string) => TOOLS.find((tool) => tool.id === id)?.label ?? id;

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

/** 尚未由 SkillScope 管理的全域項目。 */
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
  group: SkillGroup;
}

export interface McpChoice {
  mcp_id: number;
  tool: Tool;
}

export interface Project {
  id: number;
  /** 使用者資料夾的全域設定，而不是一個專案。 */
  global: boolean;
  name: string;
  path: string;
  exists: boolean;
  git_exclude: boolean;
  tools: Tool[];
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

/** 工具讀取哪一組 Skill：專案內三個工具共用，全域的 Antigravity 則分開。 */
export const skillGroup = (tool: Tool, global: boolean): SkillGroup =>
  tool === "claude" ? "claude" : global && tool === "antigravity" ? "antigravity" : "agents";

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
  deleteSkill: (id: number) => invoke<void>("delete_skill", { id }),

  mcps: () => invoke<Mcp[]>("list_mcps"),
  parseMcp: (text: string) => invoke<McpInput[]>("parse_mcp", { text }),
  saveMcp: (id: number | null, input: McpInput) => invoke<number>("save_mcp", { id, input }),
  setMcpAsset: (id: number, path: string) => invoke<void>("set_mcp_asset", { id, path }),
  clearMcpAsset: (id: number) => invoke<void>("clear_mcp_asset", { id }),
  deleteMcp: (id: number) => invoke<void>("delete_mcp", { id }),

  projects: () => invoke<Project[]>("list_projects"),
  addProject: (path: string, tools: Tool[]) => invoke<number>("add_project", { path, tools }),
  updateProject: (project: Project) =>
    invoke<void>("update_project", {
      id: project.id,
      name: project.name,
      tools: project.tools,
      gitExclude: project.git_exclude,
    }),
  deleteProject: (id: number) => invoke<void>("delete_project", { id }),
  setSkill: (projectId: number, choice: SkillChoice, enabled: boolean) =>
    invoke<void>("set_skill", { projectId, choice, enabled }),
  setMcp: (projectId: number, choice: McpChoice, enabled: boolean) =>
    invoke<void>("set_mcp", { projectId, choice, enabled }),

  scanGlobal: () => invoke<GlobalItem[]>("scan_global"),
  collectGlobal: (keys: string[]) => invoke<ImportOutcome[]>("collect_global", { keys }),

  backupsKept: () => invoke<number>("backups_kept"),
  setBackupsKept: (count: number) => invoke<void>("set_backups_kept", { count }),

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
