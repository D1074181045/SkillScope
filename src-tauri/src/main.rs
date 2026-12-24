#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;

use skillscope_core::*;
use tauri::{Manager, State};

type Reply<T> = std::result::Result<T, String>;

/// 每個指令都只轉呼叫 core；`(async)` 讓檔案操作不佔用視窗執行緒。
macro_rules! commands {
    ($($name:ident($($arg:ident: $type:ty),*) -> $out:ty = |$app:ident| $body:expr;)+) => {
        $(
            #[tauri::command(async)]
            fn $name(state: State<'_, App>, $($arg: $type),*) -> Reply<$out> {
                let $app: &App = &state;
                $body.map_err(|error: Error| error.to_string())
            }
        )+
        fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$($name),+]
        }
    };
}

commands! {
    list_skills() -> Vec<Skill> = |app| app.skills();
    import_skills(path: String, overwrite: bool) -> Vec<ImportOutcome> =
        |app| app.import_skills(Path::new(&path), overwrite);
    scan_repo(url: String) -> RepoScan = |app| app.scan_repo(&url);
    import_repo(scan_id: u64, paths: Vec<String>) -> Vec<ImportOutcome> =
        |app| app.import_repo(scan_id, &paths);
    close_repo() -> () = |app| {
        app.close_repo();
        Ok(())
    };
    skill_files(id: i64) -> Vec<SkillFile> = |app| app.skill_files(id);
    read_skill_file(id: i64, path: String) -> String = |app| app.read_skill_file(id, &path);
    delete_skill(id: i64) -> () = |app| app.delete_skill(id);

    list_mcps() -> Vec<Mcp> = |app| app.mcps();
    parse_mcp(text: String) -> Vec<McpInput> = |_app| parse_mcp_json(&text);
    save_mcp(id: Option<i64>, input: McpInput) -> i64 = |app| app.save_mcp(id, input);
    set_mcp_asset(id: i64, path: String) -> () = |app| app.set_mcp_asset(id, Path::new(&path));
    clear_mcp_asset(id: i64) -> () = |app| app.clear_mcp_asset(id);
    delete_mcp(id: i64) -> () = |app| app.delete_mcp(id);

    list_projects() -> Vec<Project> = |app| app.projects();
    add_project(path: String, tools: Vec<Tool>) -> i64 =
        |app| app.add_project(Path::new(&path), &tools);
    update_project(id: i64, name: String, tools: Vec<Tool>, git_exclude: bool) -> () =
        |app| app.update_project(id, &name, &tools, git_exclude);
    delete_project(id: i64) -> () = |app| app.delete_project(id);
    set_skill(project_id: i64, choice: SkillChoice, enabled: bool) -> () =
        |app| app.set_skill(project_id, choice, enabled);
    set_mcp(project_id: i64, choice: McpChoice, enabled: bool) -> () =
        |app| app.set_mcp(project_id, choice, enabled);

    scan_global() -> Vec<GlobalItem> = |app| app.scan_global();
    collect_global(keys: Vec<String>) -> Vec<ImportOutcome> = |app| app.collect_global(&keys);

    backups_kept() -> u32 = |app| app.backups_kept();
    set_backups_kept(count: u32) -> () = |app| app.set_backups_kept(count);

    list_backups(project_id: i64) -> Vec<BackupInfo> = |app| app.backups(project_id);
    backup_items(project_id: i64, backup: String) -> BackupDetail =
        |app| app.backup_items(project_id, &backup);
    restore_backup(
        project_id: i64,
        backup: String,
        keys: Vec<String>,
        allow_tracked_secrets: bool
    ) -> ApplyReport =
        |app| app.restore(project_id, &backup, &keys, allow_tracked_secrets);

    plan_project(id: i64) -> Plan = |app| app.plan(id);
    apply_project(id: i64, options: ApplyOptions) -> ApplyReport = |app| app.apply(id, &options);
    uninstall_project(id: i64, options: ApplyOptions) -> ApplyReport =
        |app| app.uninstall(id, &options);
}

fn main() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|tauri| {
            let app = App::default_dir()
                .and_then(|dir| App::open(&dir, App::default_home().as_deref()))?;
            tauri.manage(app);
            Ok(())
        })
        .invoke_handler(handler())
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("SkillScope 無法啟動：{error}");
        std::process::exit(1);
    }
}
