//! 把整個庫加密後備份到 WebDAV，以及還原。
//!
//! 只在 `SkillScope` 子資料夾中，處理名稱符合自己格式的檔案；其他檔案一律不碰。

use std::fs;
use std::io::Write;
use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ureq::http::Request;
use url::{Host, Url};

use crate::package::{self, LibraryPreview, MAX_PACKAGE, Package};
use crate::store::{App, now};
use crate::{IoContext, Result, files, invalid, remote, vault};

const FOLDER: &str = "SkillScope";
const PREFIX: &str = "skillscope-";
const SUFFIX: &str = ".bak";
const KEEP_RANGE: std::ops::RangeInclusive<u32> = 1..=100;
const MIN_PASSPHRASE: usize = 8;
const DAY: i64 = 24 * 60 * 60;
/// 每次最多清掉幾份舊備份。
const PRUNED_PER_BACKUP: usize = 2;
/// 還原前在本機保留的還原點數量。
const SNAPSHOTS_KEPT: usize = 3;

/// 顯示用的設定；密碼不傳給介面。
#[derive(Debug, Clone, Serialize)]
pub struct WebdavInfo {
    pub url: String,
    pub username: String,
    pub keep: u32,
    pub auto: bool,
    pub last_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct WebdavInput {
    pub url: String,
    pub username: String,
    /// `None` 代表沿用已儲存的。
    pub password: Option<String>,
    pub passphrase: Option<String>,
    pub keep: u32,
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LibraryBackup {
    pub id: String,
    /// 還原前在這台電腦留下的還原點。
    pub local: bool,
    pub created_at: i64,
    pub size: Option<u64>,
}

struct Config {
    url: String,
    username: String,
    password: String,
    passphrase: String,
    keep: u32,
    auto: bool,
    last_at: Option<i64>,
    last_hash: Option<String>,
    last_error: Option<String>,
}

pub(crate) struct Opened {
    id: u64,
    package: Package,
}

fn read_config(conn: &Connection) -> Result<Option<Config>> {
    Ok(conn
        .query_row(
            "SELECT url, username, password, passphrase, keep, auto, last_at, last_hash, last_error
             FROM webdav",
            [],
            |row| {
                Ok(Config {
                    url: row.get(0)?,
                    username: row.get(1)?,
                    password: row.get(2)?,
                    passphrase: row.get(3)?,
                    keep: row.get(4)?,
                    auto: row.get(5)?,
                    last_at: row.get(6)?,
                    last_hash: row.get(7)?,
                    last_error: row.get(8)?,
                })
            },
        )
        .optional()?)
}

impl App {
    pub fn webdav(&self) -> Result<Option<WebdavInfo>> {
        Ok(read_config(&self.conn())?.map(|config| WebdavInfo {
            url: config.url,
            username: config.username,
            keep: config.keep,
            auto: config.auto,
            last_at: config.last_at,
            last_error: config.last_error,
        }))
    }

    pub fn save_webdav(&self, input: WebdavInput) -> Result<()> {
        let url = parse_base(&input.url)?;
        if !KEEP_RANGE.contains(&input.keep) {
            return invalid("保留份數必須是 1 到 100");
        }
        let conn = self.conn();
        let old = read_config(&conn)?;
        let username = input.username.trim().to_owned();
        if username.contains(':') {
            return invalid("帳號不可含有冒號");
        }
        let password = match (input.password, &old) {
            (Some(password), _) => password,
            // 換了主機或帳號還沿用舊密碼，等於把密碼送給另一台伺服器。
            (None, Some(old)) if same_login(&old.url, &url) && old.username == username => {
                old.password.clone()
            }
            (None, _) => return invalid("請輸入 WebDAV 密碼"),
        };
        let passphrase = match (input.passphrase, &old) {
            (Some(passphrase), _) if passphrase.chars().count() < MIN_PASSPHRASE => {
                return invalid(format!("備份密碼至少要 {MIN_PASSPHRASE} 個字"));
            }
            (Some(passphrase), _) => passphrase,
            (None, Some(old)) => old.passphrase.clone(),
            (None, None) => return invalid("請設定備份密碼"),
        };
        // 換了位置或備份密碼，就要重新備份一次。
        let same = old
            .as_ref()
            .filter(|old| old.url == url.as_str() && old.passphrase == passphrase);
        conn.execute(
            "INSERT OR REPLACE INTO webdav (id, url, username, password, passphrase, keep, auto,
                last_at, last_hash) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                url.as_str(),
                username,
                password,
                passphrase,
                input.keep,
                input.auto,
                same.and_then(|old| old.last_at),
                same.and_then(|old| old.last_hash.clone()),
            ],
        )?;
        Ok(())
    }

    /// 移除這台電腦上的設定；遠端的備份不動。
    pub fn clear_webdav(&self) -> Result<()> {
        self.conn().execute("DELETE FROM webdav", [])?;
        Ok(())
    }

    pub fn test_webdav(&self) -> Result<()> {
        Dav::new(&self.webdav_config()?)?.prepare().map(|_| ())
    }

    pub fn backup_webdav(&self) -> Result<()> {
        let config = self.webdav_config()?;
        self.upload(&config)
    }

    /// 需要時備份：已開啟自動備份、內容有變更，且距離上次超過一天。回傳是否有備份。
    pub fn auto_webdav(&self) -> Result<bool> {
        let config = {
            let conn = self.conn();
            let Some(config) = read_config(&conn)?.filter(|config| config.auto) else {
                return Ok(false);
            };
            // 時鐘被調回過去時，`last_at` 會在未來，此時也要備份。
            let recent = config
                .last_at
                .is_some_and(|last| (0..DAY).contains(&(now() - last)));
            if recent || config.last_hash == Some(package::fingerprint(&conn)?) {
                return Ok(false);
            }
            config
        };
        self.upload(&config)?;
        Ok(true)
    }

    fn webdav_config(&self) -> Result<Config> {
        match read_config(&self.conn())? {
            Some(config) => Ok(config),
            None => invalid("還沒有設定 WebDAV"),
        }
    }

    fn upload(&self, config: &Config) -> Result<()> {
        let Ok(_running) = self.uploading.try_lock() else {
            return invalid("正在備份中，請稍候");
        };
        let time = now();
        let result: Result<String> = (|| {
            // 打包完就放開資料庫，上傳時不影響操作。
            let (bytes, hash) = {
                let conn = self.conn();
                let bytes = self.pack(&conn, false, time)?;
                (bytes, package::fingerprint(&conn)?)
            };
            let sealed = vault::encrypt(&bytes, &config.passphrase)?;
            Dav::new(config)?.upload(time, &sealed, config.keep as usize)?;
            Ok(hash)
        })();
        let conn = self.conn();
        // 上傳期間若改了設定，這次的結果不屬於新的位置。
        match &result {
            Ok(hash) => conn.execute(
                "UPDATE webdav SET last_at = ?1, last_hash = ?2, last_error = NULL
                 WHERE url = ?3 AND passphrase = ?4",
                params![time, hash, config.url, config.passphrase],
            )?,
            Err(error) => conn.execute(
                "UPDATE webdav SET last_error = ?1 WHERE url = ?2",
                params![error.to_string(), config.url],
            )?,
        };
        result.map(|_| ())
    }

    /// 由新到舊；`local` 為 `true` 時列出這台電腦的還原點。
    pub fn library_backups(&self, local: bool) -> Result<Vec<LibraryBackup>> {
        let mut found = if local {
            self.snapshots()
        } else {
            Dav::new(&self.webdav_config()?)?
                .list()?
                .unwrap_or_default()
        };
        found.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(found)
    }

    /// 取得並解開一份備份，等使用者確認。密碼不對時為 `None`；沒有指定密碼時用已儲存的。
    pub fn open_library_backup(
        &self,
        local: bool,
        id: &str,
        passphrase: Option<&str>,
    ) -> Result<Option<LibraryPreview>> {
        if created_at(id).is_none() {
            return invalid("找不到這份備份");
        }
        self.close_library_backup();
        let bytes = if local {
            let path = self.snapshot_dir().join(id);
            fs::read(&path).at(&path)?
        } else {
            let config = self.webdav_config()?;
            let sealed = Dav::new(&config)?.download(id)?;
            let passphrase = passphrase.unwrap_or(&config.passphrase);
            match vault::decrypt(&sealed, passphrase)? {
                Some(bytes) => bytes,
                None => return Ok(None),
            }
        };
        let package = Package::open(bytes)?;
        let id = rand_id()?;
        let preview = package.preview(id);
        *self.opened() = Some(Opened { id, package });
        Ok(Some(preview))
    }

    /// 以開啟的備份取代目前的庫；先在本機留一個還原點。
    pub fn restore_library(&self, id: u64) -> Result<()> {
        // 用掉就捨棄；失敗時要重新開啟，不會拿處理到一半的內容再試。
        let opened = self.opened().take().filter(|opened| opened.id == id);
        let Some(Opened { mut package, .. }) = opened else {
            return invalid("備份已關閉，請重新選擇");
        };
        let conn = self.conn();
        self.save_snapshot(&conn)?;
        self.replace(&conn, &mut package)?;
        self.collect_garbage(&conn);
        Ok(())
    }

    /// 捨棄開啟的備份，釋放記憶體。
    pub fn close_library_backup(&self) {
        *self.opened() = None;
    }

    fn opened(&self) -> MutexGuard<'_, Option<Opened>> {
        self.opened.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn snapshots(&self) -> Vec<LibraryBackup> {
        let entries = fs::read_dir(self.snapshot_dir()).into_iter().flatten();
        entries
            .flatten()
            .filter_map(|entry| {
                let id = entry.file_name().into_string().ok()?;
                Some(LibraryBackup {
                    created_at: created_at(&id)?,
                    id,
                    local: true,
                    size: Some(entry.metadata().ok()?.len()),
                })
            })
            .collect()
    }

    fn save_snapshot(&self, conn: &Connection) -> Result<()> {
        let time = now();
        let bytes = self.pack(conn, true, time)?;
        let dir = self.snapshot_dir();
        fs::create_dir_all(&dir).at(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).at(&dir)?;
        file.write_all(&bytes).at(&dir)?;
        file.as_file().sync_all().at(&dir)?;
        let path = dir.join(file_name(time)?);
        file.persist(&path).map_err(|error| error.error).at(&path)?;
        let mut old = self.snapshots();
        old.sort_by(|a, b| b.id.cmp(&a.id));
        for item in old.iter().skip(SNAPSHOTS_KEPT).rev().take(1) {
            let _ = files::remove(&dir.join(&item.id));
        }
        Ok(())
    }
}

fn rand_id() -> Result<u64> {
    let mut bytes = [0; 8];
    if getrandom::fill(&mut bytes).is_err() {
        return invalid("作業系統無法產生亂數");
    }
    // 介面的數字只能精確表示到 53 位元。
    Ok(u64::from_le_bytes(bytes) >> 11)
}

/// `skillscope-<時間>-<代碼>.bak`；代碼避免兩台電腦同時備份時互相覆蓋。
fn file_name(time: i64) -> Result<String> {
    let code = rand_id()? & 0xff_ffff;
    Ok(format!("{PREFIX}{time:010}-{code:06x}{SUFFIX}"))
}

/// 名稱不符合自己的格式時為 `None`。
fn created_at(name: &str) -> Option<i64> {
    let (time, code) = name
        .strip_prefix(PREFIX)?
        .strip_suffix(SUFFIX)?
        .split_once('-')?;
    let digits = time.len() == 10 && time.bytes().all(|byte| byte.is_ascii_digit());
    let hex = code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_hexdigit());
    (digits && hex).then(|| time.parse().ok())?
}

fn parse_base(input: &str) -> Result<Url> {
    let input = input.trim();
    if input.is_empty() {
        return invalid("請輸入 WebDAV 網址");
    }
    let Ok(mut url) = Url::parse(input) else {
        return invalid("WebDAV 網址不正確，請以 https:// 開頭");
    };
    let Some(host) = url.host() else {
        return invalid("WebDAV 網址不正確，請以 https:// 開頭");
    };
    match url.scheme() {
        "https" => {}
        // 帳號密碼會以明文傳送，只允許在自己的網路內使用。
        "http" if is_local(&host) => {}
        "http" => return invalid("http 只能用在區域網路，網際網路上的 WebDAV 請使用 https"),
        _ => return invalid("WebDAV 網址必須以 https:// 開頭"),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return invalid("請把帳號與密碼填在各自的欄位，不要放在網址中");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return invalid("WebDAV 網址不可含有 ? 或 #");
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

fn is_local(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Host::Ipv6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name == "localhost"
                || !name.contains('.')
                || [".local", ".lan", ".home.arpa"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
        }
    }
}

fn same_login(old: &str, new: &Url) -> bool {
    Url::parse(old).is_ok_and(|old| old.origin() == new.origin())
}

struct Dav {
    agent: ureq::Agent,
    folder: Url,
    authorization: String,
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

impl Dav {
    fn new(config: &Config) -> Result<Self> {
        let folder = parse_base(&config.url)?.join(&format!("{FOLDER}/"));
        let Ok(folder) = folder else {
            return invalid("WebDAV 網址不正確");
        };
        let agent = ureq::Agent::config_builder()
            .allow_non_standard_methods(true)
            .http_status_as_error(false)
            // 不跟隨轉向：可能把帳號密碼送到別的主機，也可能從 https 變成 http。
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(300)))
            .user_agent(concat!("SkillScope/", env!("CARGO_PKG_VERSION")))
            .tls_config(remote::tls())
            .build()
            .new_agent();
        let login = format!("{}:{}", config.username, config.password);
        let login = base64::engine::general_purpose::STANDARD.encode(login);
        Ok(Self {
            agent,
            folder,
            authorization: format!("Basic {login}"),
        })
    }

    fn send(&self, method: &str, name: &str, body: Option<&[u8]>) -> Result<Reply> {
        let Ok(url) = self.folder.join(name) else {
            return invalid("WebDAV 網址不正確");
        };
        let mut request = Request::builder()
            .method(method)
            .uri(url.as_str())
            .header("Authorization", &self.authorization);
        if method == "PROPFIND" {
            request = request.header("Depth", "1");
        }
        let response = match body {
            Some(body) => request
                .header("Content-Type", "application/octet-stream")
                .body(body)
                .map_err(ureq::Error::from)
                .and_then(|request| self.agent.run(request)),
            None => request
                .body(())
                .map_err(ureq::Error::from)
                .and_then(|request| self.agent.run(request)),
        };
        let reply = response.and_then(|response| {
            let status = response.status().as_u16();
            let body = response
                .into_body()
                .into_with_config()
                .limit(MAX_PACKAGE + (1 << 20))
                .read_to_vec()?;
            Ok(Reply { status, body })
        });
        match reply {
            Ok(reply) => Ok(reply),
            Err(ureq::Error::BodyExceedsLimit(_)) => invalid("備份檔過大"),
            Err(ureq::Error::Timeout(_)) => invalid("WebDAV 伺服器沒有回應"),
            Err(ureq::Error::HostNotFound) => invalid("找不到 WebDAV 伺服器，請檢查網址與網路"),
            Err(error) => invalid(format!("無法連線到 WebDAV 伺服器：{error}")),
        }
    }

    /// 資料夾不存在時為 `None`。
    fn list(&self) -> Result<Option<Vec<LibraryBackup>>> {
        let reply = self.send("PROPFIND", "", None)?;
        match reply.status {
            207 | 200 => parse_list(&reply.body).map(Some),
            404 | 409 => Ok(None),
            status => fail("讀取備份清單", status),
        }
    }

    fn prepare(&self) -> Result<Vec<LibraryBackup>> {
        if let Some(found) = self.list()? {
            return Ok(found);
        }
        let status = self.send("MKCOL", "", None)?.status;
        if status == 409 || status == 404 {
            return invalid("WebDAV 網址指向的資料夾不存在，請先建立");
        }
        if !(200..300).contains(&status) {
            return fail("建立資料夾", status);
        }
        Ok(Vec::new())
    }

    fn upload(&self, time: i64, bytes: &[u8], keep: usize) -> Result<()> {
        self.prepare()?;
        let name = file_name(time)?;
        let status = self.send("PUT", &name, Some(bytes))?.status;
        if !(200..300).contains(&status) {
            return fail("上傳", status);
        }
        // 確認新的一份完整存在，才能清掉舊的。
        let mut found = self.list()?.unwrap_or_default();
        let complete = found
            .iter()
            .any(|item| item.id == name && item.size.is_none_or(|size| size == bytes.len() as u64));
        if !complete {
            return invalid("上傳後在伺服器上找不到完整的備份檔，請再試一次");
        }
        found.retain(|item| item.id != name);
        found.sort_by(|a, b| b.id.cmp(&a.id));
        let old = found.iter().skip(keep.saturating_sub(1)).rev();
        for item in old.take(PRUNED_PER_BACKUP) {
            // 清不掉不影響這次備份，留待下次。
            let _ = self.send("DELETE", &item.id, None);
        }
        Ok(())
    }

    fn download(&self, name: &str) -> Result<Vec<u8>> {
        let reply = self.send("GET", name, None)?;
        match reply.status {
            200 => Ok(reply.body),
            404 => invalid("找不到這份備份，可能已被清理"),
            status => fail("下載", status),
        }
    }
}

fn fail<T>(action: &str, status: u16) -> Result<T> {
    let reason = match status {
        300..=399 => "伺服器要求轉向其他網址，請填入最終的網址",
        401 => "帳號或密碼不正確；有些服務要使用「應用程式密碼」",
        403 => "沒有這個資料夾的讀寫權限",
        405 | 501 => "這個網址不支援 WebDAV",
        413 | 507 => "檔案過大，或伺服器空間不足",
        423 => "檔案被鎖定，請稍後再試",
        429 | 503 => "伺服器忙碌，請稍後再試",
        _ => "伺服器回報錯誤",
    };
    invalid(format!("WebDAV {action}失敗：{reason}（{status}）"))
}

/// 只取出名稱符合自己格式的檔案。
fn parse_list(body: &[u8]) -> Result<Vec<LibraryBackup>> {
    let document = std::str::from_utf8(body)
        .ok()
        .and_then(|text| roxmltree::Document::parse(text).ok());
    let Some(document) = document else {
        return invalid("看不懂伺服器的回應，請確認網址是 WebDAV 的位置");
    };
    let named = |name: &'static str| {
        move |node: &roxmltree::Node<'_, '_>| {
            node.tag_name().namespace() == Some("DAV:") && node.tag_name().name() == name
        }
    };
    if !named("multistatus")(&document.root_element()) {
        return invalid("看不懂伺服器的回應，請確認網址是 WebDAV 的位置");
    }
    Ok(document
        .descendants()
        .filter(named("response"))
        .filter_map(|response| {
            let href = response.descendants().find(named("href"))?.text()?;
            let id = href.trim().rsplit('/').next()?.to_owned();
            let size = response
                .descendants()
                .find(named("getcontentlength"))
                .and_then(|node| node.text()?.trim().parse().ok());
            Some(LibraryBackup {
                created_at: created_at(&id)?,
                id,
                local: false,
                size,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_addresses() {
        let ok = |input| parse_base(input).unwrap().to_string();
        assert_eq!(
            ok("https://dav.example.com/dav"),
            "https://dav.example.com/dav/"
        );
        assert_eq!(
            ok(" https://nas.example.com:5006/備份/ "),
            "https://nas.example.com:5006/%E5%82%99%E4%BB%BD/"
        );
        for local in [
            "http://192.168.1.2/dav",
            "http://localhost:8080",
            "http://nas/dav",
            "http://nas.local/dav",
            "http://[::1]/",
        ] {
            assert!(parse_base(local).is_ok(), "{local}");
        }
        for bad in [
            "",
            "dav.example.com/dav",
            "ftp://nas/dav",
            "http://dav.example.com/dav",
            "http://8.8.8.8/dav",
            "https://user:pass@dav.example.com/",
            "https://dav.example.com/?token=abc",
        ] {
            assert!(parse_base(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn lists_only_own_files() {
        let body = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:">
<D:response><D:href>/dav/SkillScope/</D:href></D:response>
<D:response><D:href>https://h/dav/SkillScope/skillscope-1798200000-00ab12.bak</D:href>
<D:propstat><D:prop><D:getcontentlength>42</D:getcontentlength></D:prop></D:propstat></D:response>
<D:response><D:href>/dav/SkillScope/photo.jpg</D:href></D:response>
<D:response><D:href>/dav/SkillScope/skillscope-notes.bak</D:href></D:response>
</D:multistatus>"#;
        let found = parse_list(body.as_bytes()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].created_at, found[0].size),
            (1_798_200_000, Some(42))
        );
        assert!(parse_list(b"<html></html>").is_err());
        assert!(parse_list(b"not xml").is_err());
        assert_eq!(
            created_at(&file_name(1_798_200_000).unwrap()),
            Some(1_798_200_000)
        );
        assert_eq!(created_at("skillscope-1798200000-../..x.bak"), None);
    }
}
