# SkillScope

集中保管 Skill 與 MCP，再依專案、依工具決定要啟用哪些。支援 Claude Code、Codex、Antigravity 與 Mistral Vibe，可在 Windows 與 macOS 執行。

設計細節見 [docs/SPEC.md](docs/SPEC.md)。

## 使用方式

1. 在「Skill 庫」與「MCP 庫」上傳內容。Skill 也可以貼上 GitHub 網址，再勾選要加入的項目。
   - 程式會偵測本機已有的全域 Skill 與 MCP 並提示匯入；也可以隨時在「專案 → 全域」按「匯入本機項目」。
2. 在「專案」加入資料夾，勾選使用的工具，以及要啟用的 Skill 與 MCP。
3. 按「預覽並套用」，確認後才會寫入專案。

金鑰以明文存在本機的 SQLite，套用時也以明文寫入專案的設定檔，預設會排除在 Git 之外。

## 開發

需要 Rust、Node.js 24；Windows 另需 Visual Studio C++ 建置工具，macOS 需要 Xcode Command Line Tools。

```
cd ui
npm install
npm run tauri -- dev      # 開發模式
npm run tauri -- build    # 產生執行檔與安裝檔
cargo test                # 在專案根目錄執行
```

設定環境變數 `SKILLSCOPE_DATA_DIR` 可改用其他資料夾，避免測試時動到正式資料。

## 發佈

1. 更新 `Cargo.toml` 的 `version`。
2. 推送相同版本的標籤，例如 `v0.1.0`。
3. GitHub Actions 會建置 Windows 與 macOS 版本，並建立 Release 草稿。

也可以在 Actions 頁面手動執行 Release，只取得建置結果。

執行檔沒有簽章：Windows 可能出現 SmartScreen 警告；macOS 首次開啟會被阻擋，需到「系統設定 → 隱私權與安全性」允許。
