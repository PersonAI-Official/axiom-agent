fn main() {
    // 使用不含默认应用 manifest 的构建：manifest 改由下方 embed_app_manifest()
    // 通过 `cargo:rustc-link-arg` 链接进全部产物（bin / cdylib / lib 单元测试等）。
    // 原因：tauri-build 默认只为 bin 目标嵌入 resource.rc，lib 单元测试二进制
    // 缺少 Common-Controls v6 manifest 时，tauri-plugin-dialog/rfd 引入的
    // TaskDialogIndirect 无法从 System32 的 comctl32 v5 解析，
    // 测试进程会以 0xc0000139 (STATUS_ENTRYPOINT_NOT_FOUND) 无法启动。
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(
        tauri_build::WindowsAttributes::new_without_app_manifest(),
    ))
    .expect("tauri_build failed");
    compile_plugin_proto();
    embed_app_manifest();
}

/// 使用 tonic-build 生成 axiom.plugin.v1 gRPC 客户端代码（输出到 OUT_DIR，
/// 由 src/plugin_proto.rs 通过 include! 引入；只生成客户端，不生成服务端骨架）。
fn compile_plugin_proto() {
    // 优先使用 PROTOC 环境变量指定的 protoc；
    // 未指定时使用 protoc-bin-vendored 内置的 protoc，无需系统安装
    if std::env::var("PROTOC").is_err() {
        std::env::set_var(
            "PROTOC",
            protoc_bin_vendored::protoc_bin_path().expect("protoc-bin-vendored 初始化失败"),
        );
    }
    tonic_build::configure()
        .build_server(false)
        .compile_protos(&["proto/axiom.plugin.v1.proto"], &["proto"])
        .expect("axiom.plugin.v1 proto 编译失败");
    println!("cargo:rerun-if-changed=proto/axiom.plugin.v1.proto");
}

/// 与 tauri-build 默认 manifest 相同的 Common-Controls v6 依赖声明。
#[cfg(windows)]
fn embed_app_manifest() {
    const MANIFEST_RC: &str = r#"1 24
{
" <assembly xmlns=""urn:schemas-microsoft-com:asm.v1"" manifestVersion=""1.0""> "
" <dependency> "
" <dependentAssembly> "
" <assemblyIdentity "
" type=""win32"" "
" name=""Microsoft.Windows.Common-Controls"" "
" version=""6.0.0.0"" "
" processorArchitecture=""*"" "
" publicKeyToken=""6595b64144ccf1df"" "
" language=""*"" "
" /> "
" </dependentAssembly> "
" </dependency> "
" </assembly> "
}
"#;
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc = out_dir.join("app-manifest.rc");
    std::fs::write(&rc, MANIFEST_RC).unwrap();
    embed_resource::compile_for_everything(rc, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}

#[cfg(not(windows))]
fn embed_app_manifest() {}
