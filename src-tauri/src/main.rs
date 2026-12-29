#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;

use std::path::Path;

use skillscope_core::*;
use tauri::{Manager, State, WebviewWindowBuilder};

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
            tauri::generate_handler![tray::set_tray, $($name),+]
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
    delete_skills(ids: Vec<i64>) -> () = |app| app.delete_skills(&ids);

    list_mcps() -> Vec<Mcp> = |app| app.mcps();
    parse_mcp(text: String) -> Vec<McpInput> = |_app| parse_mcp_json(&text);
    save_mcp(id: Option<i64>, input: McpInput) -> i64 = |app| app.save_mcp(id, input);
    set_mcp_asset(id: i64, path: String) -> () = |app| app.set_mcp_asset(id, Path::new(&path));
    clear_mcp_asset(id: i64) -> () = |app| app.clear_mcp_asset(id);
    delete_mcp(id: i64) -> () = |app| app.delete_mcp(id);

    list_projects() -> Vec<Project> = |app| app.projects();
    add_project(path: String) -> i64 = |app| app.add_project(Path::new(&path));
    update_project(id: i64, name: String, git_exclude: bool) -> () =
        |app| app.update_project(id, &name, git_exclude);
    delete_project(id: i64) -> () = |app| app.delete_project(id);
    set_skills(project_id: i64, change: SkillChange) -> SkillChangeReport =
        |app| app.set_skills(project_id, &change);
    set_mcp(project_id: i64, choice: McpChoice, enabled: bool) -> () =
        |app| app.set_mcp(project_id, &choice, enabled);

    scan_unmanaged(project_id: i64) -> Vec<GlobalItem> = |app| app.scan_unmanaged(project_id);
    collect(project_id: i64, keys: Vec<String>) -> Vec<ImportOutcome> =
        |app| app.collect(project_id, &keys);

    list_agents() -> Vec<Agent> = |app| app.agents();
    save_agent(key: Option<String>, input: AgentInput) -> String =
        |app| app.save_agent(key.as_deref(), &input);
    show_agent(key: String, visible: bool) -> () = |app| app.show_agent(&key, visible);
    delete_agent(key: String) -> () = |app| app.delete_agent(&key);

    list_presets() -> Vec<Preset> = |app| app.presets();
    save_preset(id: Option<i64>, name: String, skills: Vec<i64>) -> i64 =
        |app| app.save_preset(id, &name, &skills);
    delete_preset(id: i64) -> () = |app| app.delete_preset(id);

    link_skills() -> bool = |app| app.link_skills();
    set_link_skills(link: bool) -> () = |app| app.set_link_skills(link);

    backups_kept() -> u32 = |app| app.backups_kept();
    set_backups_kept(count: u32) -> () = |app| app.set_backups_kept(count);

    webdav() -> Option<WebdavInfo> = |app| app.webdav();
    save_webdav(input: WebdavInput) -> () = |app| app.save_webdav(input);
    clear_webdav() -> () = |app| app.clear_webdav();
    test_webdav() -> () = |app| app.test_webdav();
    backup_webdav() -> () = |app| app.backup_webdav();
    auto_webdav() -> bool = |app| app.auto_webdav();
    library_backups(local: bool) -> Vec<LibraryBackup> = |app| app.library_backups(local);
    open_library_backup(
        local: bool,
        id: String,
        passphrase: Option<String>
    ) -> Option<LibraryPreview> =
        |app| app.open_library_backup(local, &id, passphrase.as_deref());
    restore_library(id: u64) -> () = |app| app.restore_library(id);
    close_library_backup() -> () = |app| {
        app.close_library_backup();
        Ok(())
    };

    check_update() -> Option<Update> = |_app| skillscope_core::check_update();
    open_release(version: String) -> () = |_app| {
        // 只開啟自己的發布頁；網址由 core 組成，介面不能指定。
        release_page(&version).and_then(|url| {
            open::that_detached(url)
                .map_err(|_| Error::Invalid("無法開啟瀏覽器，請自行前往 GitHub 的發布頁".into()))
        })
    };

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
    let mut builder = tauri::Builder::default();
    // 視窗可能藏在系統匣，再開一次時要叫出原本的，不要開第二個。
    // 指定了資料夾代表在測試，不可和正在使用的那個互相影響。
    if std::env::var_os("SKILLSCOPE_DATA_DIR").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            tray::show(app)
        }));
    }
    let result = builder
        .plugin(tauri_plugin_dialog::init())
        .manage(tray::Hide::default())
        .on_window_event(tray::on_window_event)
        .setup(|tauri| {
            let app = App::default_dir()
                .and_then(|dir| App::open(&dir, App::default_home().as_deref()))?;
            tauri.manage(app);
            // 標題列由畫面自己畫。macOS 要保留外框，才有系統的紅綠燈按鈕，
            // 所以不能寫在共用的設定檔，改在這裡建立視窗。
            let config = &tauri.config().app.windows[0];
            WebviewWindowBuilder::from_config(tauri.handle(), config)?
                .decorations(cfg!(target_os = "macos"))
                .build()?;
            Ok(())
        })
        .invoke_handler(handler())
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|_app, _event| {
            // 視窗藏起來時，按 Dock 圖示要能叫回來。
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                tray::show(_app);
            }
        }),
        Err(error) => {
            eprintln!("SkillScope 無法啟動：{error}");
            std::process::exit(1);
        }
    }
}
