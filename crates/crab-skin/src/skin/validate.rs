use crate::skin::error::{Result, SkinError};

pub(crate) fn validate_css_vars(value: &serde_json::Value, field: &str) -> Result<()> {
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

pub(crate) fn validate_resource_paths(value: &serde_json::Value) -> Result<()> {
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

pub(crate) fn validate_resource_path(path: &str) -> Result<()> {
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

pub(crate) fn is_http_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

pub(crate) fn is_forbidden_css_value(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.contains("url(")
        || lower.contains("@import")
        || lower.contains("expression(")
        || lower.contains("javascript:")
}