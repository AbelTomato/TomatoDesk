//! 历史链接记录回填：按来源升级或补齐缺失的标题与摘要。
//!
//! 默认 dry-run，只打印将要发生的变更；`--apply` 才写库，写前先做整库备份。
//! 命名规则与随手记的即时保存、后台补全共用 `link_label`，避免回填结果与日常写入不一致。

use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
    process::ExitCode,
};

use reqwest::Url;
use tomatodesk_lib::{
    domain::{Capture, EnrichState, LabelSource},
    infrastructure::{
        browser_fetch::{self, Landing},
        db::Database,
        link_label::{LinkLabels, labels_from_url, labels_with_metadata},
        web_metadata::fetch_web_metadata,
    },
};

const PROD_IDENTIFIER: &str = "com.tomatodesk.app";
const DEV_IDENTIFIER: &str = "com.tomatodesk.app.dev";

const USAGE: &str = "\
用法：backfill_capture_labels [--db <path>] [--dev] [--apply] [--fetch]
                              [--source <url|http_meta>] [--force] [--limit <n>]
                              [--report-tainted]

默认 dry-run，只打印将要发生的变更；--apply 才写库。
  --db <path>       指定数据库文件，缺省用应用的默认数据目录
  --dev             使用开发版（com.tomatodesk.app.dev）的数据目录
  --apply           真正写库，写前用 VACUUM INTO 备份到库文件旁的 backup/
  --fetch           额外联网抓取页面标题与描述，默认只按 URL 推导
  --source <name>   写入标签的来源：url（默认）或 http_meta（需配合 --fetch）
  --force           允许重写同来源的记录，默认只升级更高来源或补缺失字段
  --limit <n>       本次最多处理多少条
  --report-tainted  只读审计：列出地址可能被补全改写的记录，不写库、不联网
";

struct Options {
    db: Option<PathBuf>,
    dev: bool,
    apply: bool,
    fetch: bool,
    source: Option<LabelSource>,
    force: bool,
    limit: Option<usize>,
    report_tainted: bool,
}

impl Options {
    /// 返回 `Ok(None)` 表示用户要的是帮助信息。
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Self>, String> {
        let mut options = Self {
            db: None,
            dev: false,
            apply: false,
            fetch: false,
            source: None,
            force: false,
            limit: None,
            report_tainted: false,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--db" => {
                    let value = args.next().ok_or("--db 需要一个数据库路径")?;
                    options.db = Some(PathBuf::from(value));
                }
                "--dev" => options.dev = true,
                "--apply" => options.apply = true,
                "--fetch" => options.fetch = true,
                "--force" => options.force = true,
                "--report-tainted" => options.report_tainted = true,
                "--source" => {
                    let value = args.next().ok_or("--source 需要一个来源名")?;
                    options.source = Some(parse_source(&value)?);
                }
                "--limit" => {
                    let value = args.next().ok_or("--limit 需要一个整数")?;
                    let limit = value
                        .parse::<usize>()
                        .map_err(|_| format!("--limit 需要正整数，收到 {value}"))?;
                    if limit == 0 {
                        return Err("--limit 至少为 1".into());
                    }
                    options.limit = Some(limit);
                }
                "--help" | "-h" => return Ok(None),
                other => return Err(format!("未知参数：{other}")),
            }
        }
        if options.db.is_some() && options.dev {
            return Err("--db 与 --dev 只能选一个".into());
        }
        if options.source == Some(LabelSource::HttpMeta) && !options.fetch {
            return Err("--source http_meta 需要同时加 --fetch".into());
        }
        // 审计是只读模式，和设备上「看一眼有没有被改过」的用途绑死：
        // 允许与写库参数同时出现，就等于给了它悄悄改数据的机会。
        if options.report_tainted && options.apply {
            return Err("--report-tainted 只读，不能与 --apply 同时使用".into());
        }
        if options.report_tainted && options.fetch {
            return Err("--report-tainted 只读，不能与 --fetch 同时使用".into());
        }
        Ok(Some(options))
    }

    /// 实际写入的来源：没指定时，联网抓取用 `http_meta`，纯离线用 `url`。
    fn resolved_source(&self) -> LabelSource {
        self.source.unwrap_or(if self.fetch {
            LabelSource::HttpMeta
        } else {
            LabelSource::Url
        })
    }

    fn database_path(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.db {
            return Ok(path.clone());
        }
        let app_data = env::var_os("APPDATA").ok_or("找不到 APPDATA，请用 --db 指定数据库路径")?;
        let identifier = if self.dev {
            DEV_IDENTIFIER
        } else {
            PROD_IDENTIFIER
        };
        Ok(PathBuf::from(app_data)
            .join(identifier)
            .join("tomatodesk.sqlite3"))
    }
}

/// 脚本只产出离线可得的两种来源；`webview` 需要应用的 WebView，只能由界面里重试。
fn parse_source(value: &str) -> Result<LabelSource, String> {
    match value {
        "url" => Ok(LabelSource::Url),
        "http_meta" => Ok(LabelSource::HttpMeta),
        other => Err(format!(
            "未知来源 {other}，可选：url、http_meta（webview 只能在应用内重试）"
        )),
    }
}

fn main() -> ExitCode {
    let options = match Options::parse(env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("回填失败：{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let path = options.database_path()?;
    // 路径写错时不要新建一个空库再「成功」跑完：脚本只处理已存在的库。
    if !path.is_file() {
        return Err(format!("数据库不存在：{}，请用 --db 指定正确路径", path.display()).into());
    }

    // 审计用只读连接打开：连迁移都不跑，才配得上「不写库」这句话。
    let database = if options.report_tainted {
        Database::open_read_only(&path)?
    } else {
        Database::open(&path)?
    };
    if options.report_tainted {
        return report_tainted(&database);
    }
    if options.apply {
        println!("提示：执行前请先退出 TomatoDesk，避免与应用争用写锁。");
        let target = backup_path(&path);
        database.snapshot_to(&target)?;
        println!("已备份到 {}", target.display());
    }

    let source = options.resolved_source();
    let rows =
        database
            .captures()
            .list_link_label_candidates(source, options.force, options.limit)?;
    if rows.is_empty() {
        println!("没有需要补全或升级的链接记录。");
        return Ok(());
    }

    // 只有需要联网时才建运行时：默认路径完全离线。
    let runtime = if options.fetch {
        Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
        )
    } else {
        None
    };

    let mut written = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;

    for capture in &rows {
        let Some(url_text) = capture.url.as_deref() else {
            skipped += 1;
            continue;
        };
        let Ok(url) = Url::parse(url_text) else {
            failed += 1;
            eprintln!("跳过 {}：URL 无法解析（{url_text}）", capture.id);
            continue;
        };
        let (labels, actual_source) = labels_for(&runtime, &url);
        let Some(change) = plan(capture, &labels, actual_source, options.force) else {
            skipped += 1;
            continue;
        };

        if !options.apply {
            written += 1;
            println!("将处理 {}", describe(capture, &change));
            continue;
        }
        match apply(&database, capture, &labels, actual_source, options.force) {
            Ok(true) => {
                written += 1;
                println!("已处理 {}", describe(capture, &change));
            }
            // 读到写之间已被应用补全：不算失败，也不再打印。
            Ok(false) => skipped += 1,
            Err(error) => {
                failed += 1;
                eprintln!("写入失败 {}：{error}", capture.id);
            }
        }
    }

    let verb = if options.apply { "处理" } else { "可处理" };
    println!(
        "扫描 {} 条，{verb} {written} 条，跳过 {skipped} 条，失败 {failed} 条",
        rows.len()
    );
    if !options.apply && written > 0 {
        println!("未写库；确认无误后加 --apply 执行。");
    }
    if failed > 0 {
        return Err(format!("{failed} 条处理失败").into());
    }
    Ok(())
}

/// 取本次要写入的标签与实际来源；联网失败时退回 URL 推导，来源也退回 `url`。
fn labels_for(runtime: &Option<tokio::runtime::Runtime>, url: &Url) -> (LinkLabels, LabelSource) {
    let Some(runtime) = runtime else {
        return (labels_from_url(url), LabelSource::Url);
    };
    match runtime.block_on(fetch_web_metadata(url)) {
        Some(metadata) => {
            let stored_url = metadata
                .canonical_url
                .as_deref()
                .and_then(|value| Url::parse(value).ok())
                .unwrap_or_else(|| url.clone());
            (
                labels_with_metadata(&stored_url, &metadata),
                LabelSource::HttpMeta,
            )
        }
        None => (labels_from_url(url), LabelSource::Url),
    }
}

/// 本次真正会变化的字段；`None` 表示这条记录不用动。
struct Change {
    title: Option<String>,
    summary: Option<String>,
    /// 处理后记录的来源；只补缺失字段时保持原来源。
    source: LabelSource,
}

/// 与仓储层同一套规则：来源更高才整条升级，同来源只在 `--force` 时重写，否则只补空字段。
fn plan(
    capture: &Capture,
    labels: &LinkLabels,
    source: LabelSource,
    force: bool,
) -> Option<Change> {
    let current = capture.label_source;
    let upgrade = match current {
        None => true,
        Some(current) => {
            source.rank() > current.rank() || (force && source.rank() == current.rank())
        }
    };

    if upgrade {
        let title =
            (capture.title.as_deref() != Some(labels.title.as_str())).then(|| labels.title.clone());
        let summary = (capture.summary.as_deref() != Some(labels.summary.as_str()))
            .then(|| labels.summary.clone());
        // 同来源、内容也一致：没有可写的字段，不必算作一次处理。
        if title.is_none() && summary.is_none() && current == Some(source) {
            return None;
        }
        return Some(Change {
            title,
            summary,
            source,
        });
    }

    let title = is_missing(capture.title.as_deref()).then(|| labels.title.clone());
    let summary = is_missing(capture.summary.as_deref()).then(|| labels.summary.clone());
    if title.is_none() && summary.is_none() {
        return None;
    }
    Some(Change {
        title,
        summary,
        source: current.unwrap_or(source),
    })
}

fn is_missing(value: Option<&str>) -> bool {
    value.map(str::trim).is_none_or(str::is_empty)
}

/// 先尝试按来源升级；来源不够（或同层未加 --force）时只补空字段。
///
/// 任一写入成功都把状态落成 `resolved`，避免记录停留在 pending 让界面一直显示「抓取中」。
/// 只写标签，不改 `url`——补全看到的落地页可能是登录页或站点首页。
fn apply(
    database: &Database,
    capture: &Capture,
    labels: &LinkLabels,
    source: LabelSource,
    force: bool,
) -> Result<bool, tomatodesk_lib::infrastructure::db::DbError> {
    let upgraded = database
        .captures()
        .upgrade_link_labels(&capture.id, labels, source, force)?;
    let filled = if upgraded {
        false
    } else {
        database
            .captures()
            .fill_missing_link_labels(&capture.id, labels)?
    };
    if upgraded || filled {
        database
            .captures()
            .set_enrich_state(&capture.id, EnrichState::Resolved)?;
    }
    Ok(upgraded || filled)
}

/// 只列出本次真正会变化的字段，避免输出里出现「保留原值」的噪音。
fn describe(capture: &Capture, change: &Change) -> String {
    let mut lines = vec![format!(
        "{}  来源 {} → {}",
        capture.id,
        capture.label_source.map(LabelSource::as_str).unwrap_or("-"),
        change.source.as_str()
    )];
    if let Some(title) = &change.title {
        lines.push(format!(
            "    标题 {:?} → {:?}",
            capture.title.as_deref().unwrap_or(""),
            title
        ));
    }
    if let Some(summary) = &change.summary {
        lines.push(format!(
            "    摘要 {:?} → {:?}",
            capture.summary.as_deref().unwrap_or(""),
            summary
        ));
    }
    lines.join("\n")
}

/// 只读审计：列出地址可能被补全改写的记录。
///
/// 这些记录的原地址已经被覆盖，库里没有任何依据能推回去，所以这里既不写库也不联网。
/// 它的价值是把「还有哪些记录被改过」变成可见的——已污染的数据只能靠外部线索重存，
/// 但至少能确认范围，不必逐条翻列表去猜。
fn report_tainted(database: &Database) -> Result<(), Box<dyn Error>> {
    let captures = database.captures().list_link_captures()?;
    let tainted: Vec<(&Capture, String)> = captures
        .iter()
        .filter_map(|capture| taint_reason(capture).map(|reason| (capture, reason)))
        .collect();

    println!("只读审计：不写库、不联网。原地址一旦被覆盖，库里推不回来。\n");
    for (index, (capture, reason)) in tainted.iter().enumerate() {
        println!("{}. {}", index + 1, capture.id);
        println!("   地址    {}", capture.url.as_deref().unwrap_or("-"));
        println!("   标题    {}", capture.title.as_deref().unwrap_or("-"));
        println!(
            "   来源    {} · {}",
            capture.label_source.map(LabelSource::as_str).unwrap_or("-"),
            capture.enrich_state.as_str()
        );
        println!("   判定    {reason}");
        println!("   处理    按浏览器历史找回后重存，或删除这条\n");
    }

    if tainted.is_empty() {
        println!(
            "扫描 {} 条链接记录，没有发现疑似被改写的地址。",
            captures.len()
        );
    } else {
        println!(
            "扫描 {} 条链接记录，其中 {} 条疑似被改写。判定依据是地址形态，误判请人工确认。",
            captures.len(),
            tainted.len()
        );
    }
    Ok(())
}

/// 一条记录为什么可疑；`None` 表示从库里看不出问题。
///
/// 污染的机制是「地址被写成落地页」，所以线索也只在地址上：命中登录/验证路径、
/// 标题退化成地址本身，或被踢回站点首页。前两条与来源无关，第三条只对
/// `webview` 来源成立——`url` 与 `http_meta` 来源本身不会把地址写成首页。
fn taint_reason(capture: &Capture) -> Option<String> {
    let url = Url::parse(capture.url.as_deref()?).ok()?;

    if let Some(marker) = browser_fetch::auth_path_marker(&url) {
        return Some(format!("地址落在登录或验证页（路径含 {marker}）"));
    }

    let title = capture.title.as_deref().unwrap_or_default();
    // 同一地址下 `classify_landing` 只剩「标题就是地址」这一条会返回 LoginWall，
    // 正好是当时拦截页留下的痕迹。
    if browser_fetch::classify_landing(&url, &url, title) == Landing::LoginWall {
        return Some("标题就是地址本身，当时命中的是拦截页".into());
    }
    if capture.label_source == Some(LabelSource::Webview) && browser_fetch::is_homepage(&url) {
        return Some("地址是站点首页，补全时被踢回了首页".into());
    }
    None
}

fn backup_path(database: &Path) -> PathBuf {
    let directory = database
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("backup");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    directory.join(format!("tomatodesk-before-backfill-{stamp}.sqlite3"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomatodesk_lib::domain::{CaptureKind, LabelSource};

    fn parse(args: &[&str]) -> Result<Option<Options>, String> {
        Options::parse(args.iter().map(|arg| (*arg).to_string()))
    }

    fn capture(title: Option<&str>, summary: Option<&str>, source: Option<LabelSource>) -> Capture {
        Capture {
            id: "capture-1".into(),
            kind: CaptureKind::Link,
            source: "quick_capture".into(),
            url: Some("https://example.com/posts/hello".into()),
            title: title.map(str::to_owned),
            summary: summary.map(str::to_owned),
            note: None,
            body: None,
            repo_id: None,
            archived_at: None,
            label_source: source,
            enrich_state: EnrichState::Resolved,
            enrich_attempted_at: None,
            enrich_failures: 0,
            created_at: "2026-11-01T00:00:00Z".into(),
            updated_at: "2026-11-01T00:00:00Z".into(),
        }
    }

    fn labels() -> LinkLabels {
        LinkLabels {
            title: "Hello".into(),
            summary: "example.com · hello".into(),
        }
    }

    /// 默认必须是离线 dry-run：不带参数跑一次不该联网，也不该写库。
    #[test]
    fn defaults_to_offline_dry_run() {
        let options = parse(&[]).unwrap().unwrap();

        assert!(!options.apply);
        assert!(!options.fetch);
        assert!(!options.dev);
        assert!(!options.force);
        assert!(options.limit.is_none());
        assert_eq!(options.resolved_source(), LabelSource::Url);
    }

    #[test]
    fn parses_flags_and_limit() {
        let options = parse(&[
            "--apply",
            "--fetch",
            "--dev",
            "--source",
            "http_meta",
            "--force",
            "--limit",
            "20",
        ])
        .unwrap()
        .unwrap();

        assert!(options.apply && options.fetch && options.dev && options.force);
        assert_eq!(options.limit, Some(20));
        assert_eq!(options.resolved_source(), LabelSource::HttpMeta);
    }

    /// 带 --fetch 但不指定来源时，标签确实来自网页元数据。
    #[test]
    fn fetch_defaults_to_http_meta_source() {
        let options = parse(&["--fetch"]).unwrap().unwrap();
        assert_eq!(options.resolved_source(), LabelSource::HttpMeta);
    }

    #[test]
    fn rejects_conflicting_database_flags() {
        assert!(parse(&["--db", "a.sqlite3", "--dev"]).is_err());
    }

    #[test]
    fn rejects_bad_limit() {
        assert!(parse(&["--limit", "0"]).is_err());
        assert!(parse(&["--limit", "abc"]).is_err());
        assert!(parse(&["--limit"]).is_err());
    }

    /// 不联网却把来源标成 http_meta 会污染来源记录。
    #[test]
    fn rejects_http_meta_without_fetch() {
        assert!(parse(&["--source", "http_meta"]).is_err());
    }

    #[test]
    fn rejects_sources_that_need_the_app() {
        assert!(parse(&["--source", "webview"]).is_err());
        assert!(parse(&["--source"]).is_err());
    }

    #[test]
    fn help_skips_execution() {
        assert!(parse(&["--help"]).unwrap().is_none());
    }

    #[test]
    fn higher_source_upgrades_existing_labels() {
        let capture = capture(
            Some("hello · example.com"),
            Some("旧摘要"),
            Some(LabelSource::Url),
        );
        let change = plan(&capture, &labels(), LabelSource::HttpMeta, false).unwrap();

        assert_eq!(change.title.as_deref(), Some("Hello"));
        assert_eq!(change.summary.as_deref(), Some("example.com · hello"));
        assert_eq!(change.source, LabelSource::HttpMeta);
    }

    /// 同来源默认不动已有内容，只补缺失的一侧。
    #[test]
    fn same_source_only_fills_missing_sides() {
        let capture = capture(Some("hello · example.com"), None, Some(LabelSource::Url));
        let change = plan(&capture, &labels(), LabelSource::Url, false).unwrap();

        assert!(change.title.is_none());
        assert_eq!(change.summary.as_deref(), Some("example.com · hello"));
        assert_eq!(change.source, LabelSource::Url);
    }

    /// --force 才能重写同来源的记录，这是把历史 7 条重新处理一次的入口。
    #[test]
    fn force_rewrites_same_source() {
        let capture = capture(Some("旧标题"), Some("旧摘要"), Some(LabelSource::Url));
        let change = plan(&capture, &labels(), LabelSource::Url, true).unwrap();

        assert_eq!(change.title.as_deref(), Some("Hello"));
    }

    #[test]
    fn identical_labels_are_not_a_change() {
        let capture = capture(
            Some("Hello"),
            Some("example.com · hello"),
            Some(LabelSource::Url),
        );
        assert!(plan(&capture, &labels(), LabelSource::Url, false).is_none());
        assert!(plan(&capture, &labels(), LabelSource::Url, true).is_none());
    }

    fn link(url: &str, title: &str, source: Option<LabelSource>) -> Capture {
        let mut capture = capture(Some(title), Some("摘要"), source);
        capture.url = Some(url.into());
        capture
    }

    #[test]
    fn report_tainted_is_read_only() {
        let options = parse(&["--report-tainted"]).unwrap().unwrap();

        assert!(options.report_tainted);
        assert!(!options.apply && !options.fetch);
    }

    /// 审计和写库/联网互斥：让它能顺手写数据，就等于给了它悄悄改变结论的机会。
    #[test]
    fn report_tainted_rejects_write_flags() {
        assert!(parse(&["--report-tainted", "--apply"]).is_err());
        assert!(parse(&["--report-tainted", "--fetch"]).is_err());
    }

    #[test]
    fn detects_records_whose_url_was_replaced() {
        let signin = link(
            "https://www.zhihu.com/signin?next=%2Fp%2F687654321",
            "知乎 - 有问题，就会有答案",
            Some(LabelSource::Webview),
        );
        assert!(taint_reason(&signin).unwrap().contains("signin"));

        let unhuman = link(
            "https://zhihu.com/account/unhuman?type=U4E3Z1",
            "安全验证 · 知乎",
            Some(LabelSource::Webview),
        );
        assert!(taint_reason(&unhuman).unwrap().contains("unhuman"));

        let homepage = link(
            "https://www.zhihu.com/",
            "知乎 - 有问题，就会有答案",
            Some(LabelSource::Webview),
        );
        assert!(taint_reason(&homepage).unwrap().contains("首页"));

        // 拦截页没改地址、只把标题换成地址本身，这条也得查出来。
        let bare_title = link(
            "https://zhuanlan.zhihu.com/p/687654321",
            "zhuanlan.zhihu.com/p/687654321",
            Some(LabelSource::Url),
        );
        assert!(taint_reason(&bare_title).unwrap().contains("拦截页"));
    }

    /// 用户自己存的首页书签不该被当成污染，否则报告会失去可信度。
    #[test]
    fn healthy_links_are_not_flagged() {
        let article = link(
            "https://example.com/posts/hello",
            "Hello",
            Some(LabelSource::Webview),
        );
        assert!(taint_reason(&article).is_none());

        let bookmark = link("https://example.com/", "Example", Some(LabelSource::Url));
        assert!(taint_reason(&bookmark).is_none());
    }
}
