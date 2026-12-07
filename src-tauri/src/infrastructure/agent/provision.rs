//! 「这个 harness 要不要先下载」的判定。
//!
//! Codex 走 `npx -y @zed-industries/codex-acp`。第一次运行前，npm 会先把适配器
//! （含约 170MB 的平台二进制）装进 npx 缓存；这一步**不产生任何 stdout/stderr**，
//! 探测的 10 秒预算只会在超时后报「没回话」。用户看到的是「起不来」，
//! 而真相是「还没下载」——两者的下一步动作完全不同，不能混成一句话。
//!
//! 所以判定必须在 spawn 之前做，且要快：只看 npx 缓存里有没有这个包，毫秒级。
//!
//! 只在**能确定缓存目录**时给结论。取不到缓存目录就返回 `None`，让调用方照常
//! spawn——宁可多等 10 秒，也不要凭空告诉用户「没装」。

use std::path::{Path, PathBuf};

/// 一次待完成的下载。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingInstall {
    /// 包名（已去掉版本号），比如 `@zed-industries/codex-acp`。
    pub package: String,
}

impl PendingInstall {
    /// 给用户的一句话。要点：说清「还没下载」、多大、以及怎么准备。
    ///
    /// 不带换行：这句话会进徽章的悬停提示与错误横幅，多行在那里会被压成一行。
    pub fn message(&self) -> String {
        format!(
            "「{}」还没下载到本机：首次使用需要联网准备（约 170MB，视网络需要几分钟）。\
             在终端执行 `npx -y {} --help` 一次，完成后回来点「探测」",
            self.package, self.package
        )
    }
}

/// 这个命令要不要先下载。`None` 表示「不需要」或「判断不了」。
pub fn pending_install(command: &str, args: &[String]) -> Option<PendingInstall> {
    let cache = cache_root();
    pending_install_in(command, args, cache.as_deref())
}

/// 判定本体。缓存目录作为参数传进来，测试才能覆盖「装了」与「没装」两条路；
/// `None` 表示缓存目录都取不到——这时不下结论，让调用方照常 spawn。
fn pending_install_in(
    command: &str,
    args: &[String],
    cache_root: Option<&Path>,
) -> Option<PendingInstall> {
    let package = npx_package(command, args)?;
    let cache = cache_root?;
    if installed(cache, &package) {
        return None;
    }
    Some(PendingInstall { package })
}

/// 从 `npx -y <pkg>` 里取出包名。只认 npx 家族：别的命令由 `resolve_program` 负责。
fn npx_package(command: &str, args: &[String]) -> Option<String> {
    let stem = Path::new(command.trim())
        .file_stem()?
        .to_string_lossy()
        .to_lowercase();
    if stem != "npx" {
        return None;
    }
    // 第一个非选项参数是包名。`npx --package a cmd` 这种形态不支持：
    // 判断错了会让本来能跑的命令被拦下来，宁可不判。
    let token = args
        .iter()
        .map(|arg| arg.trim())
        .find(|arg| !arg.is_empty() && !arg.starts_with('-'))?;
    package_name(token)
}

/// `@scope/name@1.2.3` → `@scope/name`；`name@1.2.3` → `name`。
///
/// 本地脚本与路径不是包，返回 `None`：`npx ./tool.js` 的「安装」就是文件本身。
fn package_name(token: &str) -> Option<String> {
    let lowered = token.to_lowercase();
    if token.starts_with('.')
        || token.starts_with('/')
        || token.starts_with('\\')
        || lowered.ends_with(".js")
        || lowered.ends_with(".mjs")
        || lowered.ends_with(".cjs")
        || lowered.ends_with(".ts")
    {
        return None;
    }
    // 作用域包的前缀 `@` 不是版本分隔符：从第二个 `@` 起才算版本。
    let cut = match token.strip_prefix('@') {
        Some(rest) => rest.find('@').map(|index| index + 1),
        None => token.find('@'),
    };
    let name = cut.map_or(token, |index| &token[..index]);
    (!name.is_empty()).then(|| name.to_owned())
}

/// npm 的缓存根目录。顺序与 npm 自己一致：环境变量 → 用户 `.npmrc` → 平台默认。
fn cache_root() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("npm_config_cache") {
        let path = PathBuf::from(value);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }
    if let Some(path) = npmrc_cache() {
        return Some(path);
    }
    default_cache_root()
}

/// 用户级 `.npmrc` 里的 `cache=`。只读第一处命中，不做变量展开——写相对路径的
/// 配置本来就少见，猜错比不猜更糟。
fn npmrc_cache() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let contents = std::fs::read_to_string(Path::new(&home).join(".npmrc")).ok()?;
    for line in contents.lines() {
        let line = line.trim();
        let Some(value) = line.strip_prefix("cache=") else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim_matches('\'');
        if value.is_empty() {
            continue;
        }
        return Some(expand_home(value, Path::new(&home)));
    }
    None
}

fn expand_home(value: &str, home: &Path) -> PathBuf {
    if let Some(rest) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\"))
    {
        return home.join(rest);
    }
    PathBuf::from(value)
}

/// 平台默认值。npm 在 Windows 上用 `%LOCALAPPDATA%\npm-cache`，其余用 `~/.npm`。
fn default_cache_root() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("npm-cache"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".npm"))
}

/// npx 把临时安装放在 `<cache>/_npx/<hash>/node_modules/<pkg>`。
/// 目录不存在就说明一次都没装过——这也是「没下载」的确定答案，不是「判断不了」。
fn installed(cache_root: &Path, package: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(cache_root.join("_npx")) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| entry.path().join("node_modules").join(package).is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn reads_the_package_from_the_usual_npx_invocation() {
        let found = npx_package("npx", &args(&["-y", "@zed-industries/codex-acp"]));
        assert_eq!(found.as_deref(), Some("@zed-industries/codex-acp"));
    }

    /// 描述符里存的是解析后的绝对路径，`file_stem` 必须照样认出 npx。
    #[test]
    fn recognises_npx_by_file_stem() {
        assert!(
            npx_package(
                r"D:\Software\Node.js\npx.cmd",
                &args(&["-y", "@zed-industries/codex-acp"])
            )
            .is_some()
        );
        assert!(npx_package("/usr/local/bin/npx", &args(&["-y", "pkg"])).is_some());
        assert!(npx_package("tomato-agent", &args(&["acp"])).is_none());
    }

    #[test]
    fn strips_the_version_but_keeps_the_scope() {
        assert_eq!(
            package_name("@zed-industries/codex-acp@0.15.0").as_deref(),
            Some("@zed-industries/codex-acp")
        );
        assert_eq!(package_name("pkg@1.2.3").as_deref(), Some("pkg"));
        assert_eq!(package_name("pkg").as_deref(), Some("pkg"));
    }

    /// 本地脚本不是包：把它当成「需要下载」会让本来能跑的命令被拦下来。
    #[test]
    fn local_scripts_are_not_packages() {
        assert!(package_name("./bin/tool.js").is_none());
        assert!(package_name("D:\\tools\\x.mjs").is_none());
        assert!(package_name("tool.cjs").is_none());
    }

    #[test]
    fn missing_package_dir_means_not_installed() {
        let root = tempdir();
        std::fs::create_dir_all(root.join("_npx/abc/node_modules/other")).expect("建目录");
        assert!(!installed(&root, "@zed-industries/codex-acp"));
    }

    #[test]
    fn package_in_any_npx_slot_counts_as_installed() {
        let root = tempdir();
        std::fs::create_dir_all(root.join("_npx/abc/node_modules/@zed-industries/codex-acp"))
            .expect("建目录");
        assert!(installed(&root, "@zed-industries/codex-acp"));
    }

    /// 缓存目录整个不存在时，一次都没装过——这是确定答案，不是「判断不了」。
    #[test]
    fn absent_cache_root_is_not_installed() {
        let root = tempdir().join("never-created");
        assert!(!installed(&root, "@zed-industries/codex-acp"));
    }

    /// 判定本体：没装 → 要下载；装了 → 不拦；缓存目录取不到 → 不下结论。
    #[test]
    fn decision_covers_the_three_outcomes() {
        let codex_args = args(&["-y", "@zed-industries/codex-acp"]);

        let empty = tempdir();
        let pending =
            pending_install_in("npx", &codex_args, Some(&empty)).expect("空缓存应判为没装");
        assert_eq!(pending.package, "@zed-industries/codex-acp");

        let warm = tempdir();
        std::fs::create_dir_all(warm.join("_npx/abc/node_modules/@zed-industries/codex-acp"))
            .expect("建目录");
        assert!(
            pending_install_in("npx", &codex_args, Some(&warm)).is_none(),
            "装好了就不该拦"
        );

        assert!(
            pending_install_in("npx", &codex_args, None).is_none(),
            "取不到缓存目录时不下结论"
        );
        assert!(
            pending_install_in("tomato-agent", &args(&["acp"]), Some(&empty)).is_none(),
            "非 npx 命令不归这里管"
        );
    }

    #[test]
    fn message_names_the_package_and_the_command() {
        let message = PendingInstall {
            package: "@zed-industries/codex-acp".to_owned(),
        }
        .message();
        assert!(message.contains("还没下载"), "{message}");
        assert!(
            message.contains("npx -y @zed-industries/codex-acp --help"),
            "{message}"
        );
        assert!(!message.contains('\n'), "文案会被压成一行：{message}");
    }

    /// 每次调用都拿到一个新目录：同一个测试里要同时有「空缓存」与「装好的缓存」。
    fn tempdir() -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "tomatodesk-provision-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("建临时目录");
        base
    }
}
