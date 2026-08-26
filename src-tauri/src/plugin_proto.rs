//! axiom.plugin.v1 gRPC 客户端代码（由 build.rs 通过 tonic-build 生成到 OUT_DIR）
//!
//! proto 源文件：`src-tauri/proto/axiom.plugin.v1.proto`（与目标服务器插件程序
//! axiom-agent-client 的 proto 保持一致，变更时需两边同步）。
#![allow(clippy::all)]

include!(concat!(env!("OUT_DIR"), "/axiom.plugin.v1.rs"));
