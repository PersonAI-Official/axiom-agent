//! 文件操作 Tauri 命令 — 对应 Java: `FileController`

use serde::{Deserialize, Serialize};
use tauri::State;
use tauri_plugin_dialog::DialogExt;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FileUploadVo {
    pub file_name: String,
    pub file_content: String,
    pub file_type: String,
    pub file_path: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFileContentDto {
    pub file_path: String,
    pub content: String,
}

/// 上传并读取文件
///
/// 支持两种模式：
/// - `file_path` 模式：通过文件路径从磁盘读取
/// - `file_name` + `file_content` 模式：前端已读取文件内容，直接传入
#[tauri::command(rename_all = "camelCase")]
pub async fn upload_and_read_file(
    _state: State<'_, AppState>,
    file_path: Option<String>,
    file_name: Option<String>,
    file_content: Option<String>,
) -> Result<Res<FileUploadVo>, AppError> {
    // 模式二：前端已读取文件内容
    if let (Some(name), Some(content)) = (file_name, file_content) {
        let extension = std::path::Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        return Ok(Res::ok(FileUploadVo {
            file_name: name,
            file_content: content,
            file_type: extension,
            file_path: file_path,
        }));
    }

    // 模式一：从文件路径读取
    let path_str = file_path.ok_or_else(|| AppError::Validation("file_path 或 file_name+file_content 必须提供一组".into()))?;
    let path = std::path::Path::new(&path_str);
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let extension = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let is_image = matches!(extension.to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp");
    let content = if is_image {
        format!("[图片文件: {}]", name)
    } else {
        std::fs::read_to_string(&path_str).map_err(|e| AppError::Io(e))?
    };
    Ok(Res::ok(FileUploadVo { file_name: name, file_content: content, file_type: extension, file_path: Some(path_str) }))
}

/// 按路径获取文件内容
#[tauri::command(rename_all = "camelCase")]
pub async fn get_file_content(_state: State<'_, AppState>, path: String) -> Result<Res<FileUploadVo>, AppError> {
    let file_name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let extension = std::path::Path::new(&path).extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let content = std::fs::read_to_string(&path).map_err(|e| AppError::Io(e))?;
    Ok(Res::ok(FileUploadVo { file_name, file_content: content, file_type: extension, file_path: Some(path) }))
}

/// 修改文件内容
#[tauri::command(rename_all = "camelCase")]
pub async fn update_file_content(state: State<'_, AppState>, req: UpdateFileContentDto) -> Result<Res<FileUploadVo>, AppError> {
    // 路径安全校验：必须在默认工作空间内
    let workspace_path = state
        .get_config_value("workspacePath")
        .await
        .unwrap_or_default();

    if !workspace_path.is_empty() {
        let target = std::path::Path::new(&req.file_path);
        let workspace = std::path::Path::new(&workspace_path);
        let target_canonical = target.canonicalize().unwrap_or_else(|_| target.to_path_buf());
        let workspace_canonical = workspace.canonicalize().unwrap_or_else(|_| workspace.to_path_buf());
        if !target_canonical.starts_with(&workspace_canonical) {
            return Err(AppError::Validation("文件路径不在智能体工作空间内".into()));
        }
    }

    std::fs::write(&req.file_path, &req.content).map_err(|e| AppError::Io(e))?;
    let file_name = std::path::Path::new(&req.file_path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let extension = std::path::Path::new(&req.file_path).extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    Ok(Res::ok(FileUploadVo { file_name, file_content: req.content, file_type: extension, file_path: Some(req.file_path) }))
}

/// 将文本内容写入用户指定路径，返回文件路径
///
/// 供前端导出 JSON / Markdown 等使用：前端经 Tauri 原生保存对话框取得路径，
/// 由后端直接写文件，规避 WebView2 File System Access API 对系统目录的限制。
#[tauri::command(rename_all = "camelCase")]
pub async fn save_text_to_path(save_path: String, content: String) -> Result<Res<String>, AppError> {
    std::fs::write(&save_path, &content).map_err(AppError::Io)?;
    Ok(Res::ok(save_path))
}

/// 将 Base64 编码的二进制内容写入用户指定路径，供前端导出 Excel 等文件使用。
#[tauri::command(rename_all = "camelCase")]
pub async fn save_binary_to_path(save_path: String, content: String) -> Result<Res<String>, AppError> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|e| AppError::Validation(format!("无效的 Base64 文件内容: {e}")))?;
    std::fs::write(&save_path, bytes).map_err(AppError::Io)?;
    Ok(Res::ok(save_path))
}

/// 保存文件到用户选择的位置
///
/// 弹出系统文件保存对话框，让用户选择目标位置，然后将源文件复制过去。
#[tauri::command(rename_all = "camelCase")]
pub async fn save_file_to(
    app_handle: tauri::AppHandle,
    source_path: String,
) -> Result<Res<bool>, AppError> {
    let source = std::path::Path::new(&source_path);
    if !source.exists() || !source.is_file() {
        return Err(AppError::Validation(format!("源文件不存在: {}", source_path)));
    }

    let default_name = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());

    let dialog = app_handle.dialog().file();
    let save_path = dialog
        .set_title("保存文件")
        .set_file_name(&default_name)
        .blocking_save_file();

    let target_path = match save_path {
        Some(path) => path.to_string(),
        None => return Ok(Res::ok(false)),
    };

    std::fs::copy(&source_path, &target_path).map_err(|e| {
        AppError::Io(std::io::Error::new(
            e.kind(),
            format!("文件复制失败: {}", e),
        ))
    })?;

    Ok(Res::ok(true))
}
