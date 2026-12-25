//! 檢查 GitHub 上是否有新版本。只讀取版本資訊，不下載也不執行安裝檔。

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Result, invalid, remote};

const LATEST: &str = "https://api.github.com/repos/D1074181045/SkillScope/releases/latest";
const PAGE: &str = "https://github.com/D1074181045/SkillScope/releases/tag/v";
const MAX_REPLY: u64 = 1 << 20;

/// 比目前新的版本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Update {
    pub version: String,
    /// 發布頁的說明，Markdown 格式。
    pub notes: String,
    pub published_at: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    published_at: Option<String>,
}

/// 查詢最新的正式版本；已是最新時為 `None`。草稿與測試版不會列入。
pub fn check_update() -> Result<Option<Update>> {
    check(LATEST, env!("CARGO_PKG_VERSION"))
}

/// 版本的發布頁。網址由固定的位置組成，不採用回應中的網址，避免開啟別的網站。
pub fn release_page(version: &str) -> Result<String> {
    let [major, minor, patch] = parse(version)?;
    Ok(format!("{PAGE}{major}.{minor}.{patch}"))
}

fn check(url: &str, current: &str) -> Result<Option<Update>> {
    let agent = ureq::Agent::config_builder()
        .https_only(url.starts_with("https:"))
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("SkillScope/", env!("CARGO_PKG_VERSION")))
        .tls_config(remote::tls())
        .build()
        .new_agent();
    let request = agent
        .get(url)
        .header("Accept", "application/vnd.github+json");
    let reply = request.call().and_then(|response| {
        let body = response.into_body().into_with_config();
        body.limit(MAX_REPLY).read_to_vec()
    });
    let bytes = match reply {
        Ok(bytes) => bytes,
        Err(ureq::Error::StatusCode(404)) => return invalid("GitHub 上找不到已發布的版本"),
        // 沒有登入時以對外的 IP 計算次數，公司網路可能共用同一個額度。
        Err(ureq::Error::StatusCode(403 | 429)) => {
            return invalid("GitHub 暫時限制查詢次數，請稍後再試");
        }
        Err(ureq::Error::Timeout(_)) => return invalid("GitHub 沒有回應，請稍後再試"),
        Err(ureq::Error::HostNotFound) => return invalid("無法連線到 GitHub，請檢查網路"),
        Err(error) => return invalid(format!("無法取得版本資訊：{error}")),
    };
    let Ok(release) = serde_json::from_slice::<Release>(&bytes) else {
        return invalid("GitHub 回傳的版本資訊無法辨識");
    };
    let latest = parse(&release.tag_name)?;
    if latest <= parse(current)? {
        return Ok(None);
    }
    let [major, minor, patch] = latest;
    Ok(Some(Update {
        version: format!("{major}.{minor}.{patch}"),
        notes: release.body.unwrap_or_default(),
        published_at: release.published_at,
    }))
}

/// 以數字比較，`0.10.0` 才會比 `0.9.0` 新。
fn parse(version: &str) -> Result<[u32; 3]> {
    let text = version.strip_prefix('v').unwrap_or(version);
    let parts: Vec<_> = text.split('.').map(str::parse).collect();
    match parts[..] {
        [Ok(major), Ok(minor), Ok(patch)] => Ok([major, minor, patch]),
        _ => invalid("GitHub 上的版本號無法辨識"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    /// 只聽本機、回應一次的伺服器；回傳網址，以及收到的請求。
    fn serve(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/latest", listener.local_addr().unwrap());
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let head: Vec<_> = lines
                .map_while(|line| line.ok())
                .take_while(|line| !line.is_empty())
                .collect();
            stream.write_all(reply.as_bytes()).unwrap();
            head.join("\n")
        });
        (url, handle)
    }

    fn message(status: &str, body: &str) -> String {
        let (url, server) = serve(status, body);
        let error = check(&url, "0.3.1").unwrap_err().to_string();
        server.join().unwrap();
        error
    }

    #[test]
    fn compares_versions_as_numbers() {
        assert!(parse("0.10.0").unwrap() > parse("v0.9.9").unwrap());
        assert!(parse("1.0.0").unwrap() > parse("0.99.99").unwrap());
        for bad in ["", "1.0", "1.0.0.0", "1.0.0-beta", "1.0.x", "vv1.0.0"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reports_only_newer_releases() {
        let release = r#"{"tag_name":"v0.10.0","body":"新功能","published_at":"2026-12-25T10:33:26Z","html_url":"https://example.com/"}"#;
        let (url, server) = serve("200 OK", release);
        let update = check(&url, "0.9.1").unwrap().unwrap();
        assert_eq!(update.version, "0.10.0");
        assert_eq!(update.notes, "新功能");
        let head = server.join().unwrap().to_lowercase();
        assert!(head.contains("user-agent: skillscope/"));
        assert!(!head.contains("authorization") && !head.contains("cookie"));

        for current in ["0.10.0", "0.11.0"] {
            let (url, server) = serve("200 OK", release);
            assert_eq!(check(&url, current).unwrap(), None);
            server.join().unwrap();
        }
        // 沒有寫說明的版本，GitHub 會回傳 null。
        let (url, server) = serve("200 OK", r#"{"tag_name":"v9.0.0","body":null}"#);
        assert_eq!(check(&url, "0.3.1").unwrap().unwrap().notes, "");
        server.join().unwrap();
    }

    #[test]
    fn explains_failures() {
        assert!(message("404 Not Found", "{}").contains("找不到已發布"));
        assert!(message("403 Forbidden", "{}").contains("限制查詢"));
        assert!(message("429 Too Many Requests", "{}").contains("限制查詢"));
        assert!(message("200 OK", "<html>").contains("無法辨識"));
        assert!(message("200 OK", r#"{"tag_name":"nightly"}"#).contains("無法辨識"));
    }

    #[test]
    fn opens_only_its_own_release_page() {
        assert_eq!(
            release_page("0.4.0").unwrap(),
            "https://github.com/D1074181045/SkillScope/releases/tag/v0.4.0"
        );
        for bad in ["../../x", "0.4.0/../..", "https://example.com", "0.4.0?x"] {
            assert!(release_page(bad).is_err(), "{bad}");
        }
    }
}
