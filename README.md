<div align="center">

<img src="ui/src/logo.png" alt="SkillScope 標誌" width="112">

# SkillScope

集中保管 Skill 與 MCP，再決定全域與各專案的哪些 Agent 要使用。

適用於 Windows 與 macOS

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/project-dark.png">
  <img src="docs/images/project-light.png" alt="專案頁：以卡片列出 Skill 與 MCP，每張卡片下方是各個 Agent 的開關">
</picture>

## 可以做什麼

- **一份內容，多個 Agent 使用**：Skill 與 MCP 只要加入一次，就能分別開給不同的 Agent，不用自己複製檔案或改設定檔。
- **全域與專案分開設定**：共用的放在全域，其餘只在需要的專案啟用。
- **不會蓋掉你的內容**：只更動自己寫入的項目。遇到你手動改過、或其他程式放的內容，會先詢問；取代前也會備份，可以還原。
- **換電腦也能帶走**：整個庫可以加密後備份到 WebDAV，再到另一台電腦還原。

支援 Claude Code、Codex、Antigravity、Mistral Vibe、GitHub Copilot CLI、Gemini CLI 與 OMP，也可以自行新增其他 Agent。

## 安裝

到 [Releases](https://github.com/D1074181045/SkillScope/releases/latest) 下載：

| 平台 | 檔案 |
|---|---|
| Windows | `SkillScope_版本_x64-setup.exe`，或免安裝的 `SkillScope-portable-x64.exe` |
| macOS（Apple 晶片與 Intel） | `SkillScope_版本_universal.dmg` |

執行檔沒有簽章，第一次開啟時：

- **Windows** 可能出現 SmartScreen 警告。
- **macOS** 會阻擋開啟，需到「系統設定 → 隱私權與安全性」允許。

macOS 版目前只通過自動測試，還沒有在實機上操作過畫面。

## 使用方式

### 1. 把 Skill 加入庫中

可以上傳資料夾、`.zip` 或單一 `SKILL.md`，也可以貼上 GitHub 網址，再勾選要加入的項目。詳細頁會列出內容、所屬的 Preset，以及有哪些地方正在使用。

![Skill 庫：左側是 Skill 清單，右側顯示內容、所屬的 Preset 與使用位置](docs/images/skills.png)

本機已經有 Skill 或 MCP 時，程式會提示匯入；也可以隨時在全域或專案頁按「匯入現有項目」。

### 2. 加入 MCP

填寫表單，或直接貼上現成的 `mcpServers` JSON。金鑰可以標記為「機密」，畫面上會遮住。自己寫的 MCP 程式也能一起上傳保管。

![MCP 庫：設定指令、參數與環境變數，機密值以圓點遮住](docs/images/mcps.png)

### 3. 選擇給哪些 Agent 使用

在側邊欄選擇全域或專案，按「加入 Skill」，再點 Agent 圖示開關。Skill 會**立即寫入**。

| 圖示 | 意思 |
|---|---|
| 實心 | 已加入 |
| 虛線 | 沒有加入，但這個 Agent 會從別的 Agent 的位置讀到 |
| 空心 | 沒有加入 |
| … | 列出全部可用的 Agent |

右上角可以切換「卡片」與「詳細列表」：

![全域頁的詳細列表：每一列是一個 Skill 或 MCP，右側是各個 Agent 的開關](docs/images/global-list.png)

### 4. 預覽並套用 MCP

MCP 會改到 Agent 的設定檔，所以點選圖示後，要按「預覽並套用」確認要改哪些檔案，才會寫入。

![預覽變更：列出要新增的 MCP、對應的 Agent 與設定檔](docs/images/plan.png)

### 其他功能

- **Preset**：把常用的 Skill 組成一組，一次加入或移除。
- **多選**：按「選取」勾選多個 Skill，再一次加入、移除或刪除。
- **還原**：在全域或專案頁按「還原」，找回被取代或移除的內容。
- **系統匣**：可以設定最小化或關閉視窗時縮到系統匣，讓自動備份繼續執行。
- **檢查更新**：每天檢查一次 GitHub 上有沒有新版本，有新版本時會提示，按一下就能前往下載頁，下載與安裝由你自己進行。

要顯示哪些 Agent、各自的資料夾，以及用複製或連結放入 Skill，都在「設定」調整。

## 備份到 WebDAV

在「設定 → WebDAV 備份」填入網址、帳號與一組備份密碼，就能把整個庫加密後存到 NAS 或雲端空間，可手動或每天自動備份。換電腦時填入相同的設定，再按「從備份還原」。

- **忘記備份密碼就無法還原**，請另外保存。
- 還原會整份取代目前的庫，取代前會先留一個還原點。Agent 的檔案要再按「預覽並套用」才會改變；用連結放入的 Skill 例外，會立即變成備份中的版本。

## 隱私

SkillScope 不收集使用資料，也沒有自己的伺服器。Skill、MCP 與設定都存在你的電腦，只有以下情況會連網：

| 時機 | 連到哪裡 | 傳送的內容 |
|---|---|---|
| 檢查更新（每天自動一次，可在「設定」關閉） | GitHub | 只有 SkillScope 的版本號，不含 Skill、MCP 或設定 |
| 從網址加入 Skill | 你貼上的網站 | 只有下載請求 |
| WebDAV 備份（要先自己設定） | 你填寫的伺服器 | 帳號密碼，以及加密後的整個庫 |

連線時，對方和一般網站一樣會看到你的 IP 位址。GitHub 如何處理見它的[隱私權聲明](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement)。

## 請留意

- **金鑰以明文儲存**：存在本機的 SQLite，套用時也以明文寫入 Agent 的設定檔。寫入專案的檔案預設會排除在 Git 之外。
- **不要同時用其他程式管理相同的 Skill 資料夾**，兩邊可能互相覆蓋或移除。

## 開發

需要 Rust 與 Node.js 24。Windows 另需 Visual Studio C++ 建置工具，macOS 需要 Xcode Command Line Tools。

```sh
cd ui
npm install
npm run tauri -- dev      # 開發模式
npm run tauri -- build    # 產生執行檔與安裝檔
```

在專案根目錄執行 `cargo test` 可以跑測試。

手動測試程式時，要同時設定兩個環境變數，避免動到正式資料：

- `SKILLSCOPE_DATA_DIR`：資料庫與檔案的位置。
- `SKILLSCOPE_HOME_DIR`：「全域」使用的使用者資料夾。

行為細節與各 Agent 的寫入位置見 [docs/SPEC.md](docs/SPEC.md)，開發時的注意事項見 [AGENTS.md](AGENTS.md)。

### 發布

1. 更新 `Cargo.toml` 的 `version`。
2. 推送相同版本的標籤，例如 `v0.1.0`。
3. GitHub Actions 會建置 Windows 與 macOS 版本，並建立 Release 草稿。

也可以在 Actions 頁面手動執行 Release，只取得建置結果。

## 授權

程式碼採 [MIT 授權](LICENSE)。使用的第三方套件與授權全文見 [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt)，更新套件後要在 `ui` 執行 `npm run licenses` 重新產生。

SkillScope 的程式圖示不包含在 MIT 授權內。

Agent 的圖示取自 [Lobe Icons](https://github.com/lobehub/lobe-icons) 與 [oh-my-pi](https://github.com/can1357/oh-my-pi)，授權見 [NOTICE.md](ui/src/agents/NOTICE.md)。名稱與標誌屬於各自的擁有者，只用來標示支援的 Agent，SkillScope 與這些公司沒有合作關係。
