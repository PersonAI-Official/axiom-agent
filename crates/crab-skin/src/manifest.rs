use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::error::{Result, SkinError};
use crate::security::{validate_css_vars, validate_resource_paths};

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

    pub fn to_info(&self, dir: &Path) -> SkinInfo {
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

pub(crate) fn is_http_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

pub(crate) fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub(crate) fn validate_id(id: &str) -> Result<()> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(SkinError::InvalidId(id.to_string()))
    }
}