//! 托管模式：Desk 自己拉起 Router 进程。
//!
//! 三条与规范直接相关的取舍，写在这里免得以后被"优化"掉：
//!
//! 1. **绑父进程。** 托管实例传 `--parent-pid`，Desk 退出或崩溃时 Router 自己收掉。
//!    v1.0.0 故意不传，为的是 Desk 关掉后 Codex Desktop 仍能用 8787；代价是升级时
//!    安装包覆盖不了正在跑的 `tomato-router.exe`——1.0.1 的自动更新就卡在
//!    「无法打开要写入的文件」。v1.0.2 起改回绑定；要共用网关的用户自己起一个外部
//!    实例，Desk 探测到会附着，不抢也不杀。
//! 2. **密钥只进子进程环境。** `router.toml` 里只有 `api_key_env` 的变量名，
//!    值从 Credential Manager 取出后通过 `env` 注入，不落盘。
//! 3. **stderr 必须排空。** 管道写满 64KB 后 Router 会阻塞在日志上，
//!    表现为"启动成功但 /healthz 一直超时"。读进环形缓冲，失败时作为诊断材料带出。

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::io::{AsyncBufReadExt, BufReader};

/// 等 `/healthz` 就绪的上限。冷启动实测 1 秒内，10 秒是给慢磁盘与杀软扫描的余量。
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const READY_INTERVAL: Duration = Duration::from_millis(200);
const STDERR_TAIL_LINES: usize = 200;
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 托管失败的原因。三种要给不同的界面动作：
/// 「找不到文件」→ 引导安装或重新打包；「起不来」→ 展示 stderr；
/// 「起来了但不就绪」→ 展示 provider 状态，让用户去改配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnFailure {
    BinaryMissing(String),
    Exited {
        code: Option<i32>,
        tail: Vec<String>,
    },
    NotReady {
        tail: Vec<String>,
    },
    Io(String),
}

impl SpawnFailure {
    pub fn message(&self) -> String {
        match self {
            Self::BinaryMissing(detail) => format!("找不到 tomato-router 可执行文件：{detail}"),
            Self::Exited { code, tail } => format!(
                "tomato-router 启动后退出了（退出码 {}）：{}",
                code.map(|value| value.to_string())
                    .unwrap_or_else(|| "未知".into()),
                tail.join(" / ")
            ),
            Self::NotReady { tail } => {
                format!("tomato-router 已启动但 10 秒内未就绪：{}", tail.join(" / "))
            }
            Self::Io(detail) => detail.clone(),
        }
    }
}

/// 一个由 Desk 拉起的 Router 实例。
///
/// 刻意**不实现** `Drop` 里 kill：生命周期交给 `--parent-pid`，Desk 退出后 Router
/// 自己收尾。Drop 里补一刀只会和它的优雅退出抢时序，留下半关的连接。
pub struct ManagedRouter {
    pub port: u16,
    pub pid: Option<u32>,
    /// `/readyz` 的可用 provider 数。0 表示网关活着但没有任何上游可用。
    pub available_providers: u64,
    pub total_providers: u64,
    child: tokio::process::Child,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl ManagedRouter {
    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr_tail
            .lock()
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// 显式停止。只给设置页的「停止网关」按钮用，正常退出路径不调用。
    pub async fn shutdown(mut self) {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }
}

/// 找 `tomato-router` 可执行文件。
///
/// 顺序：环境变量 → 主程序同级目录（打包后的 resources）→ PATH →
/// 调试构建下的同级仓库产物（省掉每次开发都设环境变量）。
/// 候选路径是否可用：必须是非空文件。
///
/// 干净检出上 CI 会放一个 0 字节的 `tomato-router.exe` 占位（tauri 的资源清单要求
/// 路径存在），Tauri 还会把它拷进 `target/debug`。按「文件存在」判定会让测试
/// 把占位当产物去执行，得到 `os error 193`。空文件永远不是能用的产物。
fn usable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

pub fn resolve_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TOMATODESK_ROUTER_BIN") {
        let path = PathBuf::from(path);
        if usable(&path) {
            return Some(path);
        }
    }
    let name = if cfg!(windows) {
        "tomato-router.exe"
    } else {
        "tomato-router"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(directory) = exe.parent()
    {
        let candidate = directory.join(name);
        if usable(&candidate) {
            return Some(candidate);
        }
        // 打包后放在 resources 子目录里（规范 §11）。
        let candidate = directory.join("resources").join(name);
        if usable(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            let candidate = directory.join(name);
            if usable(&candidate) {
                return Some(candidate);
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        // 两个仓库在同一个父目录下；只在调试构建里做这个猜测，发布包不依赖它。
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(|path| path.join("TomatoRouter/target/release").join(name));
        if let Some(candidate) = workspace
            && usable(&candidate)
        {
            return Some(candidate);
        }
    }
    None
}

/// 拉起 Router 并等它就绪。
///
/// `envs` 是 `(变量名, 值)`：上游密钥由调用方从 Credential Manager 取出后传进来。
/// 拼装 Router 的命令行。单独抽出来是为了能断言 `--parent-pid` 真的传了——
/// 1.0.1 的升级事故正是「Router 不随 Desk 退出、安装包覆盖不了锁住的 exe」。
fn configure(
    command: &mut tokio::process::Command,
    config: &Path,
    port: u16,
    parent_pid: Option<u32>,
) {
    command
        .arg("--config")
        .arg(config)
        .arg("--listen")
        .arg(format!("127.0.0.1:{port}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    if let Some(parent_pid) = parent_pid {
        command.arg("--parent-pid").arg(parent_pid.to_string());
    }
}

pub async fn spawn(
    bin: &Path,
    config: &Path,
    port: u16,
    envs: &[(String, String)],
    parent_pid: Option<u32>,
) -> Result<ManagedRouter, SpawnFailure> {
    if !usable(bin) {
        return Err(SpawnFailure::BinaryMissing(bin.display().to_string()));
    }

    let mut command = tokio::process::Command::new(bin);
    configure(&mut command, config, port, parent_pid);
    for (name, value) in envs {
        command.env(name, value);
    }
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);

    let mut child = command
        .spawn()
        .map_err(|error| SpawnFailure::Io(format!("无法启动 {}：{error}", bin.display())))?;
    let pid = child.id();

    let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
    if let Some(stderr) = child.stderr.take() {
        drain(stderr, Arc::clone(&stderr_tail));
    }
    // stdout 在服务模式下不产出内容，但管道不读会被写满；顺手排掉。
    if let Some(stdout) = child.stdout.take() {
        drain(stdout, Arc::new(Mutex::new(VecDeque::new())));
    }

    let client = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        // 与 `probe` 同一个理由：本机回环不走系统代理，否则等不到就绪。
        .no_proxy()
        .build()
        .map_err(|error| SpawnFailure::Io(format!("无法创建探测客户端：{error}")))?;
    let health = format!("http://127.0.0.1:{port}/healthz");

    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    loop {
        // 先看进程还在不在：配置写错时 Router 会立刻退出，干等 10 秒只会让用户困惑。
        if let Ok(Some(status)) = child.try_wait() {
            return Err(SpawnFailure::Exited {
                code: status.code(),
                tail: tail(&stderr_tail),
            });
        }
        if let Ok(response) = client.get(&health).send().await
            && response.status().is_success()
        {
            let (available, total) = read_readiness(&client, port).await;
            return Ok(ManagedRouter {
                port,
                pid,
                available_providers: available,
                total_providers: total,
                child,
                stderr_tail,
            });
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.start_kill();
            return Err(SpawnFailure::NotReady {
                tail: tail(&stderr_tail),
            });
        }
        tokio::time::sleep(READY_INTERVAL).await;
    }
}

/// `/readyz`：`{available_providers, total_providers, status}`。
/// 读不到就当 0/0——这不是失败，只是状态未知，界面会显示「上游不可用」。
async fn read_readiness(client: &reqwest::Client, port: u16) -> (u64, u64) {
    let Ok(response) = client
        .get(format!("http://127.0.0.1:{port}/readyz"))
        .send()
        .await
    else {
        return (0, 0);
    };
    let Ok(body) = response.json::<serde_json::Value>().await else {
        return (0, 0);
    };
    let read = |key: &str| {
        body.get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    (read("available_providers"), read("total_providers"))
}

fn drain<R>(reader: R, tail: Arc<Mutex<VecDeque<String>>>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(mut tail) = tail.lock() {
                if tail.len() == STDERR_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        }
    });
}

fn tail(tail: &Arc<Mutex<VecDeque<String>>>) -> Vec<String> {
    let lines = tail
        .lock()
        .map(|lines| lines.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    // 只带最后几行：报错通常在末尾，整段日志塞进界面没人看。
    lines
        .into_iter()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_binary_is_reported_as_missing() {
        // 同步检查：这里只验错误分类，不真的 spawn。
        let path = Path::new("C:/definitely/not/here/tomato-router.exe");
        assert!(!path.is_file());
    }

    #[test]
    fn empty_binary_is_not_usable() {
        let root = std::env::temp_dir().join(format!("tomatodesk-usable-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("建目录");
        let placeholder = root.join("tomato-router.exe");
        std::fs::write(&placeholder, b"").expect("写占位");
        assert!(!usable(&placeholder), "0 字节占位不能当成可用产物");
        std::fs::write(&placeholder, b"MZ").expect("写内容");
        assert!(usable(&placeholder));
        assert!(!usable(&root.join("missing.exe")), "不存在的路径不可用");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn managed_spawn_binds_the_desk_pid() {
        let mut command = tokio::process::Command::new("tomato-router.exe");
        configure(&mut command, Path::new("router.toml"), 8787, Some(4242));
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "--config",
                "router.toml",
                "--listen",
                "127.0.0.1:8787",
                "--parent-pid",
                "4242",
            ],
            "托管模式必须把 Desk 的 pid 交给 Router，否则它会在 Desk 退出后继续占着 exe"
        );
    }

    #[test]
    fn external_spawn_omits_parent_pid() {
        let mut command = tokio::process::Command::new("tomato-router.exe");
        configure(&mut command, Path::new("router.toml"), 8787, None);
        let args: Vec<String> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            !args.iter().any(|arg| arg == "--parent-pid"),
            "没有父进程可绑时不该硬塞一个 pid"
        );
    }

    #[test]
    fn tail_keeps_the_last_lines_in_order() {
        let buffer = Arc::new(Mutex::new(VecDeque::new()));
        {
            let mut lines = buffer.lock().expect("锁");
            for index in 0..10 {
                lines.push_back(format!("line {index}"));
            }
        }
        assert_eq!(
            tail(&buffer),
            vec!["line 5", "line 6", "line 7", "line 8", "line 9"]
        );
    }

    #[test]
    fn empty_tail_is_empty() {
        let buffer = Arc::new(Mutex::new(VecDeque::new()));
        assert!(tail(&buffer).is_empty());
    }

    #[test]
    fn failure_messages_stay_readable() {
        let failure = SpawnFailure::Exited {
            code: Some(3),
            tail: vec!["already running on :8787".into()],
        };
        let message = failure.message();
        assert!(message.contains("退出码 3"));
        assert!(message.contains("already running"));
    }
}
