use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use thiserror::Error;

pub const MAX_ZIP_INPUT_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 500;
const MAX_ZIP_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ZIP_TOTAL_BYTES: u64 = 50 * 1024 * 1024;
pub const DEFAULT_SKIN_ID: &str = "default";

/// 内置默认皮肤的兜底内容，编译期内嵌自 resources/skins/default/skin.json，
/// 保证内嵌副本与资源目录中的文件始终一致
pub const DEFAULT_SKIN_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/skins/default/skin.json"));

#[derive(Debug, Error)]
pub enum SkinError {
    #[error("皮肤ID不合法[{0}]，仅允许字母、数字、下划线、中划线，长度1-64")]
    InvalidId(String),
    #[error("皮肤不存在: {0}")]
    NotFound(String),
    #[error("皮肤已存在: {0}")]
    AlreadyExists(String),
    #[error("skin.json校验失败: {0}")]
    InvalidSkinJson(String),
    #[error("资源路径不合法: {0}")]
    InvalidResourcePath(String),
    #[error("文件超出大小限制: {0}")]
    TooLarge(String),
    #[error("操作被拒绝: {0}")]
    Forbidden(String),
    #[error("ZIP处理失败: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("IO错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON解析失败: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, SkinError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub schema_version: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub author: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "de_string_vec")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub colors: Option<serde_json::Value>,
    #[serde(default)]
    pub layout: Option<serde_json::Value>,
    #[serde(default)]
    pub resources: Option<serde_json::Value>,
}

impl SkinManifest {
    pub fn parse(value: &serde_json::Value) -> Result<Self> {
        let obj = value
            .as_object()
            .ok_or_else(|| SkinError::InvalidSkinJson("必须是JSON对象".into()))?;
        for key in ["id", "name", "version"] {
            let valid = obj
                .get(key)
                .and_then(|v| v.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false);
            if !valid {
                return Err(SkinError::InvalidSkinJson(format!(
                    "缺少必填字段{}或值为空",
                    key
                )));
            }
        }
        if let Some(schema_version) = obj.get("schemaVersion") {
            let sv = schema_version.as_i64().ok_or_else(|| {
                SkinError::InvalidSkinJson("schemaVersion必须是整数".into())
            })?;
            if sv > 1 {
                return Err(SkinError::InvalidSkinJson(format!(
                    "schemaVersion={}高于当前支持的版本1",
                    sv
                )));
            }
        }
        if let Some(preview) = obj.get("preview") {
            let valid = preview.as_str().map(is_http_url).unwrap_or(false);
            if !valid {
                return Err(SkinError::InvalidSkinJson(
                    "preview字段必须是http/https URL".into(),
                ));
            }
        }
        let manifest: SkinManifest = serde_json::from_value(value.clone())
            .map_err(|e| SkinError::InvalidSkinJson(format!("skin.json结构不合法: {}", e)))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<()> {
        validate_id(&self.id)?;
        if let Some(sv) = self.schema_version {
            if sv > 1 {
                return Err(SkinError::InvalidSkinJson(format!(
                    "schemaVersion={}高于当前支持的版本1",
                    sv
                )));
            }
        }
        if let Some(preview) = &self.preview {
            if !is_http_url(preview) {
                return Err(SkinError::InvalidSkinJson(
                    "preview字段必须是http/https URL".into(),
                ));
            }
        }
        if let Some(resources) = &self.resources {
            validate_resource_paths(resources)?;
        }
        if let Some(colors) = &self.colors {
            validate_css_vars(colors, "colors")?;
        }
        if let Some(layout) = &self.layout {
            validate_css_vars(layout, "layout")?;
        }
        Ok(())
    }

    fn to_info(&self, dir: &Path) -> SkinInfo {
        SkinInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            author: self.author.clone(),
            description: self.description.clone(),
            tags: self.tags.clone(),
            has_preview: dir.join("preview.png").exists(),
            preview_url: self
                .preview
                .as_deref()
                .filter(|s| is_http_url(s))
                .map(|s| s.to_string()),
            error: None,
        }
    }
}

fn de_opt_string<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|v| v.as_str().map(|s| s.to_string())))
}

fn de_string_vec<'de, D>(deserializer: D) -> std::result::Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub has_preview: bool,
    pub preview_url: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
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

    /// 从内置皮肤目录（resources/skins）播种皮肤：将缺失的内置皮肤复制到皮肤根目录。
    /// 已存在的同名皮肤不会被覆盖，内置皮肤 id 会被记录（用于卸载保护与列表标记）。
    /// 单个皮肤损坏时跳过，不影响其他皮肤与启动流程。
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
            self.builtin_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(manifest.id.clone());
            let target = self.root.join(&manifest.id);
            if target.join("skin.json").exists() {
                continue;
            }
            Self::copy_dir_recursive(&dir, &target)?;
        }
        Ok(())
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

    pub fn install_with_overwrite(&self, zip_bytes: &[u8], allow_overwrite: bool) -> Result<SkinInfo> {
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
        let prefix = if rel_paths.iter().any(|p| p.as_path() == Path::new("skin.json")) {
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
                    "ZIP包缺少skin.json（请直接压缩皮肤文件，或确保ZIP内只有一个皮肤文件夹）".into(),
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
        let skin_json_str = skin_json_str
            .ok_or_else(|| SkinError::InvalidSkinJson("ZIP包缺少skin.json".into()))?;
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
                obj.insert("name".to_string(), serde_json::Value::String(name.to_string()));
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
        fs::remove_dir_all(&dir)?;
        if self.active_id() == id {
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

    fn finalize_install(&self, tmp_dir: &Path, id: &str) -> Result<()> {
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
        self.install_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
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

    fn validate_skin_json(value: &serde_json::Value) -> Result<()> {
        SkinManifest::parse(value).map(|_| ())
    }
}

fn validate_css_vars(value: &serde_json::Value, field: &str) -> Result<()> {
    let map = value
        .as_object()
        .ok_or_else(|| SkinError::InvalidSkinJson(format!("{}必须是对象", field)))?;
    for (key, v) in map {
        if !key.starts_with("--") {
            return Err(SkinError::InvalidSkinJson(format!(
                "{}的CSS变量名必须以--开头: {}",
                field, key
            )));
        }
        let val = v.as_str().ok_or_else(|| {
            SkinError::InvalidSkinJson(format!("{}的CSS变量值必须是字符串: {}", field, key))
        })?;
        if is_forbidden_css_value(val) {
            return Err(SkinError::InvalidSkinJson(format!(
                "{}的CSS变量值包含禁用内容: {}",
                field, key
            )));
        }
    }
    Ok(())
}

fn validate_resource_paths(value: &serde_json::Value) -> Result<()> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, v) in map {
                if key == "name" {
                    continue;
                }
                if key == "target" {
                    // target 是前端应用位置的开关（目前仅支持 body 全局字体），不是资源路径
                    let valid = v.is_null() || v.as_str() == Some("body");
                    if !valid {
                        return Err(SkinError::InvalidResourcePath(format!(
                            "字体target仅支持\"body\": {}",
                            v
                        )));
                    }
                    continue;
                }
                validate_resource_paths(v)?;
            }
            Ok(())
        }
        serde_json::Value::Array(arr) => {
            for v in arr {
                validate_resource_paths(v)?;
            }
            Ok(())
        }
        serde_json::Value::String(s) => validate_resource_path(s),
        _ => Ok(()),
    }
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn validate_id(id: &str) -> Result<()> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(SkinError::InvalidId(id.to_string()))
    }
}

fn validate_resource_path(path: &str) -> Result<()> {
    if path.is_empty() {
        return Err(SkinError::InvalidResourcePath("资源路径为空".into()));
    }
    if is_http_url(path) {
        return Ok(());
    }
    if path == "preview.png" {
        return Ok(());
    }
    if path.starts_with('/') || path.starts_with('\\') || path.contains(':') {
        return Err(SkinError::InvalidResourcePath(format!(
            "资源路径必须是相对路径: {}",
            path
        )));
    }
    let normalized = path.replace('\\', "/");
    for part in normalized.split('/') {
        if part == ".." {
            return Err(SkinError::InvalidResourcePath(format!(
                "资源路径不允许包含..: {}",
                path
            )));
        }
    }
    if !normalized.starts_with("resources/") {
        return Err(SkinError::InvalidResourcePath(format!(
            "资源路径必须以resources/开头: {}",
            path
        )));
    }
    Ok(())
}

fn is_http_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn is_forbidden_css_value(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.contains("url(")
        || lower.contains("@import")
        || lower.contains("expression(")
        || lower.contains("javascript:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!("crab-skin-test-{}-{}", std::process::id(), n))
    }

    fn manager() -> SkinManager {
        let m = SkinManager::new(temp_root());
        m.ensure_default().unwrap();
        m
    }

    fn valid_json(id: &str) -> String {
        serde_json::json!({
            "id": id,
            "name": "测试皮肤",
            "version": "1.0.0",
            "colors": { "--el-color-primary": "#7c3aed" }
        })
        .to_string()
    }

    #[test]
    fn valid_id_accepts_legal_ids() {
        assert!(is_valid_id("default"));
        assert!(is_valid_id("dark-night"));
        assert!(is_valid_id("a_1-2"));
        assert!(is_valid_id(&"x".repeat(64)));
    }

    #[test]
    fn valid_id_rejects_illegal_ids() {
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("default skin"));
        assert!(!is_valid_id("中文名"));
        assert!(!is_valid_id("../etc"));
        assert!(!is_valid_id(&"x".repeat(65)));
    }

    #[test]
    fn resource_path_requires_resources_prefix() {
        assert!(validate_resource_path("resources/images/bg.png").is_ok());
        assert!(validate_resource_path("preview.png").is_ok());
        assert!(validate_resource_path("etc/passwd").is_err());
        assert!(validate_resource_path("../resources/x").is_err());
        assert!(validate_resource_path("/abs/path").is_err());
        assert!(validate_resource_path("C:/x").is_err());
        assert!(validate_resource_path("").is_err());
    }

    #[test]
    fn write_resource_writes_under_resources_only() {
        let m = manager();
        let info = m.create_skin("写入测试", Some(&valid_json("write-res"))).unwrap();
        let id = info.id.as_str();
        m.write_resource(id, "resources/images/bg.png", b"png-bytes").unwrap();
        let bytes = m.read_resource(id, "resources/images/bg.png").unwrap();
        assert_eq!(bytes, b"png-bytes");
        assert!(m.write_resource(id, "skin.json", b"x").is_err());
        assert!(m.write_resource(id, "preview.png", b"x").is_err());
        assert!(m.write_resource(id, "../evil.png", b"x").is_err());
        assert!(m.write_resource(id, "resources/", b"x").is_err());
        assert!(m.write_resource("missing-skin", "resources/a.png", b"x").is_err());
        let _ = std::fs::remove_dir_all(m.root());
    }

    #[test]
    fn forbidden_css_value_detected() {
        assert!(is_forbidden_css_value("url(evil)"));
        assert!(is_forbidden_css_value("URL(evil)"));
        assert!(is_forbidden_css_value("@import 'x'"));
        assert!(is_forbidden_css_value("expression(alert(1))"));
        assert!(is_forbidden_css_value("javascript:alert(1)"));
        assert!(!is_forbidden_css_value("#7c3aed"));
        assert!(!is_forbidden_css_value("rgba(0,0,0,0.1)"));
        assert!(!is_forbidden_css_value("14px"));
    }

    #[test]
    fn validate_skin_json_rejects_forbidden_css() {
        let json = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "colors": { "--el-color-primary": "url(evil)" }
        })
        .to_string();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(SkinManager::validate_skin_json(&v).is_err());
    }

    #[test]
    fn validate_skin_json_rejects_bad_css_var_name() {
        let json = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "colors": { "primary": "#fff" }
        })
        .to_string();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(SkinManager::validate_skin_json(&v).is_err());
    }

    #[test]
    fn validate_skin_json_rejects_missing_fields() {
        let v: serde_json::Value = serde_json::from_str("{}").unwrap();
        assert!(SkinManager::validate_skin_json(&v).is_err());
    }

    #[test]
    fn validate_skin_json_rejects_bad_id() {
        let v: serde_json::Value =
            serde_json::from_str(r#"{"id":"bad id","name":"x","version":"1"}"#).unwrap();
        assert!(SkinManager::validate_skin_json(&v).is_err());
    }

    #[test]
    fn resource_path_accepts_http_urls() {
        assert!(validate_resource_path("http://example.com/bg.png").is_ok());
        assert!(validate_resource_path("https://example.com/bg.png").is_ok());
        assert!(validate_resource_path("HTTPS://Example.COM/BG.PNG").is_ok());
    }

    #[test]
    fn resource_path_rejects_other_schemes() {
        assert!(validate_resource_path("javascript:alert(1)").is_err());
        assert!(validate_resource_path("data:image/png;base64,x").is_err());
        assert!(validate_resource_path("file:///etc/passwd").is_err());
        assert!(validate_resource_path("ftp://example.com/x").is_err());
        assert!(validate_resource_path("http:/example.com").is_err());
    }

    #[test]
    fn validate_skin_json_accepts_preview_url() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "preview": "https://example.com/preview.png"
        });
        assert!(SkinManager::validate_skin_json(&v).is_ok());
        let v2 = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "preview": "HTTP://example.com/preview.png"
        });
        assert!(SkinManager::validate_skin_json(&v2).is_ok());
    }

    #[test]
    fn validate_skin_json_rejects_bad_preview() {
        let local = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "preview": "preview.png"
        });
        assert!(SkinManager::validate_skin_json(&local).is_err());
        let js = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "preview": "javascript:alert(1)"
        });
        assert!(SkinManager::validate_skin_json(&js).is_err());
        let non_str = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "preview": 123
        });
        assert!(SkinManager::validate_skin_json(&non_str).is_err());
    }

    #[test]
    fn validate_skin_json_accepts_url_resources() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "resources": {
                "backgrounds": ["https://example.com/bg.png", "resources/images/bg.png"],
                "fonts": [{ "name": "f", "file": "http://example.com/f.woff2", "target": "body" }]
            }
        });
        assert!(SkinManager::validate_skin_json(&v).is_ok());
        let bad = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "resources": { "backgrounds": ["ftp://example.com/bg.png"] }
        });
        assert!(SkinManager::validate_skin_json(&bad).is_err());
    }

    #[test]
    fn validate_skin_json_rejects_invalid_font_target() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "resources": {
                "fonts": [{ "name": "f", "file": "resources/fonts/f.woff2", "target": "h1" }]
            }
        });
        assert!(SkinManager::validate_skin_json(&v).is_err());
    }

    #[test]
    fn skin_info_derives_preview_url() {
        let m = manager();
        let json = serde_json::json!({
            "id": "url-preview",
            "name": "测试皮肤",
            "version": "1.0.0",
            "preview": "https://example.com/preview.png",
            "colors": { "--el-color-primary": "#7c3aed" }
        })
        .to_string();
        let info = m.install_files(&json, None).unwrap();
        assert_eq!(
            info.preview_url.as_deref(),
            Some("https://example.com/preview.png")
        );
        assert!(!info.has_preview);
        let (info2, _) = m.get_skin("url-preview").unwrap();
        assert_eq!(
            info2.preview_url.as_deref(),
            Some("https://example.com/preview.png")
        );
        let info3 = m.install_files(&valid_json("no-url"), None).unwrap();
        assert_eq!(info3.preview_url, None);
    }

    #[test]
    fn ensure_default_creates_default_and_active() {
        let m = manager();
        assert!(m.root().join("default").join("skin.json").exists());
        assert_eq!(m.active_id(), "default");
    }

    #[test]
    fn install_files_creates_skin() {
        let m = manager();
        let info = m.install_files(&valid_json("dark-night"), None).unwrap();
        assert_eq!(info.id, "dark-night");
        assert!(m.root().join("dark-night").join("skin.json").exists());
    }

    #[test]
    fn install_files_without_preview_succeeds() {
        let m = manager();
        let info = m.install_files(&valid_json("no-preview"), None).unwrap();
        assert!(!info.has_preview);
    }

    #[test]
    fn install_files_rejects_invalid_json() {
        let m = manager();
        assert!(m.install_files("{}", None).is_err());
        assert!(m.install_files("", None).is_err());
    }

    #[test]
    fn activate_and_active_id() {
        let m = manager();
        m.install_files(&valid_json("dark-night"), None).unwrap();
        m.activate_skin("dark-night").unwrap();
        assert_eq!(m.active_id(), "dark-night");
    }

    #[test]
    fn activate_missing_skin_fails() {
        let m = manager();
        assert!(m.activate_skin("not-exist").is_err());
    }

    #[test]
    fn uninstall_default_forbidden() {
        let m = manager();
        assert!(m.uninstall("default").is_err());
    }

    #[test]
    fn uninstall_active_falls_back_to_default() {
        let m = manager();
        m.install_files(&valid_json("temp"), None).unwrap();
        m.activate_skin("temp").unwrap();
        m.uninstall("temp").unwrap();
        assert_eq!(m.active_id(), "default");
    }

    #[test]
    fn read_resource_rejects_path_traversal() {
        let m = manager();
        assert!(m.read_resource("default", "../../../etc/passwd").is_err());
        assert!(m.read_resource("default", "skin.json").is_ok());
    }

    #[test]
    fn get_active_skin_falls_back_to_default() {
        let m = manager();
        let (info, _) = m.get_active_skin().unwrap();
        assert_eq!(info.id, "default");
    }

    #[test]
    fn concurrent_install_same_id_is_serialized() {
        let m = std::sync::Arc::new(manager());
        let mut handles = Vec::new();
        for i in 0..8 {
            let m = m.clone();
            handles.push(std::thread::spawn(move || {
                let json = serde_json::json!({
                    "id": "shared",
                    "name": format!("皮肤{}", i),
                    "version": "1.0.0"
                })
                .to_string();
                m.install_files(&json, None)
            }));
        }
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        for result in &results {
            assert!(result.is_ok(), "并发安装失败: {:?}", result);
        }
        let skins = m.list_skins().unwrap();
        let shared: Vec<_> = skins.iter().filter(|s| s.id == "shared").collect();
        assert_eq!(shared.len(), 1);
        assert!(shared[0].error.is_none());
        let names: Vec<_> = results.iter().map(|r| r.as_ref().unwrap().name.clone()).collect();
        assert!(names.contains(&shared[0].name));
        let tmp_leftover = fs::read_dir(m.root())
            .unwrap()
            .any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".tmp-"));
        assert!(!tmp_leftover);
    }

    #[test]
    fn finalize_install_rolls_back_when_rename_fails() {
        let m = manager();
        let target = m.root().join("rollback-skin");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("marker.txt"), "old").unwrap();
        let missing_tmp = m.root().join(".tmp-rollback-skin");
        let result = m.finalize_install(&missing_tmp, "rollback-skin");
        assert!(result.is_err());
        assert_eq!(
            fs::read_to_string(target.join("marker.txt")).unwrap(),
            "old"
        );
        assert!(!m.root().join(".bak-rollback-skin").exists());
    }

    #[test]
    fn finalize_install_replaces_existing_without_leftover() {
        let m = manager();
        m.install_files(&valid_json("replace-me"), None).unwrap();
        m.install_files(
            &serde_json::json!({
                "id": "replace-me",
                "name": "新版本",
                "version": "2.0.0"
            })
            .to_string(),
            None,
        )
        .unwrap();
        let (info, _) = m.get_skin("replace-me").unwrap();
        assert_eq!(info.name, "新版本");
        assert!(!m.root().join(".bak-replace-me").exists());
        assert!(!m.root().join(".tmp-replace-me").exists());
    }

    #[test]
    fn broken_skin_listed_with_error_and_uninstallable() {
        let m = manager();
        let dir = m.root().join("broken-skin");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("skin.json"), "{ not valid json").unwrap();
        let skins = m.list_skins().unwrap();
        let broken = skins.iter().find(|s| s.id == "broken-skin").unwrap();
        assert_eq!(broken.name, "broken-skin");
        assert_eq!(broken.version, "");
        assert!(broken.error.is_some());
        assert!(!broken.has_preview);
        assert!(broken.preview_url.is_none());
        m.uninstall("broken-skin").unwrap();
        assert!(!dir.exists());
        assert!(m.list_skins().unwrap().iter().all(|s| s.id != "broken-skin"));
    }

    #[test]
    fn invalid_manifest_skin_listed_with_error() {
        let m = manager();
        let dir = m.root().join("no-version");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("skin.json"), r#"{"id":"no-version","name":"x"}"#).unwrap();
        let skins = m.list_skins().unwrap();
        let broken = skins.iter().find(|s| s.id == "no-version").unwrap();
        let error = broken.error.as_deref().unwrap();
        assert!(error.contains("version"), "错误信息: {}", error);
    }

    #[test]
    fn good_skin_has_no_error_in_list() {
        let m = manager();
        m.install_files(&valid_json("good-one"), None).unwrap();
        let skins = m.list_skins().unwrap();
        let good = skins.iter().find(|s| s.id == "good-one").unwrap();
        assert!(good.error.is_none());
    }

    #[test]
    fn manifest_rejects_schema_version_above_one() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0", "schemaVersion": 2
        });
        let err = SkinManifest::parse(&v).unwrap_err().to_string();
        assert!(err.contains("schemaVersion=2"), "错误信息: {}", err);
    }

    #[test]
    fn manifest_rejects_non_integer_schema_version() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0", "schemaVersion": "1"
        });
        let err = SkinManifest::parse(&v).unwrap_err().to_string();
        assert!(err.contains("schemaVersion必须是整数"), "错误信息: {}", err);
    }

    #[test]
    fn manifest_accepts_schema_version_one() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0", "schemaVersion": 1
        });
        let manifest = SkinManifest::parse(&v).unwrap();
        assert_eq!(manifest.schema_version, Some(1));
    }

    #[test]
    fn manifest_tolerates_non_string_optional_fields() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "author": 123, "description": true, "tags": "not-an-array"
        });
        let manifest = SkinManifest::parse(&v).unwrap();
        assert_eq!(manifest.author, None);
        assert_eq!(manifest.description, None);
        assert!(manifest.tags.is_empty());
    }

    #[test]
    fn manifest_roundtrip_fields() {
        let v = serde_json::json!({
            "id": "x", "name": "x", "version": "1.0.0",
            "author": "作者", "description": "描述", "tags": ["a", "b"],
            "preview": "https://example.com/p.png",
            "colors": { "--el-color-primary": "#fff" },
            "layout": { "--el-border-radius-base": "4px" },
            "resources": { "backgrounds": ["resources/images/bg.png"] }
        });
        let manifest = SkinManifest::parse(&v).unwrap();
        assert_eq!(manifest.author.as_deref(), Some("作者"));
        assert_eq!(manifest.tags, vec!["a".to_string(), "b".to_string()]);
        assert!(manifest.colors.is_some());
        assert!(manifest.layout.is_some());
        assert!(manifest.resources.is_some());
        let serialized = serde_json::to_value(&manifest).unwrap();
        assert_eq!(serialized["schemaVersion"], serde_json::Value::Null);
        assert!(serialized.get("schema_version").is_none());
    }

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, options).unwrap();
            } else {
                writer.start_file(*name, options).unwrap();
                writer.write_all(content).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn install_supports_single_top_level_folder() {
        let m = manager();
        let zip_bytes = build_zip(&[
            ("my-skin/", &[]),
            ("my-skin/skin.json", valid_json("folder-skin").as_bytes()),
            ("my-skin/resources/images/bg.png", b"png"),
        ]);
        let info = m.install(&zip_bytes).unwrap();
        assert_eq!(info.id, "folder-skin");
        assert!(m.root().join("folder-skin").join("skin.json").exists());
        assert!(m
            .root()
            .join("folder-skin")
            .join("resources/images/bg.png")
            .exists());
    }

    #[test]
    fn install_rejects_zip_with_mixed_top_level_entries() {
        let m = manager();
        let zip_bytes = build_zip(&[
            ("my-skin/skin.json", valid_json("x").as_bytes()),
            ("other.txt", b"x"),
        ]);
        assert!(m.install(&zip_bytes).is_err());
    }

    #[test]
    fn install_without_overwrite_rejects_existing_skin() {
        let m = manager();
        m.install_files(&valid_json("dup"), None).unwrap();
        let zip_bytes = build_zip(&[("skin.json", valid_json("dup").as_bytes())]);
        let err = m.install_with_overwrite(&zip_bytes, false).unwrap_err();
        assert!(matches!(err, SkinError::AlreadyExists(_)));
        assert!(m.install_with_overwrite(&zip_bytes, true).is_ok());
    }

    fn builtin_source_dir(skins: &[(&str, &str)]) -> PathBuf {
        let dir = temp_root().join("source");
        for (dir_name, skin_json) in skins {
            let skin_dir = dir.join(dir_name);
            fs::create_dir_all(&skin_dir).unwrap();
            fs::write(skin_dir.join("skin.json"), skin_json).unwrap();
        }
        dir
    }

    #[test]
    fn seed_builtin_skins_copies_missing_and_marks_builtin() {
        let source = builtin_source_dir(&[
            ("dark-night", &valid_json("dark-night")),
            ("ocean-blue", &valid_json("ocean-blue")),
        ]);
        let m = manager();
        m.seed_builtin_skins(&source).unwrap();
        assert!(m.root().join("dark-night").join("skin.json").exists());
        assert!(m.root().join("ocean-blue").join("skin.json").exists());
        assert!(m.is_builtin("dark-night"));
        assert!(m.is_builtin("ocean-blue"));
        assert!(m.is_builtin("default"));
        assert!(!m.is_builtin("user-skin"));
        assert!(m.uninstall("dark-night").is_err());
        let ids: Vec<_> = m.list_skins().unwrap().into_iter().map(|s| s.id).collect();
        assert!(ids.contains(&"dark-night".to_string()));
        assert!(ids.contains(&"ocean-blue".to_string()));
        let _ = fs::remove_dir_all(m.root());
        let _ = fs::remove_dir_all(&source);
    }

    #[test]
    fn seed_builtin_skins_does_not_overwrite_existing() {
        let source = builtin_source_dir(&[("dark-night", &valid_json("dark-night"))]);
        let m = manager();
        m.install_files(
            &serde_json::json!({
                "id": "dark-night", "name": "用户修改版", "version": "9.9.9"
            })
            .to_string(),
            None,
        )
        .unwrap();
        m.seed_builtin_skins(&source).unwrap();
        let (info, _) = m.get_skin("dark-night").unwrap();
        assert_eq!(info.name, "用户修改版");
        assert!(m.is_builtin("dark-night"));
        let _ = fs::remove_dir_all(m.root());
        let _ = fs::remove_dir_all(&source);
    }

    #[test]
    fn seed_builtin_skins_skips_broken_and_missing_source() {
        let source = builtin_source_dir(&[
            ("good", &valid_json("good")),
            ("broken", "{ not valid json"),
        ]);
        let m = manager();
        m.seed_builtin_skins(&source).unwrap();
        assert!(m.root().join("good").join("skin.json").exists());
        assert!(!m.root().join("broken").exists());
        assert!(!m.is_builtin("broken"));
        m.seed_builtin_skins(&temp_root().join("not-exist")).unwrap();
        let _ = fs::remove_dir_all(m.root());
        let _ = fs::remove_dir_all(&source);
    }

    #[test]
    fn embedded_default_skin_json_matches_resource_file() {
        let manifest = SkinManifest::parse(&serde_json::from_str(DEFAULT_SKIN_JSON).unwrap()).unwrap();
        assert_eq!(manifest.id, DEFAULT_SKIN_ID);
    }
}
