# SkillScope

集中保管 Skill 與 MCP，再決定全域與各專案的哪些 Agent 要使用。可在 Windows 與 macOS 執行。

- Claude Code、Codex、Antigravity、Mistral Vibe、GitHub Copilot CLI、Gemini CLI、OMP，也可新增其他 Agent。
- Skill 與 MCP 都能依 Agent 分別開關；少數 Agent 會共用設定檔，畫面上以虛線標示。

設計細節見 [docs/SPEC.md](docs/SPEC.md)。

## 使用方式

1. 在「Skill 庫」與「MCP 庫」上傳內容。Skill 也可以貼上 GitHub 網址，再勾選要加入的項目。
   - 程式會偵測本機已有的全域 Skill 與 MCP 並提示匯入；也可以隨時在全域或專案頁按「匯入現有項目」。
2. 在側邊欄選擇全域的 Agent，或加入專案資料夾，再按「加入 Skill」。
3. 點 Skill 卡片上的 Agent 圖示可以隨時開關，會立即寫入；遇到不是 SkillScope 寫入的內容才會詢問。
4. MCP 會改到 Agent 的設定檔，點選圖示後要按「預覽並套用」才寫入。

要一次處理多個 Skill 時，按「選取」勾選，再用下方的操作列加入、移除或刪除。

全域與專案頁右上角可以切換「卡片」與「詳細列表」。

常用的 Skill 可以在「Preset」組成一組，一次加入或移除。要顯示哪些 Agent、各自的資料夾，以及用複製或連結放入 Skill，都在「設定」調整。

「設定 → 視窗」可以選擇最小化或關閉視窗時縮到系統匣，讓自動備份繼續執行。

程式每天會檢查一次 GitHub 上有沒有新版本，有的話在側邊欄提示；下載與安裝由你自己進行。儲存庫公開時才查得到新版本。可以在「設定 → 版本更新」關閉或手動檢查。

## 備份到 WebDAV

在「設定 → WebDAV 備份」填入網址、帳號與一組備份密碼，就能把整個庫加密後存到 NAS 或雲端空間，可手動或每天自動備份。換電腦時填入相同的設定，再按「從備份還原」。

- **忘記備份密碼就無法還原**，請另外保存。
- 還原會整份取代目前的庫，取代前會先留一個還原點；Agent 的檔案要再按「預覽並套用」才會改變。

## 請留意

不要同時用其他程式管理相同的 Skill 資料夾，兩邊可能互相覆蓋或移除。

金鑰以明文存在本機的 SQLite，套用時也以明文寫入專案的設定檔，預設會排除在 Git 之外。

## 圖示來源

Agent 的圖示取自 [Lobe Icons](https://github.com/lobehub/lobe-icons) 與 [oh-my-pi](https://github.com/can1357/oh-my-pi)，授權見 [NOTICE.md](ui/src/agents/NOTICE.md)。名稱與標誌屬於各自的擁有者，只用來標示支援的 Agent，SkillScope 與這些公司沒有合作關係。

## 開發

需要 Rust、Node.js 24；Windows 另需 Visual Studio C++ 建置工具，macOS 需要 Xcode Command Line Tools。

```
cd ui
npm install
npm run tauri -- dev      # 開發模式
npm run tauri -- build    # 產生執行檔與安裝檔
cargo test                # 在專案根目錄執行
```

測試時要同時設定兩個環境變數，避免動到正式資料：`SKILLSCOPE_DATA_DIR` 是資料庫與檔案的位置，`SKILLSCOPE_HOME_DIR` 是「全域」使用的使用者資料夾。

## 發佈

1. 更新 `Cargo.toml` 的 `version`。
2. 推送相同版本的標籤，例如 `v0.1.0`。
3. GitHub Actions 會建置 Windows 與 macOS 版本，並建立 Release 草稿。

也可以在 Actions 頁面手動執行 Release，只取得建置結果。

執行檔沒有簽章：Windows 可能出現 SmartScreen 警告；macOS 首次開啟會被阻擋，需到「系統設定 → 隱私權與安全性」允許。
