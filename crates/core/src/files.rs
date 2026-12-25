//! 檔案處理：受限制的複製、解壓縮、內容雜湊與原子寫入。

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::model::SkillFile;
use crate::{IoContext, Result, invalid};

#[derive(Clone, Copy)]
pub struct Limits {
    pub files: usize,
    pub bytes: u64,
}

pub const SKILL_LIMITS: Limits = Limits {
    files: 2_000,
    bytes: 100 << 20,
};
pub const ASSET_LIMITS: Limits = Limits {
    files: 50_000,
    bytes: 1 << 30,
};

struct Budget {
    limits: Limits,
    files: usize,
    bytes: u64,
}

impl Budget {
    fn new(limits: Limits) -> Self {
        Self {
            limits,
            files: 0,
            bytes: 0,
        }
    }

    fn add(&mut self, bytes: u64) -> Result<()> {
        self.files += 1;
        self.bytes += bytes;
        if self.files > self.limits.files || self.bytes > self.limits.bytes {
            return invalid(format!(
                "內容過大：上限為 {} 個檔案、{} MB",
                self.limits.files,
                self.limits.bytes >> 20
            ));
        }
        Ok(())
    }
}

/// 不屬於內容的檔案：匯入時略過，計算雜湊時也忽略。
pub fn is_ignored(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".DS_Store" | "Thumbs.db" | "__pycache__" | "__MACOSX"
    )
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    hex(&digest(bytes))
}

fn sorted_entries(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).at(dir)? {
        let entry = entry.at(dir)?;
        let Ok(name) = entry.file_name().into_string() else {
            return invalid(format!(
                "檔名含有無法辨識的字元：{}",
                entry.path().display()
            ));
        };
        if !is_ignored(&name) {
            entries.push((name, entry.path()));
        }
    }
    entries.sort();
    Ok(entries)
}

fn walk(
    dir: &Path,
    prefix: &str,
    visit: &mut dyn FnMut(String, &Path) -> Result<()>,
) -> Result<()> {
    for (name, path) in sorted_entries(dir)? {
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        // 不跟隨連結，避免迴圈或讀到資料夾之外。
        if fs::symlink_metadata(&path).at(&path)?.is_dir() {
            walk(&path, &relative, visit)?;
        } else {
            visit(relative, &path)?;
        }
    }
    Ok(())
}

pub fn list_files(dir: &Path) -> Result<Vec<SkillFile>> {
    let mut files = Vec::new();
    walk(dir, "", &mut |path, full| {
        files.push(SkillFile {
            path,
            size: fs::symlink_metadata(full).at(full)?.len(),
        });
        Ok(())
    })?;
    Ok(files)
}

/// 資料夾內容的雜湊；不存在時為 `None`。連結與單一檔案會得到不同於任何資料夾的值。
pub fn hash_dir(dir: &Path) -> Result<Option<String>> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).at(dir),
    };
    if !meta.is_dir() {
        return Ok(Some("not-a-directory".into()));
    }
    let mut hasher = ContentHasher::default();
    walk(dir, "", &mut |relative, path| {
        if fs::symlink_metadata(path).at(path)?.is_symlink() {
            hasher.link(&relative);
            return Ok(());
        }
        let mut file = fs::File::open(path).at(path)?;
        let mut inner = Sha256::new();
        let mut buffer = vec![0; 64 << 10];
        loop {
            let read = file.read(&mut buffer).at(path)?;
            if read == 0 {
                break;
            }
            inner.update(&buffer[..read]);
        }
        hasher.file(&relative, &inner.finalize());
        Ok(())
    })?;
    Ok(Some(hasher.finish()))
}

/// 資料夾內容的雜湊；檔案必須逐層依名稱排序後加入。
#[derive(Default)]
pub struct ContentHasher(Sha256);

impl ContentHasher {
    fn path(&mut self, path: &str) {
        self.0.update((path.len() as u64).to_le_bytes());
        self.0.update(path.as_bytes());
    }

    fn link(&mut self, path: &str) {
        self.path(path);
        self.0.update(b"link");
    }

    pub fn file(&mut self, path: &str, digest: &[u8]) {
        self.path(path);
        self.0.update(b"file");
        self.0.update(digest);
    }

    pub fn finish(self) -> String {
        hex(&self.0.finalize())
    }
}

pub fn digest(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

/// 複製資料夾。指向資料夾內檔案的連結會複製其內容；其他連結一律拒絕。
pub fn copy_dir(from: &Path, to: &Path, limits: Limits) -> Result<()> {
    let root = fs::canonicalize(from).at(from)?;
    copy_into(&root, from, to, &mut Budget::new(limits))
}

fn copy_into(root: &Path, from: &Path, to: &Path, budget: &mut Budget) -> Result<()> {
    fs::create_dir_all(to).at(to)?;
    for (name, path) in sorted_entries(from)? {
        let target = to.join(&name);
        let meta = fs::symlink_metadata(&path).at(&path)?;
        if meta.is_dir() {
            copy_into(root, &path, &target, budget)?;
            continue;
        }
        let mut source = path.clone();
        if meta.is_symlink() {
            source = fs::canonicalize(&path).at(&path)?;
            if !source.starts_with(root) || !source.is_file() {
                return invalid(format!("不支援指向外部或資料夾的連結：{}", path.display()));
            }
        }
        budget.add(fs::metadata(&source).at(&source)?.len())?;
        fs::copy(&source, &target).at(&source)?;
    }
    Ok(())
}

/// 解壓縮；拒絕跳出目標資料夾的路徑與連結，並以實際解出的大小計算上限。
pub fn unzip(archive: &Path, to: &Path, limits: Limits) -> Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).at(archive)?)?;
    let mut budget = Budget::new(limits);
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        let Some(relative) = entry.enclosed_name() else {
            return invalid(format!("壓縮檔含有不安全的路徑：{name}"));
        };
        if entry.is_symlink() {
            return invalid(format!("壓縮檔含有不支援的連結：{name}"));
        }
        if relative
            .components()
            .any(|part| part.as_os_str().to_str().is_none_or(is_ignored))
        {
            continue;
        }
        let target = to.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&target).at(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        let remaining = limits.bytes - budget.bytes;
        let mut file = fs::File::create_new(&target).at(&target)?;
        // 不採信標頭宣告的大小，避免壓縮炸彈。
        let written =
            std::io::copy(&mut (&mut entry).take(remaining + 1), &mut file).at(&target)?;
        budget.add(written)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::Permissions::from_mode((mode & 0o755) | 0o600);
            fs::set_permissions(&target, mode).at(&target)?;
        }
    }
    Ok(())
}

/// 建立指向資料夾的連結。Windows 用 junction，不需要系統管理員或開發人員模式。
pub fn link_dir(target: &Path, link: &Path) -> Result<()> {
    #[cfg(windows)]
    let result = junction::create(target, link);
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(target, link);
    result.at(link)
}

/// 連結指向的位置；不是連結時為 `None`。
pub fn read_link(path: &Path) -> Option<PathBuf> {
    let target = fs::read_link(path).ok()?;
    Some(dunce::simplified(&target).to_path_buf())
}

pub fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 刪除檔案或資料夾；若是連結（含 Windows junction），只移除連結本身。
pub fn remove(path: &Path) -> Result<()> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if meta.is_symlink() {
        fs::remove_file(path)
            .or_else(|_| fs::remove_dir(path))
            .at(path)
    } else if meta.is_dir() {
        fs::remove_dir_all(path).at(path)
    } else {
        fs::remove_file(path).at(path)
    }
}

pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    write_checked(path, content, || Ok(true)).map(|_| ())
}

/// 只在內容仍是 `original` 時取代；期間被其他程式改過則不寫入並回傳 `false`。
pub fn write_if_unchanged(path: &Path, content: &str, original: Option<&str>) -> Result<bool> {
    write_checked(path, content, || {
        Ok(read_optional(path)?.as_deref() == original)
    })
}

fn write_checked(path: &Path, content: &str, ready: impl FnOnce() -> Result<bool>) -> Result<bool> {
    // 設定檔若是連結，改寫它指向的檔案，保留連結。
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = resolved.as_path();
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).at(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).at(parent)?;
    file.write_all(content.as_bytes()).at(path)?;
    file.as_file().sync_all().at(path)?;
    #[cfg(unix)]
    {
        // tempfile 建立的權限是 0600；沿用既有檔案的權限，新檔維持 0600。
        if let Ok(meta) = fs::metadata(path) {
            file.as_file()
                .set_permissions(meta.permissions())
                .at(path)?;
        }
    }
    // 其他內容都準備好才檢查，讓檢查與取代之間的空檔盡量短。
    if !ready()? {
        return Ok(false);
    }
    file.persist(path).map_err(|error| error.error).at(path)?;
    Ok(true)
}

pub fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).at(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_overwrite_concurrent_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("config.json");
        assert!(write_if_unchanged(&path, "1", None).unwrap());
        assert!(!write_if_unchanged(&path, "2", None).unwrap());
        assert!(!write_if_unchanged(&path, "2", Some("0")).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), "1");
        assert!(write_if_unchanged(&path, "2", Some("1")).unwrap());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}
