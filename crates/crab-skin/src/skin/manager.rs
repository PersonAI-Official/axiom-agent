use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use crate::skin::error::{Result, SkinError};
use crate::skin::types::*;
use crate::skin::validate::*;

const MAX_ZIP_ENTRIES: usize = 500;
const MAX_ZIP_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ZIP_TOTAL_BYTES: u64 = 50 * 1024 * 1024;

/// 内置皮肤目录中的播种基线文件：记录上次播种时资源目录的内容指纹。
/// 仅用于自动更新的新旧内容对比，不参与皮肤列表与资源读取。
const BUILTIN_FINGERPRINT_FILE: &str = ".builtin-fingerprint";

/// FNV-1a 64 位哈希：跨 Rust 版本与进程稳定（标准库 DefaultHasher 无此保证），
/// 指纹只在同一输入上比对等值，无需抗碰撞
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 计算目录内容指纹：递归收集全部文件，按相对路径（`/` 分隔）排序后依次混入
/// 路径与文件字节。`skip_file` 为参与对比时需要忽略的文件名（如基线文件自身）。
fn dir_fingerprint(dir: &Path, skip_file: Option<&str>) -> Result<String> {
    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                collect_files(&path, out)?;
            } else {
                out.push(path);
            }
        }
        Ok(())
    }

    let mut files = Vec::new();
    collect_files(dir, &mut files)?;
    files.sort();
    let mut mixed: Vec<u8> = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(dir)
            .unwrap_or(&path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/");
        if skip_file == Some(rel.as_str()) {
            continue;
        }
        mixed.extend_from_slice(rel.as_bytes());
        mixed.push(0);
        mixed.extend_from_slice(&fs::read(&path)?);
        mixed.push(0);
    }
    Ok(format!("{:016x}", fnv1a64(&mixed)))
}

/// 读取皮肤目录中记录的播种基线指纹，缺失或读取失败返回 None
fn read_builtin_fingerprint(skin_dir: &Path) -> Option<String> {
    fs::read_to_string(skin_dir.join(BUILTIN_FINGERPRINT_FILE))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 将播种基线指纹写入皮肤目录
fn write_builtin_fingerprint(skin_dir: &Path, fingerprint: &str) -> Result<()> {
    fs::write(
        skin_dir.join(BUILTIN_FINGERPRINT_FILE),
        format!("{fingerprint}\n"),
    )?;
    Ok(())
}

pub struct SkinManager {
    root: PathBuf,
    install_lock: Mutex<()>,
    builtin_ids: Mutex<std::collections::HashSet<String>>,
}

impl SkinManager {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            install_lock: Mutex::new(()),
            builtin_ids: Mutex::new(std::collections::HashSet::new()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 是否为内置皮肤（默认皮肤或从内置皮肤目录播种的皮肤）
    pub fn is_builtin(&self, id: &str) -> bool {
        if id == DEFAULT_SKIN_ID {
            return true;
        }
        self.builtin_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(id)
    }

    /// 从内置皮肤目录（resources/skins）播种皮肤，并保证与内置内容自动同步：
    /// - 本地缺失的内置皮肤从资源目录复制；
    /// - 本地已存在时对比内容指纹（基线文件 `.builtin-fingerprint` 记录上次播种内容）：
    ///   应用内置内容有变化则原子刷新本地副本，内容未变化则保留（含用户/运行期的本地修改）；
    /// - 旧版本播种的副本无基线文件，直接与当前源内容比对，不一致即刷新（修复历史遗留的过期内置皮肤）。
    /// 内置皮肤 id 会被记录（用于卸载保护与列表标记）。单个皮肤损坏时跳过，不影响其他皮肤与启动流程。
    pub fn seed_builtin_skins(&self, source_dir: &Path) -> Result<()> {
        if !self.root.exists() {
            fs::create_dir_all(&self.root)?;
        }
        if !source_dir.is_dir() {
            return Ok(());
        }
        for entry in fs::read_dir(source_dir)? {
            let entry = entry?;
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let skin_json_path = dir.join("skin.json");
            if !skin_json_path.exists() {
                continue;
            }
            let manifest = match Self::read_manifest(&skin_json_path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            let source_fingerprint = dir_fingerprint(&dir, None)?;
            self.builtin_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(manifest.id.clone());
            let target = self.root.join(&manifest.id);
            if target.join("skin.json").exists() {
                let needs_refresh = match read_builtin_fingerprint(&target) {
                    Some(stored) => stored != source_fingerprint,
                    // 无基线文件（旧版本播种）：与当前源内容比对，一致时仅补写基线
                    None => {
                        if dir_fingerprint(&target, Some(BUILTIN_FINGERPRINT_FILE))?
                            == source_fingerprint
                        {
                            write_builtin_fingerprint(&target, &source_fingerprint)?;
                            false
                        } else {
                            true
                        }
                    }
                };
                if !needs_refresh {
                    continue;
                }
                self.refresh_builtin_skin(&dir, &manifest.id, &source_fingerprint)?;
            } else {
                Self::copy_dir_recursive(&dir, &target)?;
                write_builtin_fingerprint(&target, &source_fingerprint)?;
            }
        }
        Ok(())
    }

    /// 用资源目录内容原子替换本地内置皮肤副本（.tmp-* 暂存 + .bak-* 回滚），并写入新基线
    fn refresh_builtin_skin(
        &self,
        source: &Path,
        id: &str,
        source_fingerprint: &str,
    ) -> Result<()> {
        let tmp_dir = self.root.join(format!(".tmp-{}", id));
        if tmp_dir.exists() {
            fs::remove_dir_all(&tmp_dir)?;
        }
        fs::create_dir_all(&tmp_dir)?;
        let fill_result = (|| -> Result<()> {
            Self::copy_dir_recursive(source, &tmp_dir)?;
            write_builtin_fingerprint(&tmp_dir, source_fingerprint)
        })();
        match fill_result {
            Ok(()) => self.finalize_install(&tmp_dir, id),
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp_dir);
                Err(e)
            }
        }
    }

    fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let path = entry.path();
            let out = dst.join(entry.file_name());
            if path.is_dir() {
                Self::copy_dir_recursive(&path, &out)?;
            } else {
                fs::copy(&path, &out)?;
            }
        }
        Ok(())
    }

    pub fn ensure_default(&self) -> Result<()> {
        if !self.root.exists() {
            fs::create_dir_all(&self.root)?;
        }
        let default_dir = self.root.join(DEFAULT_SKIN_ID);
        if !default_dir.join("skin.json").exists() {
            fs::create_dir_all(&default_dir)?;
            fs::write(default_dir.join("skin.json"), DEFAULT_SKIN_JSON)?;
        }
        if !self.root.join("active.json").exists() {
            self.write_active_id(DEFAULT_SKIN_ID)?;
        }
        Ok(())
    }

    pub fn list_skins(&self) -> Result<Vec<SkinInfo>> {
        let mut skins = Vec::new();
        if !self.root.exists() {
            return Ok(skins);
        }
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let dir_name = entry.file_name().to_string_lossy().to_string();
            if dir_name.starts_with(".tmp-") || dir_name.starts_with(".bak-") {
                continue;
            }
            let skin_json_path = dir.join("skin.json");
            if !skin_json_path.exists() {
                continue;
            }
            match Self::read_manifest(&skin_json_path) {
                Ok(manifest) => skins.push(manifest.to_info(&dir)),
                Err(e) => skins.push(SkinInfo {
                    id: dir_name.clone(),
                    name: dir_name,
                    version: String::new(),
                    author: None,
                    description: None,
                    tags: Vec::new(),
                    tagline: None,
                    has_preview: dir.join("preview.png").exists(),
                    preview_url: None,
                    error: Some(e.to_string()),
                }),
            }
        }
        skins.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(skins)
    }

    fn read_manifest(path: &Path) -> Result<SkinManifest> {
        let content = fs::read_to_string(path)?;
        let value: serde_json::Value = serde_json::from_str(&content)
            .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json解析失败: {}", e)))?;
        SkinManifest::parse(&value)
    }

    pub fn get_skin(&self, id: &str) -> Result<(SkinInfo, serde_json::Value)> {
        let value = self.load_skin_value(id)?;
        let manifest = SkinManifest::parse(&value)?;
        let info = manifest.to_info(&self.root.join(id));
        Ok((info, value))
    }

    pub fn active_id(&self) -> String {
        let active_path = self.root.join("active.json");
        if let Ok(content) = fs::read_to_string(&active_path) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(id) = value.get("active").and_then(|v| v.as_str()) {
                    if is_valid_id(id) && self.root.join(id).join("skin.json").exists() {
                        return id.to_string();
                    }
                }
            }
        }
        DEFAULT_SKIN_ID.to_string()
    }

    pub fn get_active_skin(&self) -> Result<(SkinInfo, serde_json::Value)> {
        let id = self.active_id();
        match self.get_skin(&id) {
            Ok(result) => Ok(result),
            Err(_) if id != DEFAULT_SKIN_ID => self.get_skin(DEFAULT_SKIN_ID),
            Err(e) => Err(e),
        }
    }

    pub fn activate_skin(&self, id: &str) -> Result<()> {
        let (_, value) = self.get_skin(id)?;
        Self::validate_skin_json(&value)?;
        self.write_active_id(id)
    }

    pub fn install(&self, zip_bytes: &[u8]) -> Result<SkinInfo> {
        self.install_with_overwrite(zip_bytes, true)
    }

    pub fn install_with_overwrite(
        &self,
        zip_bytes: &[u8],
        allow_overwrite: bool,
    ) -> Result<SkinInfo> {
        if zip_bytes.len() as u64 > MAX_ZIP_INPUT_BYTES {
            return Err(SkinError::TooLarge(format!(
                "ZIP包大小{}字节，超过上限{}字节",
                zip_bytes.len(),
                MAX_ZIP_INPUT_BYTES
            )));
        }
        let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))?;
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(SkinError::TooLarge(format!(
                "ZIP条目数{}，超过上限{}",
                archive.len(),
                MAX_ZIP_ENTRIES
            )));
        }

        let mut rel_paths: Vec<PathBuf> = Vec::with_capacity(archive.len());
        for i in 0..archive.len() {
            let file = archive.by_index(i)?;
            let raw_name = file.name().to_string();
            let rel = file.enclosed_name().ok_or_else(|| {
                SkinError::InvalidResourcePath(format!("ZIP条目路径不安全: {}", raw_name))
            })?;
            rel_paths.push(rel);
        }

        // 支持把整个文件夹压缩成 ZIP 的情况：所有条目位于同一个顶层目录下时自动剥离该前缀
        let prefix = if rel_paths
            .iter()
            .any(|p| p.as_path() == Path::new("skin.json"))
        {
            PathBuf::new()
        } else {
            let mut top_dirs = std::collections::BTreeSet::new();
            for p in &rel_paths {
                let is_nested_skin_json = p.file_name().map(|n| n == "skin.json").unwrap_or(false)
                    && p.components().count() == 2;
                if is_nested_skin_json {
                    if let Some(Component::Normal(dir)) = p.components().next() {
                        top_dirs.insert(dir.to_os_string());
                    }
                }
            }
            let single_dir = top_dirs.len() == 1
                && rel_paths.iter().all(|p| {
                    let mut components = p.components();
                    matches!(components.next(), Some(Component::Normal(dir)) if Some(dir) == top_dirs.iter().next().map(|d| d.as_os_str()))
                });
            if single_dir {
                PathBuf::from(top_dirs.iter().next().unwrap())
            } else {
                return Err(SkinError::InvalidSkinJson(
                    "ZIP包缺少skin.json（请直接压缩皮肤文件，或确保ZIP内只有一个皮肤文件夹）"
                        .into(),
                ));
            }
        };

        let skin_json_rel = prefix.join("skin.json");
        let mut skin_json_str: Option<String> = None;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            let raw_name = file.name().to_string();
            let rel = file.enclosed_name().ok_or_else(|| {
                SkinError::InvalidResourcePath(format!("ZIP条目路径不安全: {}", raw_name))
            })?;
            if rel == skin_json_rel {
                let mut content = String::new();
                file.read_to_string(&mut content)?;
                skin_json_str = Some(content);
                break;
            }
        }
        let skin_json_str =
            skin_json_str.ok_or_else(|| SkinError::InvalidSkinJson("ZIP包缺少skin.json".into()))?;
        let value: serde_json::Value = serde_json::from_str(&skin_json_str)
            .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json解析失败: {}", e)))?;
        let manifest = SkinManifest::parse(&value)?;
        let id = manifest.id.clone();

        if !allow_overwrite && self.root.join(&id).exists() {
            return Err(SkinError::AlreadyExists(id));
        }

        let _guard = self.lock_install();

        let tmp_dir = self.root.join(format!(".tmp-{}", id));
        if tmp_dir.exists() {
            fs::remove_dir_all(&tmp_dir)?;
        }
        fs::create_dir_all(&tmp_dir)?;

        let extract_result = self.extract_zip(&mut archive, &tmp_dir, &prefix);
        match extract_result {
            Ok(()) => {
                let info = manifest.to_info(&tmp_dir);
                self.finalize_install(&tmp_dir, &id)?;
                Ok(info)
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp_dir);
                Err(e)
            }
        }
    }

    pub fn install_from_path(&self, path: &Path) -> Result<SkinInfo> {
        let meta = fs::metadata(path)?;
        if meta.len() > MAX_ZIP_INPUT_BYTES {
            return Err(SkinError::TooLarge(format!(
                "ZIP包大小{}字节，超过上限{}字节",
                meta.len(),
                MAX_ZIP_INPUT_BYTES
            )));
        }
        let bytes = fs::read(path)?;
        self.install(&bytes)
    }

    pub fn install_files(
        &self,
        skin_json_str: &str,
        preview_png: Option<Vec<u8>>,
    ) -> Result<SkinInfo> {
        let value: serde_json::Value = serde_json::from_str(skin_json_str)
            .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json解析失败: {}", e)))?;
        let manifest = SkinManifest::parse(&value)?;
        let id = manifest.id.clone();

        if let Some(ref png) = preview_png {
            if png.len() as u64 > MAX_ZIP_FILE_BYTES {
                return Err(SkinError::TooLarge(format!(
                    "preview.png大小{}字节，超过上限{}字节",
                    png.len(),
                    MAX_ZIP_FILE_BYTES
                )));
            }
        }

        let _guard = self.lock_install();

        let tmp_dir = self.root.join(format!(".tmp-{}", id));
        if tmp_dir.exists() {
            fs::remove_dir_all(&tmp_dir)?;
        }
        fs::create_dir_all(&tmp_dir)?;

        let write_result = (|| -> Result<()> {
            fs::write(tmp_dir.join("skin.json"), skin_json_str)?;
            if let Some(png) = preview_png {
                fs::write(tmp_dir.join("preview.png"), png)?;
            }
            Ok(())
        })();

        match write_result {
            Ok(()) => {
                let info = manifest.to_info(&tmp_dir);
                self.finalize_install(&tmp_dir, &id)?;
                Ok(info)
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp_dir);
                Err(e)
            }
        }
    }

    pub fn update_skin_json(&self, id: &str, new_skin_json_str: &str) -> Result<SkinInfo> {
        validate_id(id)?;
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(SkinError::NotFound(id.to_string()));
        }
        let mut value: serde_json::Value = serde_json::from_str(new_skin_json_str)
            .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json解析失败: {}", e)))?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("id".to_string(), serde_json::Value::String(id.to_string()));
        }
        SkinManifest::parse(&value)?;
        let skin_json_str = serde_json::to_string_pretty(&value)?;
        let tmp = dir.join("skin.json.tmp");
        let target = dir.join("skin.json");
        fs::write(&tmp, &skin_json_str)?;
        fs::rename(&tmp, &target)?;
        let manifest = SkinManifest::parse(&value)?;
        Ok(manifest.to_info(&dir))
    }

    pub fn create_skin(&self, name: &str, skin_json_str: Option<&str>) -> Result<SkinInfo> {
        let id = uuid::Uuid::new_v4().to_string();
        let value = if let Some(s) = skin_json_str {
            let mut v: serde_json::Value = serde_json::from_str(s)
                .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json解析失败: {}", e)))?;
            if let Some(obj) = v.as_object_mut() {
                obj.insert("id".to_string(), serde_json::Value::String(id.clone()));
                obj.insert(
                    "name".to_string(),
                    serde_json::Value::String(name.to_string()),
                );
            }
            v
        } else {
            serde_json::json!({
                "id": id,
                "name": name,
                "version": "1.0.0"
            })
        };
        SkinManifest::parse(&value)?;
        let skin_json_str = serde_json::to_string_pretty(&value)?;

        let _guard = self.lock_install();
        let dir = self.root.join(&id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("skin.json"), &skin_json_str)?;
        let manifest = SkinManifest::parse(&value)?;
        Ok(manifest.to_info(&dir))
    }

    pub fn uninstall(&self, id: &str) -> Result<()> {
        validate_id(id)?;
        if self.is_builtin(id) {
            return Err(SkinError::Forbidden("内置皮肤不可删除".into()));
        }
        let _guard = self.lock_install();
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(SkinError::NotFound(id.to_string()));
        }
        // 先判断再删除：active_id() 会校验皮肤目录是否存在，删除后判断恒为否
        let was_active = self.active_id() == id;
        fs::remove_dir_all(&dir)?;
        if was_active {
            self.write_active_id(DEFAULT_SKIN_ID)?;
        }
        Ok(())
    }

    pub fn export(&self, id: &str) -> Result<Vec<u8>> {
        validate_id(id)?;
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(SkinError::NotFound(id.to_string()));
        }
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        Self::zip_dir(&mut writer, &dir, "")?;
        let cursor = writer.finish()?;
        Ok(cursor.into_inner())
    }

    pub fn read_resource(&self, id: &str, path: &str) -> Result<Vec<u8>> {
        validate_id(id)?;
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(SkinError::NotFound(id.to_string()));
        }
        let normalized = path.replace('\\', "/");
        let rel = Path::new(&normalized);
        for component in rel.components() {
            if !matches!(component, Component::Normal(_)) {
                return Err(SkinError::InvalidResourcePath(path.to_string()));
            }
        }
        let allowed = normalized == "skin.json"
            || normalized == "preview.png"
            || normalized.starts_with("resources/");
        if !allowed {
            return Err(SkinError::InvalidResourcePath(format!(
                "仅允许读取skin.json、preview.png或resources/下的文件: {}",
                path
            )));
        }
        let full = dir.join(rel);
        Ok(fs::read(full)?)
    }

    pub fn write_resource(&self, id: &str, path: &str, bytes: &[u8]) -> Result<()> {
        validate_id(id)?;
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(SkinError::NotFound(id.to_string()));
        }
        if bytes.len() as u64 > MAX_ZIP_FILE_BYTES {
            return Err(SkinError::TooLarge(format!(
                "资源文件大小{}字节，超过上限{}字节",
                bytes.len(),
                MAX_ZIP_FILE_BYTES
            )));
        }
        let normalized = path.replace('\\', "/");
        let rel = Path::new(&normalized);
        for component in rel.components() {
            if !matches!(component, Component::Normal(_)) {
                return Err(SkinError::InvalidResourcePath(path.to_string()));
            }
        }
        if !normalized.starts_with("resources/") || normalized == "resources/" {
            return Err(SkinError::InvalidResourcePath(format!(
                "仅允许写入resources/下的文件: {}",
                path
            )));
        }
        let full = dir.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(full, bytes)?;
        Ok(())
    }

    fn load_skin_value(&self, id: &str) -> Result<serde_json::Value> {
        validate_id(id)?;
        let path = self.root.join(id).join("skin.json");
        if !path.exists() {
            return Err(SkinError::NotFound(id.to_string()));
        }
        let content = fs::read_to_string(&path)?;
        let value: serde_json::Value = serde_json::from_str(&content)
            .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json解析失败: {}", e)))?;
        Ok(value)
    }

    fn write_active_id(&self, id: &str) -> Result<()> {
        let tmp = self.root.join("active.json.tmp");
        let target = self.root.join("active.json");
        let content = serde_json::json!({ "active": id }).to_string();
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &target)?;
        Ok(())
    }

    fn extract_zip(
        &self,
        archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
        tmp_dir: &Path,
        prefix: &Path,
    ) -> Result<()> {
        let mut total: u64 = 0;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            let raw_name = file.name().to_string();
            let is_dir = raw_name.ends_with('/');
            let rel = file.enclosed_name().ok_or_else(|| {
                SkinError::InvalidResourcePath(format!("ZIP条目路径不安全: {}", raw_name))
            })?;
            let rel = match rel.strip_prefix(prefix) {
                Ok(stripped) => stripped.to_path_buf(),
                Err(_) => continue,
            };
            if rel.as_os_str().is_empty() {
                continue;
            }
            let out = tmp_dir.join(&rel);
            if is_dir {
                fs::create_dir_all(&out)?;
                continue;
            }
            if file.size() > MAX_ZIP_FILE_BYTES {
                return Err(SkinError::TooLarge(format!(
                    "ZIP内文件{}大小{}字节，超过单文件上限{}字节",
                    raw_name,
                    file.size(),
                    MAX_ZIP_FILE_BYTES
                )));
            }
            total += file.size();
            if total > MAX_ZIP_TOTAL_BYTES {
                return Err(SkinError::TooLarge(format!(
                    "ZIP解压总大小超过上限{}字节",
                    MAX_ZIP_TOTAL_BYTES
                )));
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut buf = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut buf)?;
            fs::write(&out, &buf)?;
        }
        Ok(())
    }

    pub(crate) fn finalize_install(&self, tmp_dir: &Path, id: &str) -> Result<()> {
        let target = self.root.join(id);
        let backup = self.root.join(format!(".bak-{}", id));
        if backup.exists() {
            fs::remove_dir_all(&backup)?;
        }
        if target.exists() {
            fs::rename(&target, &backup)?;
        }
        if let Err(e) = fs::rename(tmp_dir, &target) {
            if backup.exists() {
                let _ = fs::rename(&backup, &target);
            }
            return Err(e.into());
        }
        if backup.exists() {
            let _ = fs::remove_dir_all(&backup);
        }
        Ok(())
    }

    fn lock_install(&self) -> std::sync::MutexGuard<'_, ()> {
        self.install_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn zip_dir(
        writer: &mut zip::ZipWriter<Cursor<Vec<u8>>>,
        dir: &Path,
        prefix: &str,
    ) -> Result<()> {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<std::result::Result<_, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let name = format!("{}{}", prefix, entry.file_name().to_string_lossy());
            if path.is_dir() {
                writer.add_directory(format!("{}/", name), options)?;
                Self::zip_dir(writer, &path, &format!("{}/", name))?;
            } else {
                writer.start_file(name, options)?;
                writer.write_all(&fs::read(&path)?)?;
            }
        }
        Ok(())
    }

    pub(crate) fn validate_skin_json(value: &serde_json::Value) -> Result<()> {
        SkinManifest::parse(value).map(|_| ())
    }
}
