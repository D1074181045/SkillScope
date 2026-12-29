# SkillScope 規格 v1

單機桌面程式：集中保管 Skill 與 MCP，再決定全域與各專案的哪些 Agent 要使用。

## 1. 已確認的決策

| 項目 | 決定 |
|---|---|
| 使用範圍 | 單機個人使用，沒有伺服器與帳號 |
| 平台 | Windows、macOS |
| 技術 | Rust + Tauri 2，介面用 HTML / TypeScript |
| 資料庫 | SQLite |
| 支援的 Agent | Claude Code、Codex、Antigravity、Vibe、GitHub Copilot、Gemini CLI、OMP，以及自訂的 Agent；Skill 與 MCP 都適用 |
| MCP 內容 | 設定為主，可選擇附上程式檔 |
| Skill 部署 | 預設複製，可改用連結 |
| 啟用粒度 | 全域或專案 × Agent |
| 生效方式 | Skill 立即寫入，有衝突才詢問；MCP 預覽後套用 |
| 金鑰 | 直接存 SQLite（明文） |
| 遠端備份 | 加密後存到使用者的 WebDAV，手動加每天自動，還原時整份取代 |
| 建置 | GitHub Actions 產生 Windows、macOS 執行檔 |

## 2. 各 Agent 的寫入位置

### 2.1 Skill

| Agent | 全域（使用者資料夾之下） | 專案 | 另外會讀 |
|---|---|---|---|
| Claude Code | `.claude/skills` | `.claude/skills` | |
| Codex | `.codex/skills` | `.codex/skills` | `.agents/skills` |
| Antigravity | `.gemini/config/skills` | `.agents/skills` | |
| Vibe | `.vibe/skills` | `.vibe/skills` | `.agents/skills` |
| GitHub Copilot | `.copilot/skills` | `.github/skills` | `.agents/skills`；專案另有 `.claude/skills` |
| Gemini CLI | `.gemini/skills` | `.gemini/skills` | `.agents/skills` |
| OMP | `.omp/agent/skills` | `.omp/skills` | `.agents/skills`、`.claude/skills`、`.codex/skills` |

- 每個 Agent 寫入自己的資料夾，因此可以分開開關。資料夾可在「設定」修改，也可新增自訂的 Agent。
- **專案中的 Antigravity 只讀 `.agents/skills`，其他多數 Agent 也會讀。** 對同一個 Skill 開啟 Antigravity 時，會讀 `.agents/skills` 的 Agent 改用這一份，不另外放，因為 Codex 會把兩份都列出。關閉 Antigravity 後，再各自放回自己的資料夾。
- 沒有開啟、但會從別的資料夾讀到的 Agent，在開關上以虛線標示。
- 只支援預設位置，不處理 `CLAUDE_CONFIG_DIR`、`CODEX_HOME` 等環境變數。

### 2.2 MCP

| Agent | 專案 | 全域 | 寫法 |
|---|---|---|---|
| Claude Code | `.mcp.json` | `.claude.json` | `mcpServers.<名稱>`；遠端需寫 `type` |
| Codex | `.codex/config.toml` | `.codex/config.toml` | `[mcp_servers.<名稱>]`；標頭用 `http_headers` |
| Antigravity | `.agents/mcp_config.json` | `.gemini/config/mcp_config.json` | `mcpServers.<名稱>`；遠端用 `serverUrl` |
| Vibe | `.vibe/config.toml` | `.vibe/config.toml` | `[[mcp_servers]]` 陣列，含 `name`、`transport` |
| GitHub Copilot CLI | `.mcp.json`（與 Claude Code 共用） | `.copilot/mcp-config.json` | `mcpServers.<名稱>`；含 `type`，全域另寫必填的 `tools`，預設 `["*"]` |
| Gemini CLI | `.gemini/settings.json` | `.gemini/settings.json` | `mcpServers.<名稱>`；遠端用 `url` 加 `type`，不用已淘汰的 `httpUrl` |
| OMP | `.omp/mcp.json` | `.omp/agent/mcp.json` | `mcpServers.<名稱>`；含 `type` |

- **Copilot 在專案中與 Claude Code 共用 `.mcp.json`**：同一個資料夾有這個檔案時，Copilot 會整個忽略 `.github/mcp.json`，分開寫就讀不到。專案原本有 `.github/mcp.json` 而將新增 `.mcp.json` 時，預覽會提醒。VS Code 的 Copilot 使用另一種設定檔，不支援。
- **OMP 另外會讀**專案的 `.mcp.json` 與 `.codex/config.toml`，同名時以自己的為準。
- 沒有勾選、但會從別的設定檔讀到的 Agent，以虛線標示。這種情況無法只給其中一個。
- 多個 Agent 共用同一個設定檔時只寫一份，全部取消後才移除。
- 自訂的 Agent 可分別指定全域與專案的設定檔，格式選擇與某個內建 Agent 相同。副檔名必須符合格式；已被使用的檔案只能選相同的格式。內建 Agent 的位置不能修改。
- 全域與專案同名時，Claude Code、Codex、Vibe、Copilot、OMP 使用專案的；Antigravity 與 Gemini CLI 未驗證。
- **Codex、Antigravity 與 Vibe 不支援 SSE**，會停用該圖示並說明原因。
- **專案需先被信任**：Codex、Vibe 與 Copilot 只讀取受信任專案的設定；Claude Code 首次使用 `.mcp.json` 會要求核准。本程式只提示，不代為修改信任設定。
- Vibe 的 `command` 若是字串會依空白切開，因此一律寫成陣列，避免路徑含空白時出錯。

## 3. 功能

### 3.1 Skill 庫

- 上傳：資料夾、`.zip`、單一 `SKILL.md`，支援拖放。
- 從網址加入：貼上儲存庫網址，列出其中所有 Skill，再勾選要加入的項目。
  - 接受 `owner/repo`、GitHub 網址，以及指向分支或子資料夾的網址；GitLab 與 Gitea 也適用。
  - 程式以 HTTPS 取得儲存庫的壓縮檔並留在記憶體，只有勾選的 Skill 會寫入硬碟，不需安裝 Git。
  - 列表會標示庫中已有、會覆蓋、無法使用的項目；同名的只能選一個。
  - 只支援公開的儲存庫，不處理帳號與權杖。壓縮檔上限 200 MB。
- 檢查：必須有 `SKILL.md`，且 frontmatter 有 `name` 與 `description`（Codex 兩者皆必填）。
- Skill 的詳細頁列出包含它的 Preset，點一下前往；超過三個時同樣按「…」列出全部。
- Skill 與 MCP 的詳細頁列出使用中的位置，全域排第一，點一下前往該頁。超過三個時按「…」開啟視窗，列出全部位置與專案路徑；超過十個時可以搜尋。要查看或開關 Agent，到各頁面操作。
- 可檢視內容、重新上傳覆蓋、刪除。刪除前列出正在使用的專案；庫中的內容沒有備份，刪除後無法復原。
- 可按「選取」一次處理多個：加入全域或專案、加入 Preset、刪除。批次刪除整批一起成功或一起取消。

### 3.2 MCP 庫

- 類型：stdio、HTTP、SSE。
- 新增方式：填表單，或貼上現成的 `mcpServers` JSON 自動解析。
- 附檔：可上傳檔案、資料夾或 `.zip`。附檔留在程式的儲存庫，不複製到專案；設定中以 `{{MCP_DIR}}` 代表其路徑，套用時換成絕對路徑。
- 環境變數與標頭可標記為「機密」，畫面上預設遮蔽。
- 上傳與套用都不會執行 MCP 程式。

### 3.3 全域與專案

- 側邊欄列出全域的「所有 Agent」、各個 Agent，以及加入的專案。「全域」固定存在，不能移除或改名；全域啟用後對所有專案生效，不能只在某個專案關閉。
- 側邊欄的 Agent 與專案各直接顯示五個，其餘按「還有 N 個」，在視窗中列出全部並前往；超過十個時可以搜尋。目前所在的頁面與有「待套用」的專案一律顯示，不會收起來。
- 全域與專案頁可選「卡片」或「詳細列表」，選擇會記住，所有頁面共用。
- 每個 Skill 有一排 Agent 開關，點一下就寫入或移除。
- 可用的 Agent 超過五個時，全域的「所有 Agent」與專案的卡片與詳細列表只顯示五個，已加入的優先，其次是會從別處讀到的；按「…」開啟視窗，列出全部可用的 Agent 供開關。
- 內建 Agent 使用各自的標誌：開關用單色，以底色與框線表示狀態；側邊欄、標題與清單用彩色。自訂 Agent 用名稱開頭的字。
- 各個 Agent 的頁面只管理那一個 Agent，不列出其他 Agent；詳細列表以勾選框啟用 MCP。
- 「加入 Skill」可一次選多個 Skill 與多個 Agent。
- 按「選取」進入多選，卡片改為勾選，下方改為批次操作列：
  - 按住 Shift 可選取一段範圍，按 Esc 離開。「全選」只選目前的搜尋結果；換了搜尋條件，已選的仍保留，並標示有幾個不在畫面上。
  - 每個 Agent 的圖示分為全部加入、部分加入、都沒有。只有部分加入時，點一下補齊其餘的；全部加入時，點一下移除。
  - 一次移除兩個以上時，先列出名稱與位置並確認。加入則立即寫入。
- 遇到不是本程式寫入、或被手動改過的內容時，先不寫入任何東西，列出位置讓使用者選擇略過、備份後覆蓋（或移除）、或保留檔案但不再管理。
- 立即寫入只處理這次開關的位置。庫中的 Skill 更新、Agent 的資料夾改變，或寫入失敗時，會列為「待套用」。
- MCP 的顯示方式相同，點選 Agent 圖示後，按「預覽並套用」才寫入。專案的卡片會標示全域已啟用給哪些 Agent。預覽會列出新增、更新、移除哪些項目，也包含待套用的 Skill。

### 3.4 匯入現有項目

- 自動偵測：啟動、切回視窗與資料變更時，檢查全域與目前開啟的專案，是否有庫中還沒有的 Skill 與 MCP。有的話提示，可直接選擇匯入，或選「不再提示」；之後出現新的項目才會再提示。
- 勾選後加入庫中並接手管理，原本的 Agent 會顯示為已開啟。只檢查有顯示的 Agent。
  - 這一步只讀取，不改動原本的檔案。
  - 同名但內容不同的只能選一個版本；其餘維持原狀，之後要寫入時列為衝突。
  - 連結多半由其他程式管理，只複製進庫、不接手。已停用或名稱不合規則的項目不處理。
  - MCP 中本程式不管理的欄位（例如 `env_vars`、`startup_timeout_sec`）會另外記下，寫入時原樣保留。取消勾選後就不再保留。

### 3.5 Agent 設定

- 預設顯示在本機偵測到的 Agent（看設定資料夾是否存在），也可自行顯示或隱藏。隱藏不會移除已加入的內容；仍在使用的會繼續顯示在卡片上。
- 可修改全域與專案的 Skill 資料夾。全域資料夾必須在使用者資料夾之內，專案資料夾必須在專案之內。修改後，已加入的 Skill 列為待套用。
- 自訂的 Agent 可以管理 Skill、MCP 或兩者。改了 MCP 設定檔的位置，舊檔中的項目會列為移除。仍有 Skill 或 MCP 使用時不能刪除。

### 3.6 Preset

- 把常用的 Skill 組成一組，在全域、單一 Agent 或專案頁一次加入，也能一次移除。
- 全域與專案頁直接顯示三個，進入頁面時已用到的排前面，操作後不重排，避免按錯。按「…」列出全部、進度與包含的 Skill，可直接加入、補齊或移除；超過十個時可以搜尋 Preset 或 Skill 名稱。
- Preset 只是清單：修改或刪除不影響已加入的 Skill。

### 3.7 放置方式

- **複製**（預設）：每個位置各有一份，可以提交到 Git。
- **連結**：連到 Skill 庫，更新後立即生效。Windows 使用 junction，不需要系統管理員權限；無法建立時改用複製。
  - 透過連結修改檔案，就是修改庫中的內容，會影響所有連到它的位置。程式會在下次讀取清單時記為新版本。
  - 從庫中刪除仍被連結的 Skill 時，內容保留到各處的連結都移除為止。
- Antigravity 不讀連結，因此它使用的資料夾與 `.agents/skills` 一律複製。
- 變更設定只影響之後放入的 Skill。

### 3.8 主題

- 側邊欄下方可選「跟隨系統」「淺色」「深色」，預設跟隨系統；選擇會記住。

### 3.9 本機備份的保留次數

- 「設定」可調整每個專案保留幾次備份，範圍 1 到 100，預設 20；「全域」也算一個專案。
- 只在產生新備份時清理，從最舊的開始，每次最多清 2 份；調低後會逐次降到設定值。

### 3.10 還原備份

- 專案與「全域」都有「還原」：選一次備份，勾選要還原的 Skill 與 MCP。每個項目會標示目前沒有、內容不同、相同或無法還原。
- 還原前先把目前的內容另外備份；原本的備份保留不動，也不會在這次被清理。
- 還原到備份當時的位置，即使自訂 Agent 的設定檔後來改過。
- MCP 以單一項目還原，不整份覆蓋設定檔，因此備份之後加入的其他設定不受影響。
- 不改變開關，也不改部署紀錄。還原的內容若與勾選的不同，之後套用時依第 4 節列為更新或衝突。
- 還原可能含金鑰的 MCP 時，若設定檔已被 Git 追蹤，需要先確認。還原不會更新 `.git/info/exclude`。
- 無法還原：備份中是連結的 Skill。複製時略過 `.git` 與 `__pycache__` 等不屬於內容的資料夾。

### 3.11 WebDAV 備份

3.9 與 3.10 備份的是 Agent 資料夾中被取代的內容；這裡備份的是 SkillScope 自己的庫。

- **內容**：Skill、MCP（含金鑰）與附檔、Preset、自訂 Agent、專案清單、勾選與一般設定。不含 WebDAV 設定、部署紀錄與本機備份。
- **加密**：以「備份密碼」加密後才上傳（Argon2id 與 XChaCha20-Poly1305）。忘記密碼就無法還原；更換後，舊備份仍要用舊密碼。加密後的檔案只留在記憶體，不寫入硬碟。
- **時機**：隨時可按「立即備份」。開啟每天自動備份時，程式在開啟後與每小時檢查一次，超過一天且內容有變更才上傳。失敗不影響使用，原因會留在設定頁。
- **存放**：在指定網址下建立 `SkillScope` 資料夾，每次一個新檔案。上傳後確認大小相符，才清理舊備份。
- **保留份數**：1 到 100，預設 10，每次最多清 2 份最舊的。只處理檔名符合自己格式的檔案。多台電腦使用同一個資料夾時會一起計算。
- **連線**：只支援帳號密碼（Basic）驗證。網際網路上必須使用 HTTPS，區域網路可用 HTTP。不跟隨轉址。
- 更換主機或帳號時要重新輸入 WebDAV 密碼，避免把舊密碼送到別處。

還原時先列出備份中的項目，確認後整份取代：

- 取代前在 `snapshots/` 留一個還原點，保留最近 3 個，可用同樣的方式還原。還原點沒有加密，與資料庫相同。
- 同名的 Skill 與 MCP、同路徑的專案沿用這台電腦的編號與部署紀錄，因此不會被誤認為衝突。
- 不直接改動 Agent 的檔案，差異列為「待套用」。例外是以連結放入的 Skill：連結指向庫，會立即變成備份中的版本。
- 備份中沒有的專案會從清單移除，資料夾中的檔案維持原狀，不再管理。
- 專案路徑照備份記錄還原；這台電腦沒有該資料夾時會列出來。

### 3.12 最小化與關閉視窗

- 不使用系統的標題列。Windows 的最小化、最大化與關閉按鈕畫在介面右上角；macOS 沿用系統的紅綠燈按鈕，疊在側邊欄上方。
- 拖曳視窗最上方一條或左上角的標誌可以移動，按兩下切換最大化；開著對話框時也能操作。
- 「設定」可分別選擇最小化與關閉視窗時，照一般方式處理，或縮到系統匣（macOS 為選單列）。預設都是一般方式。
- 選了任一項才會顯示系統匣圖示。按一下圖示叫回視窗，右鍵選單可開啟或結束；macOS 按一下就是選單。
- macOS 的最小化固定收進 Dock，只提供關閉視窗的選項。
- 程式只會開啟一個；再次開啟時會叫出原本的視窗。
- 選擇只存在這台電腦，不含在 WebDAV 備份中。

### 3.13 檢查更新

- 讀取 GitHub 上最新的正式 Release，與目前的版本比較；草稿與測試版不列入。只有儲存庫公開時才讀得到。
- 開啟程式後每天自動檢查一次，可在「設定」關閉，也可以隨時手動檢查。自動檢查失敗時不提示，一小時後再試。
- 有新版本時在側邊欄提示，按下後顯示更新說明，再用瀏覽器開啟發布頁。可以略過某個版本，之後有更新的才再提示。
- 不下載也不執行安裝檔：執行檔沒有簽章，這類行為容易被防毒誤判。
- 只傳送程式名稱與版本，不含 Skill、MCP 或設定。檢查結果與選擇只存在這台電腦，不列入 WebDAV 備份。

## 4. 套用規則

核心原則：**只動自己寫入的東西**。

1. 每次寫入都記錄位置與內容雜湊值。
2. 設定檔只增修自己管理的項目，其他設定、順序與 TOML 註解保持原樣。
3. 遇到同名但不是本程式寫入的項目，列為衝突，由使用者選擇略過或接管。
4. 已寫入的內容若被手動改過，先提醒，不直接覆蓋或刪除。
5. 設定檔無法解析時停止處理該檔，不重寫。
6. 先寫暫存檔再取代；覆蓋既有設定檔前先備份到程式資料夾。
7. 移除或更新 Skill 時，舊的資料夾整個搬進備份，不逐檔刪除；搬不動就回報錯誤並保持原狀。自己建立的連結沒有內容，直接移除連結。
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
- WebDAV 密碼與備份密碼同樣以明文存在 SQLite，自動備份才能使用；不會傳回介面，也不會包進備份。
- 記錄檔與錯誤訊息不輸出機密值。

## 6. 儲存

資料夾：Windows 為 `%APPDATA%\SkillScope`，macOS 為 `~/Library/Application Support/SkillScope`。

```
skillscope.db
library/skills/<id>/<內容雜湊>/
library/skills/<id>/current        指向目前版本的連結，使用連結時才有
library/mcp/<id>/<內容雜湊>/
backups/                           Agent 資料夾中被取代的內容
snapshots/                         從備份還原前的整個庫
```

庫中不再使用的內容每次最多清 2 份，其餘留待下次開啟、匯入、刪除或套用時處理。

檔案本體放在磁碟，SQLite 存中繼資料、MCP 設定與啟用關係。以雜湊分資料夾，可避免 Windows 上正在執行的 MCP 檔案被鎖住而無法更新。

| 資料表 | 內容 |
|---|---|
| `skills` | 名稱、描述、內容雜湊、時間 |
| `mcps` | 名稱、類型、command、args、env、cwd、url、headers、附檔雜湊 |
| `projects` | 名稱、路徑、是否寫入 Git exclude、是否為全域 |
| `agents` | 自訂的 Agent，以及內建 Agent 改過的資料夾與顯示設定；自訂的另有 MCP 格式與設定檔 |
| `project_skills` | 專案 × Skill × Agent |
| `presets`、`preset_skills` | Preset 與其中的 Skill |
| `project_mcps` | 專案 × MCP × Agent，以及要保留的其他欄位 |
| `deployments` | 已寫入的項目、所在資料夾或 MCP 設定檔（含格式）、雜湊（連結則記 Skill 編號）、時間 |
| `settings` | 備份保留次數、放置方式 |
| `webdav` | WebDAV 設定、上次備份的時間與結果 |

從 v0.1.x 升級時，原本的勾選會換成對應的 Agent，不動任何檔案。Codex 與 Vibe 原本共用 `.agents/skills`，升級後改用各自的資料夾，會列為「待套用」；套用時舊的搬進備份。升級後的資料庫不能再用舊版開啟。

## 7. 程式架構

```
crates/core/     純 Rust：資料庫、匯入、各工具轉接、套用邏輯（可獨立測試）
src-tauri/       Tauri 指令（只轉呼叫 core）與系統匣
ui/              React + TypeScript + Vite
.github/workflows/
```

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

多人共用、多台電腦之間的雙向同步、自動下載並安裝更新、記住 Skill 來源並檢查更新、私有儲存庫、舊版本還原、執行或測試 MCP。

## 10. 查證狀態

### 10.1 Skill 的讀取位置（Windows，2026-12-25）

| Agent | 依據 | 結果 |
|---|---|---|
| Codex 0.169.0 | 實測 | 讀全域 `.codex/skills` 與專案的 `.codex/skills`、`.agents/skills`，也讀得到 junction。同名的會全部列出。全域 `.agents/skills` 在假的使用者資料夾中沒有列出，未定論 |
| GitHub Copilot CLI 1.0.107 | 實測與內建說明 | 專案讀 `.github/skills`、`.agents/skills`、`.claude/skills`，也讀得到 junction，同名只列一份；**不讀**專案的 `.copilot/skills`。個人讀 `.copilot/skills`、`.agents/skills` |
| Vibe 3.1.5 | 原始碼 | `.vibe/skills` 與 `.agents/skills`。連結**未實測** |
| Gemini CLI | [官方文件](https://geminicli.com/docs/cli/using-agent-skills/) | **未實測**：本機未安裝 |
| OMP 19.4.1 | [專案文件](https://gitcode.com/tonyliux/oh-my-pi/blob/main/docs/skills.md) | **未實測**：沒有可列出 Skill 的指令 |
| Antigravity | [使用者回報](https://discuss.ai.google.dev/t/workspace-skills-under-agents-skills-are-not-discovered-when-using-directory-symlinks-antigravity-2-0-macos/206205) | 不讀連結這點**未自行實測** |

macOS 上的連結只有自動測試，**未在實機操作**。

### 10.2 MCP 與其他

以本機安裝的工具實測（Windows，2026-12-24），當時 Codex 與 Vibe 的 Skill 仍放在 `.agents/skills`。測試專案由核心程式庫寫入，MCP 分別以 `node`（附檔）與 `npx` 啟動。

| 工具 | 讀到 Skill | 啟動 MCP |
|---|---|---|
| Claude Code 2.1.325 | 通過 | 通過 |
| Codex 0.169.0 | 通過 | 通過 |
| Vibe 3.1.5 | 通過 | 通過 |
| Antigravity CLI 1.5.20 | 通過 | **未驗證**：本機未登入，依官方文件實作 |

2026-12-25 在假的使用者資料夾中，由除錯版視窗寫入全域與專案的設定，再讓工具讀取：

| 工具 | 結果 |
|---|---|
| GitHub Copilot CLI 1.0.107 | `mcp list` 讀到全域與專案的項目，stdio、HTTP、SSE 的類型與 `tools`、`cwd`、`env` 都正確；**未啟動 MCP**。另外確認了忽略 `.github/mcp.json`、需要信任資料夾，以及同名時專案優先 |
| OMP 19.4.1 | 啟動了全域、`.omp/mcp.json`、`.mcp.json` 與 `.codex/config.toml` 中的 stdio MCP，`cwd` 與 `env` 正確。同名時的順序只查過原始碼 |
| Gemini CLI | **未實測**：本機未安裝，依原始碼與官方文件實作 |

- Windows 上啟動 `npx` 不需要 `cmd /c`。
- 遠端（HTTP、SSE）MCP 只驗證過寫入格式，未實際連線。
- macOS 版本尚未執行過。
- 批次操作：在假的使用者資料夾中，以 40 個 Skill × 3 個 Agent（720 個檔案）操作過加入、移除與從庫中刪除，沒有被防毒攔下（Windows，2026-12-25，除錯版）。
- 檢查更新：實際連線 GitHub 測過（Windows，2026-12-29）。0.3.2 會自動與手動查到 0.3.3、顯示說明、略過，並以瀏覽器開啟發布頁；0.3.3 顯示已是最新版本。macOS **尚未實測**。
- 介面自己的標題列：以除錯版實測（Windows，2026-12-29）最小化、最大化、還原、關閉、按兩下最大化、縮到系統匣與各邊的縮放範圍，都正常；拖曳只確認要求有送出且未被拒絕，**未用滑鼠實際拖曳**。滑鼠停在最大化按鈕上時，不會出現 Windows 11 的版面選單。macOS **未在實機操作**。
- 系統匣：以除錯版實測（Windows，2026-12-25）縮小、關閉、叫回、結束、重新開啟後記住設定，以及再次開啟時叫出原本的視窗，都正常。macOS **未在實機操作**。
- WebDAV：以只聽本機的 WsgiDAV 4.4.1 實測（Windows，2026-12-25，除錯版），在兩組隔離的資料之間備份、輸入舊密碼與整份還原，結果正確。Nextcloud、Synology、堅果雲等實際服務與 HTTPS 連線**尚未測試**。
- 從網址加入：Windows 上以 `anthropics/skills` 實測列出、子資料夾與匯入皆正常，匯入的檔案與 Git 原始內容一致。GitLab、Gitea **尚未實際連線**。
- 全域：在假的使用者資料夾中操作過完整流程。Claude Code 由 `mcp list` 讀到並成功連線；Codex、Antigravity 的 `mcp list` 有列出。Vibe 只查過原始碼。

Agent 的配置方式參考 [skills-manager](https://github.com/xingkongliang/skills-manager)，未使用其程式碼。

參考：
[Claude Code Skills](https://code.claude.com/docs/en/skills)、
[Claude Code MCP](https://code.claude.com/docs/en/mcp)、
[GitHub Copilot Skills](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-skills)、
[Codex Skills](https://learn.chatgpt.com/docs/build-skills)、
[Codex MCP](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)、
[Antigravity Skills](https://antigravity.google/docs/skills)、
[Antigravity MCP](https://antigravity.google/docs/mcp/)、
[GitHub Copilot MCP](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers)、
[Gemini CLI MCP](https://geminicli.com/docs/tools/mcp-server/)、
[OMP MCP](https://github.com/can1357/oh-my-pi)、
[Vibe Skill 文件](https://github.com/mistralai/mistral-vibe/blob/main/vibe/plugins/builtins/vibe/skills/vibe/SKILL.md)
