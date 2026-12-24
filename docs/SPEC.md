# SkillScope 規格 v1

單機桌面程式：集中保管 Skill 與 MCP，再依專案、依工具決定要啟用哪些。

## 1. 已確認的決策

| 項目 | 決定 |
|---|---|
| 使用範圍 | 單機個人使用，沒有伺服器與帳號 |
| 平台 | Windows、macOS |
| 技術 | Rust + Tauri 2，介面用 HTML / TypeScript |
| 資料庫 | SQLite |
| 支援工具 | Claude Code、Codex、Antigravity、Mistral Vibe |
| MCP 內容 | 設定為主，可選擇附上程式檔 |
| Skill 部署 | 複製到專案 |
| 啟用粒度 | 專案 × 工具 矩陣，另有套用到所有專案的「全域」 |
| 金鑰 | 直接存 SQLite（明文） |
| 建置 | GitHub Actions 產生 Windows、macOS 執行檔 |

## 2. 各工具的寫入位置

| 工具 | Skill | MCP 設定檔 | MCP 寫法 |
|---|---|---|---|
| Claude Code | `.claude/skills/<名稱>/` | `.mcp.json` | `mcpServers.<名稱>`；遠端需寫 `type` |
| Codex | `.agents/skills/<名稱>/` | `.codex/config.toml` | `[mcp_servers.<名稱>]`；標頭用 `http_headers` |
| Antigravity | `.agents/skills/<名稱>/` | `.agents/mcp_config.json` | `mcpServers.<名稱>`；遠端用 `serverUrl` |
| Vibe | `.agents/skills/<名稱>/` | `.vibe/config.toml` | `[[mcp_servers]]` 陣列，含 `name`、`transport` |

由此產生的限制：

- **Skill 只有兩個開關**：「Claude Code」與「Codex + Antigravity + Vibe」。後三者讀同一個資料夾。
- **MCP 有四個獨立開關**，每個工具一個。
- **SSE 只有 Claude Code 能用**。Codex、Antigravity、Vibe 不支援，矩陣中會停用該格並說明原因。
- **專案需先被信任**：Codex 與 Vibe 只讀取受信任專案的設定；Claude Code 首次使用 `.mcp.json` 會要求核准。本程式只提示，不代為修改信任設定。
- Vibe 的 `command` 若是字串會依空白切開，因此一律寫成陣列，避免路徑含空白時出錯。

### 2.1 全域位置

以下路徑都在使用者資料夾之下。

| 工具 | Skill | MCP 設定檔 | 同名時使用 |
|---|---|---|---|
| Claude Code | `.claude/skills` | `.claude.json` | Skill 用全域、MCP 用專案 |
| Codex | `.agents/skills` | `.codex/config.toml` | MCP 用專案；Skill 未查到 |
| Antigravity | `.gemini/config/skills` | `.gemini/config/mcp_config.json` | 未查到 |
| Vibe | `.agents/skills` | `.vibe/config.toml` | 都用專案 |

- 全域的 Skill 有三個開關，因為 Antigravity 使用自己的資料夾。Codex 與 Vibe 仍共用一個。
- Codex 另外會讀 `.codex/skills`，Vibe 另外會讀 `.vibe/skills`。本程式不寫入這兩處；有同名 Skill 時在預覽中提醒。
- 只支援預設位置，不處理 `CLAUDE_CONFIG_DIR`、`CODEX_HOME` 等自訂路徑。

## 3. 功能

### 3.1 Skill 庫

- 上傳：資料夾、`.zip`、單一 `SKILL.md`，支援拖放。
- 從網址加入：貼上儲存庫網址，列出其中所有 Skill，再勾選要加入的項目。
  - 接受 `owner/repo`、GitHub 網址，以及指向分支或子資料夾的網址；GitLab 與 Gitea 也適用。
  - 程式以 HTTPS 取得儲存庫的壓縮檔並留在記憶體，只有勾選的 Skill 會寫入硬碟，不需安裝 Git。
  - 列表會標示庫中已有、會覆蓋、無法使用的項目；同名的只能選一個。
  - 只支援公開的儲存庫，不處理帳號與權杖。壓縮檔上限 200 MB。
- 檢查：必須有 `SKILL.md`，且 frontmatter 有 `name` 與 `description`（Codex 兩者皆必填）。
- 可檢視內容、重新上傳覆蓋、刪除。刪除前列出正在使用的專案。

### 3.2 MCP 庫

- 類型：stdio、HTTP、SSE。
- 新增方式：填表單，或貼上現成的 `mcpServers` JSON 自動解析。
- 附檔：可上傳檔案、資料夾或 `.zip`。附檔留在程式的儲存庫，不複製到專案；設定中以 `{{MCP_DIR}}` 代表其路徑，套用時換成絕對路徑。
- 環境變數與標頭可標記為「機密」，畫面上預設遮蔽。
- 上傳與套用都不會執行 MCP 程式。

### 3.3 專案

- 選擇資料夾加入，並勾選該專案使用的工具。
- 以矩陣勾選 Skill 與 MCP，按「套用」後才寫入。
- 套用前顯示預覽：將新增、更新、移除哪些項目。
- 庫中的項目更新後，相關專案顯示「待同步」。

### 3.4 全域

- 固定在專案清單最上方，不能移除或改名；勾選、預覽、套用的方式與專案相同。
- 全域啟用後對所有專案生效，不能只在某個專案關閉。專案矩陣會標示「全域」與同名時使用的版本。
- 自動偵測：啟動、切回視窗與資料變更時，檢查本機是否有庫中還沒有的全域 Skill 與 MCP。有的話在三個頁面提示，可直接選擇匯入，或選「不再提示」；之後出現新的項目才會再提示。
- 匯入本機項目：列出使用者資料夾中尚未管理的 Skill 與 MCP，勾選後加入庫中並接手管理。
  - 這一步只讀取，不改動原本的檔案。
  - 同名但內容不同的只能選一個版本；其餘維持原狀，之後要套用時列為衝突。
  - 連結、已停用、名稱不合規則的項目不處理。`.codex/skills` 與 `.vibe/skills` 只複製進庫。
  - MCP 中本程式不管理的欄位（例如 `env_vars`、`startup_timeout_sec`）會另外記下，寫入時原樣保留。取消勾選後就不再保留。

### 3.5 主題

- 側邊欄下方可選「跟隨系統」「淺色」「深色」，預設跟隨系統；選擇會記住，視窗標題列一起切換。

### 3.6 備份保留次數

- 側邊欄的「設定」可調整每個專案保留幾次備份，範圍 1 到 100，預設 20；「全域」也算一個專案。
- 只在產生新備份時清理，從最舊的開始，每次最多清 2 份；調低後會逐次降到設定值。

### 3.7 還原備份

- 專案與「全域」都有「還原」：選一次備份，勾選要還原的 Skill 與 MCP。每個項目會標示目前沒有、內容不同、相同或無法還原。
- 還原前先把目前的內容另外備份；原本的備份保留不動，也不會在這次被清理。
- MCP 以單一項目還原，不整份覆蓋設定檔，因此備份之後加入的其他設定不受影響。
- 不改變勾選，也不改部署紀錄。還原的內容若與勾選的不同，之後套用時依第 4 節列為更新或衝突。
- 還原可能含金鑰的 MCP 時，若設定檔已被 Git 追蹤，需要先確認。還原不會更新 `.git/info/exclude`。
- 無法還原：備份中是連結的 Skill。複製時略過 `.git` 與 `__pycache__` 等不屬於內容的資料夾。

## 4. 套用規則

核心原則：**只動自己寫入的東西**。

1. 每次寫入都記錄位置與內容雜湊值。
2. 設定檔只增修自己管理的項目，其他設定、順序與 TOML 註解保持原樣。
3. 遇到同名但不是本程式寫入的項目，列為衝突，由使用者選擇略過或接管。
4. 已寫入的內容若被手動改過，先提醒，不直接覆蓋或刪除。
5. 設定檔無法解析時停止處理該檔，不重寫。
6. 先寫暫存檔再取代；覆蓋既有設定檔前先備份到程式資料夾。
7. 移除或更新 Skill 時，舊的資料夾整個搬進備份，不逐檔刪除；搬不動就回報錯誤並保持原狀。
8. 取消啟用時，只移除自己寫入的項目。

全域另有以下規則，因為工具可能同時在改寫同一個檔案，`~/.claude.json` 還存有 Claude Code 自己的狀態：

- 寫入前重新讀檔並核對，取代前再確認內容沒變；期間被改過就重試，或停止並回報。
- `mcpServers` 以外的 JSON 內容保留原文，不重新序列化。
- 寫入 `~/.claude.json` 半秒後再檢查一次；若被蓋掉，提示關閉 Claude Code 後重新套用。這能降低風險，但無法完全排除兩邊同時寫入。
- 只備份被取代的項目，不複製整個設定檔。
- 不刪除設定檔與上層資料夾，即使內容已清空。

## 5. 金鑰與 Git

- 金鑰以明文存在 SQLite，套用時也以明文寫入專案設定檔。能讀取你使用者資料夾的程式都讀得到。
- 套用時預設把寫入的路徑加進 `.git/info/exclude`，不改動 `.gitignore`。每個專案可關閉此選項，以便提交 Skill。
- 若設定檔已被 Git 追蹤且將寫入機密值，會先警告並要求確認，因為 exclude 對已追蹤的檔案無效。
- 記錄檔與錯誤訊息不輸出機密值。

## 6. 儲存

資料夾：Windows 為 `%APPDATA%\SkillScope`，macOS 為 `~/Library/Application Support/SkillScope`。

```
skillscope.db
library/skills/<id>/<內容雜湊>/
library/mcp/<id>/<內容雜湊>/
backups/
```

檔案本體放在磁碟，SQLite 存中繼資料、MCP 設定與啟用關係。以雜湊分資料夾，可避免 Windows 上正在執行的 MCP 檔案被鎖住而無法更新。

| 資料表 | 內容 |
|---|---|
| `skills` | 名稱、描述、內容雜湊、時間 |
| `mcps` | 名稱、類型、command、args、env、cwd、url、headers、附檔雜湊 |
| `projects` | 名稱、路徑、是否寫入 Git exclude、是否為全域 |
| `project_tools` | 專案使用的工具 |
| `project_skills` | 專案 × Skill × 群組（`claude` / `agents`，全域另有 `antigravity`） |
| `project_mcps` | 專案 × MCP × 工具，以及要保留的其他欄位 |
| `deployments` | 已寫入的項目、位置、雜湊、時間 |
| `settings` | 程式設定，目前只有備份保留次數 |

## 7. 程式架構

```
crates/core/     純 Rust：資料庫、匯入、各工具轉接、套用邏輯（可獨立測試）
src-tauri/       Tauri 指令，只負責轉呼叫 core
ui/              React + TypeScript + Vite
.github/workflows/
```

- 每個工具一個轉接模組，新增工具時不影響其他部分。
- 主要套件：`rusqlite`（內含 SQLite）、`toml_edit`（保留註解）、`serde_json`、`zip`、`ureq`（使用作業系統的 TLS 與憑證）。
- 解壓縮防護：拒絕跳出目標資料夾的路徑與符號連結，並限制檔案數與總大小。

## 8. GitHub Actions

| 流程 | 觸發 | 內容 |
|---|---|---|
| `ci.yml` | push、PR | 格式、lint、測試（Windows + macOS） |
| `release.yml` | 推送 `v*` 標籤、手動 | 建置並上傳到 Release 草稿 |

產出：

- Windows x64：安裝檔與免安裝 `.exe`（需要 WebView2，Windows 11 已內建）
- macOS：Universal `.dmg`，同時支援 Apple Silicon 與 Intel

v1 不做程式碼簽章。Windows 會出現 SmartScreen 警告，macOS 首次開啟需在系統設定中手動允許。日後有憑證時，加入 GitHub Secrets 即可啟用。

## 9. v1 不包含

多人共用、雲端同步、自動更新、記住 Skill 來源並檢查更新、私有儲存庫、舊版本還原、執行或測試 MCP。

## 10. 查證狀態

以本機安裝的工具實測（Windows，2026-12-24）。測試專案由核心程式庫寫入，MCP 分別以 `node`（附檔）與 `npx` 啟動。

| 工具 | 讀到 Skill | 啟動 MCP |
|---|---|---|
| Claude Code 2.1.325 | 通過 | 通過 |
| Codex 0.169.0 | 通過 | 通過 |
| Vibe 3.1.5 | 通過 | 通過 |
| Antigravity CLI 1.5.20 | 通過 | **未驗證**：本機未登入，依官方文件實作 |

- Windows 上啟動 `npx` 不需要 `cmd /c`。
- 遠端（HTTP、SSE）MCP 只驗證過寫入格式，未實際連線。
- macOS 版本尚未執行過。
- 從網址加入：Windows 上以 `anthropics/skills` 實測列出、子資料夾與匯入皆正常，匯入的檔案與 Git 原始內容一致。GitLab、Gitea **尚未實際連線**。
- 全域：在假的使用者資料夾中操作過完整流程。Claude Code 由 `mcp list` 讀到並成功連線；Codex、Antigravity 的 `mcp list` 有列出。Vibe 只查過原始碼；各工具讀取全域 Skill **尚未實測**。

參考：
[Claude Code Skills](https://code.claude.com/docs/en/skills)、
[Claude Code MCP](https://code.claude.com/docs/en/mcp)、
[Codex Skills](https://learn.chatgpt.com/docs/build-skills)、
[Codex MCP](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)、
[Antigravity Skills](https://antigravity.google/docs/skills)、
[Antigravity MCP](https://antigravity.google/docs/mcp/)、
[Vibe Skill 文件](https://github.com/mistralai/mistral-vibe/blob/main/vibe/plugins/builtins/vibe/skills/vibe/SKILL.md)
