//! 更新模块单元测试（系统设置 → 关于：检查更新 / 立即更新下载 / 安装重启）
//!
//! 通过本地 mock HTTP 服务端模拟远程更新服务（`crab-serverapi::version` 的
//! `GET /api/v1/versions/latest` 与 `GET /api/v1/versions/{id}/download` 签名地址
//! 接口，以及签名直链的安装包字节流），全链路验证：
//! 1. compare_versions — 宽松版本号比较
//! 2. UpdateStatus 序列化 — 与前端 `update:status-changed` 事件的 camelCase 契约
//! 3. check_remote — 发现新版本 / 已是最新（业务 404、版本不高于当前）/ 缺版本号 /
//!    当前平台无更新包，并校验公开接口契约（无 Authorization 头）与产品编码查询参数
//! 4. download — 签名地址获取 → 安装包直链下载落盘（文件名契约 / 内容一致 /
//!    Downloaded 状态 / Downloading 进度上报），以及无更新可下载时拒绝、
//!    远端下载失败 / 缺下载地址时落 Error 状态
//! 5. apply — 非 Downloaded 状态拒绝、返回版本与路径、安装包缺失时报错不启动
//!
//! 注意：服务端白名单放行 `GET /api/v1/versions/**` 与 `POST /api/v1/versions/*/download-count`，
//! 版本接口是公开接口——axiom-agent 的版本查询与签名地址请求**不携带 Authorization 头**，
//! 产品编码经 `product_code` 查询参数上送，测试按此契约断言。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axiom_agent_desktop_lib::updater::{
    self, check_remote, compare_versions, current_os_type, UpdateStatus,
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// ==================== 本地 mock 更新服务端 ====================

/// 记录一次收到的请求（供断言请求路径 / 鉴权头 / 产品编码）
#[derive(Debug, Clone)]
struct RecordedRequest {
    path: String,
    query: String,
    authorization: Option<String>,
    product_code: Option<String>,
}

/// mock 服务端配置
struct MockConfig {
    /// `/api/v1/versions/latest` 返回的完整 JSON 信封
    latest_body: String,
    /// `/api/v1/versions/{id}/download` 返回的完整 JSON 信封；None 时默认返回 file_url
    download_body: Option<String>,
    /// `/files` 直链返回的安装包字节
    file_body: Vec<u8>,
    /// `/files` 直链返回的 HTTP 状态码（500 模拟下载失败）
    file_status: u16,
}

struct MockUpdateServer {
    /// 形如 `http://127.0.0.1:{port}`，直接作为 serverurl 传给被测代码
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl MockUpdateServer {
    /// 绑定空闲端口并启动 mock 服务端（accept 循环挂在当前 tokio 运行时上，
    /// 测试结束随运行时一起销毁）
    async fn start(config: MockConfig) -> Self {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mock 服务端绑定端口失败");
        let port = listener.local_addr().unwrap().port();
        let file_url = format!("http://127.0.0.1:{port}/files/axiom-agent_9.9.9.exe");
        let requests_loop = requests.clone();
        let file_url_loop = file_url.clone();

        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let config = MockConfig {
                    latest_body: config.latest_body.clone(),
                    download_body: config.download_body.clone(),
                    file_body: config.file_body.clone(),
                    file_status: config.file_status,
                };
                let file_url = file_url_loop.clone();
                let requests = requests_loop.clone();
                tokio::spawn(async move {
                    handle_conn(stream, config, &file_url, requests).await;
                });
            }
        });

        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            requests,
        }
    }

    fn recorded(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

async fn handle_conn(
    mut stream: tokio::net::TcpStream,
    config: MockConfig,
    file_url: &str,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
) {
    let Some(raw) = read_request(&mut stream).await else {
        return;
    };
    let (path, query, headers) = parse_request(&raw);
    requests.lock().unwrap().push(RecordedRequest {
        path: path.clone(),
        query,
        authorization: headers.get("authorization").cloned(),
        product_code: headers.get("x-product-code").cloned(),
    });

    if path == "/api/v1/versions/latest" {
        respond_json(&mut stream, 200, &config.latest_body).await;
    } else if path.starts_with("/api/v1/versions/") && path.ends_with("/download") {
        let body = config.download_body.unwrap_or_else(|| {
            json!({ "code": 0, "message": "OK", "data": { "download_url": file_url } }).to_string()
        });
        respond_json(&mut stream, 200, &body).await;
    } else if path.starts_with("/files/") {
        respond_file(&mut stream, config.file_status, &config.file_body).await;
    } else {
        respond_json(&mut stream, 404, &json!({ "code": 404, "message": "not found" }).to_string())
            .await;
    }
}

/// 读取一个 HTTP 请求（读到头部结束标记为止；请求均为无 body 的 GET）
async fn read_request(stream: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    Some(String::from_utf8_lossy(&buf).to_string())
}

/// 解析请求行与头部（头部键统一小写）
fn parse_request(raw: &str) -> (String, String, HashMap<String, String>) {
    let mut lines = raw.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let _method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    (path, query, headers)
}

async fn respond_json(stream: &mut tokio::net::TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
}

/// 下发安装包直链；200 时分两半写入并在中间留 400ms 窗口，
/// 供测试可靠观察到 Downloading 中间进度状态
async fn respond_file(stream: &mut tokio::net::TcpStream, status: u16, body: &[u8]) {
    if status != 200 {
        let resp = format!(
            "HTTP/1.1 {status} Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        return;
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let (half1, half2) = body.split_at(body.len() / 2);
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(half1).await;
    let _ = stream.flush().await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let _ = stream.write_all(half2).await;
    let _ = stream.flush().await;
}

// ==================== 测试辅助 ====================

/// 服务端「发现新版本」响应信封（packages 只含指定平台的安装包）
fn latest_envelope(version_number: &str, os_type: i32) -> String {
    json!({
        "code": 0,
        "message": "OK",
        "data": {
            "id": "vid-100",
            "version_number": version_number,
            "release_date": "2026-09-01",
            "packages": [
                { "id": "pkg-1", "os_type": os_type, "file_name": "axiom-agent_9.9.9.exe" }
            ]
        }
    })
    .to_string()
}

/// UpdateAvailable 共享状态（下载的前置状态）
fn update_available_status() -> UpdateStatus {
    UpdateStatus::UpdateAvailable {
        version: "9.9.9".into(),
        version_id: "vid-100".into(),
        release_date: "2026-09-01".into(),
    }
}

/// 独立临时目录作为 data_dir，避免污染运行时数据
fn temp_data_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("axiom-agent-updater-test-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 更新包文件名契约：产品编码 + 版本号 + 平台扩展名（与服务端更新契约一致）
fn expected_installer_name(version: &str) -> String {
    let ext = match std::env::consts::OS {
        "windows" => "exe",
        "macos" => "dmg",
        "linux" => "deb",
        _ => "AppImage",
    };
    format!("axiom-agent_{version}.{ext}")
}

// ==================== compare_versions ====================

#[test]
fn test_compare_versions() {
    assert_eq!(compare_versions("1.2.0", "1.2.0"), Ordering::Equal);
    assert_eq!(compare_versions("1.2.1", "1.2.0"), Ordering::Greater);
    // 逐段数值比较，非字典序
    assert_eq!(compare_versions("1.10.0", "1.9.0"), Ordering::Greater);
    // v / V 前缀
    assert_eq!(compare_versions("v1.3.0", "1.2.9"), Ordering::Greater);
    assert_eq!(compare_versions("V2.0", "1.9.9"), Ordering::Greater);
    // 缺段按 0
    assert_eq!(compare_versions("1.2", "1.2.0"), Ordering::Equal);
    assert_eq!(compare_versions("1", "1.0.0"), Ordering::Equal);
    assert_eq!(compare_versions("0.9.9", "1.0.0"), Ordering::Less);
    // 非数字段截断为 0
    assert_eq!(compare_versions("1.2.0-beta", "1.2.0"), Ordering::Equal);
}

// ==================== UpdateStatus 序列化契约 ====================

#[test]
fn test_update_status_serde_matches_frontend_protocol() {
    let available = serde_json::to_value(UpdateStatus::UpdateAvailable {
        version: "9.9.9".into(),
        version_id: "vid-100".into(),
        release_date: "2026-09-01".into(),
    })
    .unwrap();
    assert_eq!(available["type"], "updateAvailable");
    assert_eq!(available["version"], "9.9.9");
    assert_eq!(available["versionId"], "vid-100");
    assert_eq!(available["releaseDate"], "2026-09-01");

    let downloaded = serde_json::to_value(UpdateStatus::Downloaded {
        version: "9.9.9".into(),
        file_path: String::from("C:\\updates\\axiom-agent_9.9.9.exe"),
    })
    .unwrap();
    assert_eq!(downloaded["type"], "downloaded");
    assert_eq!(downloaded["filePath"], "C:\\updates\\axiom-agent_9.9.9.exe");

    let installing = serde_json::to_value(UpdateStatus::Installing {
        version: "9.9.9".into(),
    })
    .unwrap();
    assert_eq!(installing["type"], "installing");
    assert_eq!(installing["version"], "9.9.9");

    let error = serde_json::to_value(UpdateStatus::Error {
        message: "下载失败".into(),
    })
    .unwrap();
    assert_eq!(error["type"], "error");
    assert_eq!(error["message"], "下载失败");
}

// ==================== check_remote（检查更新） ====================

/// 远端版本更高且有当前平台安装包 → UpdateAvailable；
/// 校验公开接口契约：无 Authorization 头、`product_code` 查询参数上送产品编码
#[tokio::test]
async fn test_check_remote_finds_update_available() {
    let server = MockUpdateServer::start(MockConfig {
        latest_body: latest_envelope("v9.9.9", current_os_type()),
        download_body: None,
        file_body: vec![],
        file_status: 200,
    })
    .await;

    let status = check_remote("1.5.0", &server.base_url).await.unwrap();

    assert!(
        matches!(&status, UpdateStatus::UpdateAvailable { version, version_id, release_date }
            if version == "9.9.9" && version_id == "vid-100" && release_date == "2026-09-01"),
        "实际状态: {status:?}"
    );

    let reqs = server.recorded();
    assert_eq!(reqs.len(), 1, "应恰好发出一次最新版本查询");
    assert_eq!(reqs[0].path, "/api/v1/versions/latest");
    assert!(
        reqs[0].query.contains("product_code=axiom-agent"),
        "query={}",
        reqs[0].query
    );
    assert!(
        reqs[0].authorization.is_none(),
        "公开版本接口不应携带 Authorization 头: {:?}",
        reqs[0].authorization
    );
    assert!(
        reqs[0].product_code.is_none(),
        "公开版本接口不依赖产品请求头: {:?}",
        reqs[0].product_code
    );
}

/// 服务端业务 404（无可用版本）→ UpToDate
#[tokio::test]
async fn test_check_remote_up_to_date_on_business_404() {
    let server = MockUpdateServer::start(MockConfig {
        latest_body: json!({ "code": 404, "message": "无可用版本" }).to_string(),
        download_body: None,
        file_body: vec![],
        file_status: 200,
    })
    .await;

    let status = check_remote("1.5.0", &server.base_url).await.unwrap();

    assert!(matches!(status, UpdateStatus::UpToDate), "实际状态: {status:?}");
}

/// 服务端版本不高于当前版本 → UpToDate（相同 / 更低各验证一次）
#[tokio::test]
async fn test_check_remote_up_to_date_when_not_newer() {
    for remote in ["1.5.0", "1.4.9"] {
        let server = MockUpdateServer::start(MockConfig {
            latest_body: latest_envelope(remote, current_os_type()),
            download_body: None,
            file_body: vec![],
            file_status: 200,
        })
        .await;

        let status = check_remote("1.5.0", &server.base_url).await.unwrap();

        assert!(matches!(status, UpdateStatus::UpToDate), "remote={remote}, 实际状态: {status:?}");
    }
}

/// 服务端版本信息缺版本号 → 报错
#[tokio::test]
async fn test_check_remote_errors_when_version_number_missing() {
    let server = MockUpdateServer::start(MockConfig {
        latest_body: json!({ "code": 0, "message": "OK", "data": { "id": "vid-100" } }).to_string(),
        download_body: None,
        file_body: vec![],
        file_status: 200,
    })
    .await;

    let err = check_remote("1.5.0", &server.base_url).await.unwrap_err();

    assert!(err.to_string().contains("版本号"), "err={err}");
}

/// 无当前平台的安装包 → 报错
#[tokio::test]
async fn test_check_remote_errors_when_no_package_for_current_platform() {
    let server = MockUpdateServer::start(MockConfig {
        latest_body: latest_envelope("9.9.9", 999),
        download_body: None,
        file_body: vec![],
        file_status: 200,
    })
    .await;

    let err = check_remote("1.5.0", &server.base_url).await.unwrap_err();

    assert!(err.to_string().contains("暂无更新包"), "err={err}");
}

// ==================== download（立即更新：远端下载安装包） ====================

/// 完整下载链路：签名地址获取 → 直链下载落盘；
/// 校验最终 Downloaded 状态、文件名契约、内容一致、进度上报与请求头
#[tokio::test]
async fn test_download_installer_from_remote() {
    let file_body: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    let server = MockUpdateServer::start(MockConfig {
        latest_body: latest_envelope("v9.9.9", current_os_type()),
        download_body: None,
        file_body: file_body.clone(),
        file_status: 200,
    })
    .await;
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    let shared = Arc::new(tokio::sync::Mutex::new(update_available_status()));
    let data_dir = temp_data_dir("download");

    let download_shared = shared.clone();
    let download_dir = data_dir.clone();
    let server_url = server.base_url.clone();
    let task = tokio::spawn(async move {
        updater::download(download_shared, download_dir, server_url, handle).await
    });

    // 下载期间轮询共享状态，观察 Downloading 进度上报
    let mut max_progress = 0.0f64;
    loop {
        match &*shared.lock().await {
            UpdateStatus::Downloading { progress, .. } => max_progress = max_progress.max(*progress),
            UpdateStatus::Downloaded { .. } | UpdateStatus::Error { .. } => break,
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    task.await.unwrap().expect("下载应成功");

    // 最终状态：Downloaded + 文件路径指向 {data_dir}/updates/
    let final_status = shared.lock().await.clone();
    let expected_path = data_dir.join("updates").join(expected_installer_name("9.9.9"));
    match &final_status {
        UpdateStatus::Downloaded { version, file_path } => {
            assert_eq!(version, "9.9.9");
            assert_eq!(PathBuf::from(file_path), expected_path, "file_path={file_path}");
        }
        other => panic!("最终状态应为 downloaded，实际: {other:?}"),
    }

    // 更新包确实落盘且内容与远端一致
    let saved = std::fs::read(&expected_path).expect("更新包未落盘");
    assert_eq!(saved, file_body, "落盘内容与远端不一致");

    // 进度上报：mock 分两半下发（中间 400ms），至少应观察到 50% 的中间进度
    assert!(max_progress >= 50.0, "未观察到中间进度，max={max_progress}");

    // 请求链路：先带鉴权取签名地址（含 os_type），再拉取安装包直链
    let reqs = server.recorded();
    let download_req = reqs
        .iter()
        .find(|r| r.path == "/api/v1/versions/vid-100/download")
        .expect("未请求签名下载地址");
    assert!(
        download_req.authorization.is_none(),
        "公开下载地址接口不应携带 Authorization 头: {:?}",
        download_req.authorization
    );
    assert!(
        download_req.product_code.is_none(),
        "公开下载地址接口不依赖产品请求头: {:?}",
        download_req.product_code
    );
    assert!(
        download_req.query.contains(&format!("os_type={}", current_os_type())),
        "query={}",
        download_req.query
    );
    assert!(
        reqs.iter().any(|r| r.path.starts_with("/files/")),
        "未拉取安装包直链"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

/// 无可下载更新（状态非 UpdateAvailable）→ 拒绝且状态不变
#[tokio::test]
async fn test_download_rejects_when_no_update_available() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    let shared = Arc::new(tokio::sync::Mutex::new(UpdateStatus::Idle));
    let data_dir = temp_data_dir("reject");

    let result = updater::download(
        shared.clone(),
        data_dir,
        "http://127.0.0.1:1".into(),
        handle,
    )
    .await;

    let err = result.unwrap_err();
    assert!(err.to_string().contains("没有可下载的更新"), "err={err}");
    assert!(
        matches!(&*shared.lock().await, UpdateStatus::Idle),
        "拒绝后状态应保持不变"
    );
}

/// 直链返回 HTTP 500 → 下载失败并落 Error 状态
#[tokio::test]
async fn test_download_sets_error_status_on_file_http_failure() {
    let server = MockUpdateServer::start(MockConfig {
        latest_body: latest_envelope("v9.9.9", current_os_type()),
        download_body: None,
        file_body: vec![],
        file_status: 500,
    })
    .await;
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    let shared = Arc::new(tokio::sync::Mutex::new(update_available_status()));
    let data_dir = temp_data_dir("http-fail");

    let result = updater::download(
        shared.clone(),
        data_dir,
        server.base_url.clone(),
        handle,
    )
    .await;

    assert!(result.is_err(), "直链 500 时下载应失败");
    let final_status = shared.lock().await.clone();
    match &final_status {
        UpdateStatus::Error { message } => assert!(message.contains("HTTP 500"), "message={message}"),
        other => panic!("状态应为 error，实际: {other:?}"),
    }
}

/// 签名地址接口未返回 download_url → 下载失败并落 Error 状态
#[tokio::test]
async fn test_download_sets_error_status_when_download_url_missing() {
    let server = MockUpdateServer::start(MockConfig {
        latest_body: latest_envelope("v9.9.9", current_os_type()),
        download_body: Some(json!({ "code": 0, "message": "OK", "data": {} }).to_string()),
        file_body: vec![],
        file_status: 200,
    })
    .await;
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    let shared = Arc::new(tokio::sync::Mutex::new(update_available_status()));
    let data_dir = temp_data_dir("no-url");

    let result = updater::download(
        shared.clone(),
        data_dir,
        server.base_url.clone(),
        handle,
    )
    .await;

    let err = result.unwrap_err();
    assert!(err.to_string().contains("下载地址"), "err={err}");
    let final_status = shared.lock().await.clone();
    match &final_status {
        UpdateStatus::Error { message } => assert!(message.contains("下载地址"), "message={message}"),
        other => panic!("状态应为 error，实际: {other:?}"),
    }
}

// ==================== apply（安装已下载更新包 → 静默安装 + 自动重启） ====================

/// 非 Downloaded 状态（如 UpdateAvailable / Idle）→ 拒绝安装
#[tokio::test]
async fn test_apply_rejects_when_no_downloaded_package() {
    for status in [UpdateStatus::Idle, update_available_status()] {
        let shared = Arc::new(tokio::sync::Mutex::new(status));
        let err = updater::pending_install(&shared).await.unwrap_err();
        assert!(err.to_string().contains("没有可安装的更新"), "err={err}");
    }
}

/// Downloaded 状态 → 返回版本号与安装包路径
#[tokio::test]
async fn test_apply_pending_returns_downloaded_info() {
    let shared = Arc::new(tokio::sync::Mutex::new(UpdateStatus::Downloaded {
        version: "9.9.9".into(),
        file_path: "C:\\updates\\axiom-agent_9.9.9.exe".into(),
    }));

    let (version, file_path) = updater::pending_install(&shared).await.unwrap();

    assert_eq!(version, "9.9.9");
    assert_eq!(file_path, "C:\\updates\\axiom-agent_9.9.9.exe");
}

/// Downloaded 状态但安装包文件已被删除 → 报错且不启动安装
#[tokio::test]
async fn test_apply_errors_when_file_missing() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    let missing = temp_data_dir("missing").join("axiom-agent_9.9.9.exe");
    let shared = Arc::new(tokio::sync::Mutex::new(UpdateStatus::Downloaded {
        version: "9.9.9".into(),
        file_path: missing.to_string_lossy().to_string(),
    }));

    let err = updater::apply(shared, handle).await.unwrap_err();

    assert!(err.to_string().contains("更新包文件不存在"), "err={err}");
}
