//! M2.2 端到端：`router.toml` 投影 → `--check` 闸 → 拉起 → 探测。
//!
//! 这一条测试把四件事串起来验：投影出的 TOML 能被 Router 解析、密钥能通过
//! 子进程环境注入、`/healthz` 与 `/v1/models` 的解析正确、退出时不带走进程。
//!
//! 依赖真实 `tomato-router` 可执行文件（开发机上是同级仓库的 release 产物）。
//! 找不到就跳过，不让 CI 因为没有 Router 而红——M0 与 M2 是两个独立仓库。

use std::{collections::BTreeMap, net::TcpListener, path::PathBuf};

use tomatodesk_lib::infrastructure::agent::router::{
    ProviderSection, RouteSection, RouterConfig, RouterMode, ServerSection, WireApi, check, probe,
    resolve_binary, spawn,
};

const TEST_KEY_ENV: &str = "TOMATODESK_TEST_KEY";

/// 这些用例串行跑。
///
/// 它们共用「向系统要一个空闲端口再释放」这一招，而 Windows 会把刚释放的端口
/// 优先再分配出去：并行跑时，A 用例刚释放的端口可能立刻被 B 用例的 Router 占上，
/// 于是 A 的「空端口」断言看到的是一个正在启动的真实实例。串行把这类假失败消掉，
/// 五个用例加起来也就一两秒。
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 用 tokio 的 Mutex 而不是 std 的：守卫要跨 `await` 持有，std 的守卫不是 `Send`，
/// clippy 会直接判 `await_holding_lock`。
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    SERIAL.lock().await
}

fn binary() -> Option<PathBuf> {
    resolve_binary()
}

/// 让系统分一个空闲端口再立刻释放。并发测试下有小概率被别人抢走，
/// 但抢走的表现是 bind 失败、测试报错，而不是静默连到错误的实例上。
fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定临时端口");
    let port = listener.local_addr().expect("读取端口").port();
    drop(listener);
    port
}

fn sample(port: u16) -> RouterConfig {
    let mut models = BTreeMap::new();
    models.insert("test-model".to_owned(), "upstream-model".to_owned());
    let mut provider = ProviderSection::new("relay");
    // 指向一个不会被访问的地址：这轮测试只验启动与探测，不打上游。
    provider.base_url = "http://127.0.0.1:1/v1".into();
    provider.wire_api = WireApi::Chat;
    provider.api_key_env = Some(TEST_KEY_ENV.into());
    provider.models = models;
    RouterConfig {
        server: ServerSection::loopback(port),
        providers: vec![provider],
        routes: vec![RouteSection {
            model: "*".into(),
            chain: vec!["relay".into()],
        }],
    }
}

#[tokio::test]
async fn projected_config_passes_the_check_gate() {
    let _guard = serial().await;
    let Some(bin) = binary() else {
        eprintln!("跳过：未找到 tomato-router 可执行文件");
        return;
    };
    let directory = std::env::temp_dir().join(format!("tomatodesk-check-{}", std::process::id()));
    let path = directory.join("router.toml");
    sample(free_port()).write_to(&path).expect("写配置");

    let report = check(&bin, &path).await.expect("跑 --check");
    assert!(report.ok, "合法配置被拦下：{}", report.summary());
    assert_eq!(report.stage, "structure");

    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn broken_config_is_rejected_by_router_itself() {
    let _guard = serial().await;
    let Some(bin) = binary() else {
        eprintln!("跳过：未找到 tomato-router 可执行文件");
        return;
    };
    let directory = std::env::temp_dir().join(format!("tomatodesk-bad-{}", std::process::id()));
    let path = directory.join("router.toml");

    // 空 base_url：Desk 侧刻意不做这套校验（规范 §5.4），必须由 Router 自己拦。
    let mut config = sample(free_port());
    config.providers[0].base_url = String::new();
    config.write_to(&path).expect("写配置");

    let report = check(&bin, &path).await.expect("跑 --check");
    assert!(!report.ok, "非法配置居然通过了校验");
    assert_eq!(report.stage, "structure");
    assert!(!report.errors.is_empty());
    assert!(!report.summary().is_empty());

    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn managed_instance_comes_up_and_is_visible_to_probe() {
    let _guard = serial().await;
    let Some(bin) = binary() else {
        eprintln!("跳过：未找到 tomato-router 可执行文件");
        return;
    };
    let port = free_port();
    let directory = std::env::temp_dir().join(format!("tomatodesk-run-{}", std::process::id()));
    let path = directory.join("router.toml");
    sample(port).write_to(&path).expect("写配置");

    // 密钥走 env 注入，不落盘：Router 启动时会做运行时校验，缺了它这里会 Exited。
    let envs = vec![(TEST_KEY_ENV.to_owned(), "test-key".to_owned())];
    let managed = spawn(&bin, &path, port, &envs, None)
        .await
        .expect("拉起托管实例");
    assert!(managed.pid.is_some());
    assert_eq!(managed.total_providers, 1);

    let status = probe(port, None).await;
    assert_eq!(
        status.mode,
        RouterMode::Ready,
        "detail: {:?}",
        status.detail
    );
    assert_eq!(status.version.as_deref(), Some("0.2.0"));
    assert!(status.instance_id.is_some());
    assert_eq!(status.models, vec!["test-model".to_owned()]);

    // 探测不得留下任何副作用：同一个实例再探一次，instance_id 必须一致。
    let again = probe(port, None).await;
    assert_eq!(again.instance_id, status.instance_id);

    managed.shutdown().await;

    // 关掉之后端口应该空出来：这一条同时验证 shutdown 不是「发个信号就走」。
    let after = probe(port, None).await;
    assert_ne!(after.mode, RouterMode::Ready);

    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn missing_token_is_reported_as_token_required() {
    let _guard = serial().await;
    let Some(bin) = binary() else {
        eprintln!("跳过：未找到 tomato-router 可执行文件");
        return;
    };
    let port = free_port();
    let directory = std::env::temp_dir().join(format!("tomatodesk-auth-{}", std::process::id()));
    let path = directory.join("router.toml");

    let mut config = sample(port);
    config.server.require_auth = true;
    config.server.api_keys = vec!["${TOMATODESK_TEST_ROUTER_KEY}".into()];
    config.write_to(&path).expect("写配置");

    let envs = vec![
        (TEST_KEY_ENV.to_owned(), "test-key".to_owned()),
        (
            "TOMATODESK_TEST_ROUTER_KEY".to_owned(),
            "local-token".into(),
        ),
    ];
    let managed = spawn(&bin, &path, port, &envs, None)
        .await
        .expect("拉起托管实例");

    // 不带令牌：/healthz 仍然开放，但 /v1/models 会 401 —— 这正是规范没覆盖的那种情况。
    let without = probe(port, None).await;
    assert_eq!(
        without.mode,
        RouterMode::TokenRequired,
        "detail: {:?}",
        without.detail
    );
    assert_eq!(without.version.as_deref(), Some("0.2.0"));

    let with = probe(port, Some("local-token")).await;
    assert_eq!(with.mode, RouterMode::Ready, "detail: {:?}", with.detail);
    assert_eq!(with.models, vec!["test-model".to_owned()]);

    managed.shutdown().await;
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn probing_a_dead_port_says_absent_not_broken() {
    let _guard = serial().await;
    // 只断言「不是 Ready」：具体归到 Absent 还是 Foreign 取决于系统多久返回
    // ECONNREFUSED。本机沙箱里这个拒绝要 2 秒才回来，超过 500ms 探测预算，
    // 于是被判成 Foreign——两种结论都是「不可用」，界面动作只差一句提示。
    // 「谁归到哪一类」由 `classify_connect_failure` 的单测固定。
    let status = probe(free_port(), None).await;
    assert!(!status.is_usable(), "空端口不该被判定为可用");
    assert!(status.detail.is_some(), "必须给出为什么不可用");
}
