// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // 同一个可执行文件兼作 MCP server：harness 在 `session/new` 里按需 spawn 它，
    // 由它自己开只读连接读工作站数据（规范 §6.1 / D18）。
    // 必须在 Tauri 初始化之前拦下——这条路径不该加载 GUI、不该碰窗口。
    if std::env::args().any(|arg| arg == "--mcp-stdio") {
        std::process::exit(tomatodesk_lib::infrastructure::agent::mcp::run_stdio());
    }
    tomatodesk_lib::run()
}
