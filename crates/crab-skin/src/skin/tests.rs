use super::validate::*;
use super::*;
use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;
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
    let info = m
        .create_skin("写入测试", Some(&valid_json("write-res")))
        .unwrap();
    let id = info.id.as_str();
    m.write_resource(id, "resources/images/bg.png", b"png-bytes")
        .unwrap();
    let bytes = m.read_resource(id, "resources/images/bg.png").unwrap();
    assert_eq!(bytes, b"png-bytes");
    assert!(m.write_resource(id, "skin.json", b"x").is_err());
    assert!(m.write_resource(id, "preview.png", b"x").is_err());
    assert!(m.write_resource(id, "../evil.png", b"x").is_err());
    assert!(m.write_resource(id, "resources/", b"x").is_err());
    assert!(m
        .write_resource("missing-skin", "resources/a.png", b"x")
        .is_err());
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
    assert!(m.root().join(DEFAULT_SKIN_ID).join("skin.json").exists());
    assert_eq!(m.active_id(), DEFAULT_SKIN_ID);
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
    assert!(m.uninstall(DEFAULT_SKIN_ID).is_err());
}

#[test]
fn uninstall_active_falls_back_to_default() {
    let m = manager();
    m.install_files(&valid_json("temp"), None).unwrap();
    m.activate_skin("temp").unwrap();
    m.uninstall("temp").unwrap();
    assert_eq!(m.active_id(), DEFAULT_SKIN_ID);
    // active.json 应被实际重写，而非残留指向已删除皮肤的脏指针
    // （active_id 的存在性校验会掩盖脏指针，靠读取文件内容验证）
    let active_json = fs::read_to_string(m.root().join("active.json")).unwrap();
    assert!(
        active_json.contains(DEFAULT_SKIN_ID),
        "实际: {}",
        active_json
    );
}

#[test]
fn read_resource_rejects_path_traversal() {
    let m = manager();
    assert!(m
        .read_resource(DEFAULT_SKIN_ID, "../../../etc/passwd")
        .is_err());
    assert!(m.read_resource(DEFAULT_SKIN_ID, "skin.json").is_ok());
}

#[test]
fn get_active_skin_falls_back_to_default() {
    let m = manager();
    let (info, _) = m.get_active_skin().unwrap();
    assert_eq!(info.id, DEFAULT_SKIN_ID);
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
    let names: Vec<_> = results
        .iter()
        .map(|r| r.as_ref().unwrap().name.clone())
        .collect();
    assert!(names.contains(&shared[0].name));
    let tmp_leftover = fs::read_dir(m.root()).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".tmp-")
    });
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
    assert!(m
        .list_skins()
        .unwrap()
        .iter()
        .all(|s| s.id != "broken-skin"));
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

#[test]
fn manifest_accepts_texts_and_images() {
    let v = serde_json::json!({
        "id": "x", "name": "x", "version": "1.0.0",
        "texts": {
            "heroTitle": "我们应该构建什么？",
            "heroSubtitle": "与灵感一起，把故事写进每一天",
            "slogan": "Fiona Sit ♡",
            "inputPlaceholder": "随心输入…",
            "watermark": "初心如磐 · 智启未来",
            "polaroidCaption": "My Sweet Fiona"
        },
        "resources": { "images": { "banner": "resources/images/banner.svg" } }
    });
    let manifest = SkinManifest::parse(&v).unwrap();
    assert!(manifest.texts.is_some());
    let serialized = serde_json::to_value(&manifest).unwrap();
    assert_eq!(serialized["texts"]["heroTitle"], "我们应该构建什么？");
}

#[test]
fn manifest_rejects_unknown_text_key() {
    let v = serde_json::json!({
        "id": "x", "name": "x", "version": "1.0.0",
        "texts": { "evilKey": "<script>alert(1)</script>" }
    });
    let err = SkinManifest::parse(&v).unwrap_err().to_string();
    assert!(err.contains("texts包含不支持的key"), "错误信息: {}", err);
}

#[test]
fn manifest_rejects_overlong_and_non_string_texts() {
    let overlong = serde_json::json!({
        "id": "x", "name": "x", "version": "1.0.0",
        "texts": { "watermark": "超".repeat(41) }
    });
    let err = SkinManifest::parse(&overlong).unwrap_err().to_string();
    assert!(err.contains("watermark长度超过上限"), "错误信息: {}", err);
    let non_str = serde_json::json!({
        "id": "x", "name": "x", "version": "1.0.0",
        "texts": { "slogan": 123 }
    });
    let err = SkinManifest::parse(&non_str).unwrap_err().to_string();
    assert!(err.contains("必须是字符串"), "错误信息: {}", err);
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
    assert!(m.is_builtin(DEFAULT_SKIN_ID));
    assert!(!m.is_builtin("user-skin"));
    assert!(m.uninstall("dark-night").is_err());
    let ids: Vec<_> = m.list_skins().unwrap().into_iter().map(|s| s.id).collect();
    assert!(ids.contains(&"dark-night".to_string()));
    assert!(ids.contains(&"ocean-blue".to_string()));
    let _ = fs::remove_dir_all(m.root());
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn seed_builtin_skins_preserves_local_changes_when_source_unchanged() {
    let source = builtin_source_dir(&[("dark-night", &valid_json("dark-night"))]);
    let m = manager();
    m.seed_builtin_skins(&source).unwrap();
    assert!(m
        .root()
        .join("dark-night")
        .join(".builtin-fingerprint")
        .exists());

    // 模拟用户/运行期修改本地内置皮肤副本
    m.update_skin_json(
        "dark-night",
        &serde_json::json!({
            "id": "dark-night", "name": "用户修改版", "version": "9.9.9"
        })
        .to_string(),
    )
    .unwrap();

    // 内置内容未变化时再次播种：保留本地修改
    m.seed_builtin_skins(&source).unwrap();
    let (info, _) = m.get_skin("dark-night").unwrap();
    assert_eq!(info.name, "用户修改版");
    assert!(m.is_builtin("dark-night"));
    let _ = fs::remove_dir_all(m.root());
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn seed_builtin_skins_refreshes_when_source_changed() {
    let source = builtin_source_dir(&[("dark-night", &valid_json("dark-night"))]);
    let m = manager();
    m.seed_builtin_skins(&source).unwrap();

    // 应用更新了内置皮肤：新增资源文件 + 修改 manifest
    let updated_json = serde_json::json!({
        "id": "dark-night", "name": "内置更新版", "version": "2.0.0",
        "colors": { "--el-color-primary": "#7c3aed" }
    })
    .to_string();
    fs::write(source.join("dark-night").join("skin.json"), &updated_json).unwrap();
    fs::create_dir_all(source.join("dark-night").join("resources/images")).unwrap();
    fs::write(
        source.join("dark-night").join("resources/images/banner.svg"),
        "<svg/>",
    )
    .unwrap();

    m.seed_builtin_skins(&source).unwrap();
    let (info, value) = m.get_skin("dark-night").unwrap();
    assert_eq!(info.name, "内置更新版");
    assert_eq!(info.version, "2.0.0");
    assert_eq!(value["colors"]["--el-color-primary"], "#7c3aed");
    assert!(m
        .root()
        .join("dark-night")
        .join("resources/images/banner.svg")
        .exists());
    // 刷新后基线同步为最新内容，再次播种进入保留分支
    m.update_skin_json(
        "dark-night",
        &serde_json::json!({
            "id": "dark-night", "name": "再次用户修改", "version": "2.0.0"
        })
        .to_string(),
    )
    .unwrap();
    m.seed_builtin_skins(&source).unwrap();
    let (info, _) = m.get_skin("dark-night").unwrap();
    assert_eq!(info.name, "再次用户修改");
    let _ = fs::remove_dir_all(m.root());
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn seed_builtin_skins_refreshes_legacy_copy_without_baseline() {
    let source = builtin_source_dir(&[("dark-night", &valid_json("dark-night"))]);
    let m = manager();
    // 模拟旧版本播种/安装的副本：无基线文件且内容与源不一致（过期）
    m.install_files(
        &serde_json::json!({
            "id": "dark-night", "name": "旧版内置皮肤", "version": "0.9.0"
        })
        .to_string(),
        None,
    )
    .unwrap();

    m.seed_builtin_skins(&source).unwrap();
    let (info, _) = m.get_skin("dark-night").unwrap();
    assert_eq!(info.name, "测试皮肤");
    assert!(m
        .root()
        .join("dark-night")
        .join(".builtin-fingerprint")
        .exists());

    // 内容与源一致的无基线副本：只补写基线，不触发刷新
    fs::remove_file(m.root().join("dark-night").join(".builtin-fingerprint")).unwrap();
    m.seed_builtin_skins(&source).unwrap();
    let (info, _) = m.get_skin("dark-night").unwrap();
    assert_eq!(info.name, "测试皮肤");
    assert!(m
        .root()
        .join("dark-night")
        .join(".builtin-fingerprint")
        .exists());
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
    m.seed_builtin_skins(&temp_root().join("not-exist"))
        .unwrap();
    let _ = fs::remove_dir_all(m.root());
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn embedded_default_skin_json_matches_resource_file() {
    let manifest = SkinManifest::parse(&serde_json::from_str(DEFAULT_SKIN_JSON).unwrap()).unwrap();
    assert_eq!(manifest.id, DEFAULT_SKIN_ID);
}

/// resources/skins 下的全部内置皮肤必须能通过校验，且目录名与皮肤 id 一致
#[test]
fn all_builtin_resource_skins_are_valid() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/skins");
    let mut checked = 0;
    for entry in fs::read_dir(&dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let skin_json = path.join("skin.json");
        if !skin_json.exists() {
            continue;
        }
        let content = fs::read_to_string(&skin_json).unwrap();
        let value: serde_json::Value = serde_json::from_str(&content).unwrap();
        let manifest = SkinManifest::parse(&value)
            .unwrap_or_else(|e| panic!("内置皮肤 {} 校验失败: {}", path.display(), e));
        assert_eq!(
            manifest.id,
            entry.file_name().to_string_lossy(),
            "内置皮肤目录名与 id 需一致: {}",
            path.display()
        );
        checked += 1;
    }
    assert!(checked >= 5, "内置皮肤数量异常: {}", checked);
}
