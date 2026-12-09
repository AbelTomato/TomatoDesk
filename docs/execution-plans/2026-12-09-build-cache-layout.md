# 实施计划：收敛 Rust 构建缓存到单一目录

- 状态：已完成（S1–S8，CI 一条待 push 后确认）
- 创建日期：2026-12-09
- 最后更新：2026-12-09 15:35
- 负责人：AbelTomato
- 取代：`docs/execution-plans/tomatodesk-mvp.md` 第 221 行「Cargo 编译缓存继续使用 `%TEMP%\TomatoDesk\cargo-target`」的决策

## 目标

把散落在 5 个目录里的 Rust 编译缓存收敛到仓库外的单一目录 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk`，让 C 盘的 `%TEMP%` 不再承载构建产物，并让同一批 crate 只编译一次。

## 背景与现状

### 现状：5 个 target 目录，合计约 98 GB

| 目录 | 体积 | 写入方 |
| ---- | ---- | ------ |
| `D:\...\src-tauri\target` | 47.0 GB | `pnpm tauri:dev`、在 `src-tauri` 下裸跑的 `cargo test/build/clippy`（默认目录） |
| `%TEMP%\TomatoDesk\cargo-target` | 17.3 GB | `scripts/windows-cargo.ps1`、`scripts/build-installer.ps1` |
| `%TEMP%\TomatoDesk\cargo-verify` | 15.2 GB | 自动化任务临时指定的 `CARGO_TARGET_DIR` |
| `%TEMP%\TomatoDesk\cargo-clippy` | 13.1 GB | 同上；2026-12-07 的 dev 实例就从这里启动 |
| `artifacts\cargo-target` | 5.7 GB | 2026-11-25 C 盘爆满时的应急目录，之后无人回收 |

C 盘三个目录合计 45.6 GB，与当时 C 盘剩余空间（46.5 GB）基本相等。

### 四条成因

1. **没有 `.cargo/config.toml`。** 默认 target 由调用方式决定：走脚本的进 `%TEMP%`，不走的进 `src-tauri/target`，两份互不复用。
2. **`%TEMP%` 会被系统清理。** 2026-12-08 的 `CACHEDIR.TAG` 消失、`libsqlite3-sys` 的 `bindgen.rs` 丢失、指纹仍判「构建脚本是最新的」导致 `include!` 失败，就是外部清理动过这个目录。把缓存放在系统清扫区，等于把可重建的缓存变成了会自坏的缓存。
3. **并行任务各开一个目录。** cargo 对同一 target 加独占锁，第二个进程停在 `Blocking waiting for file lock`；为了不排队，自动化各自指定 `CARGO_TARGET_DIR=...\cargo-verify` / `...\cargo-clippy`，每个都是完整冷编，且没有脚本会回来删。
4. **profile 未调过。** `[profile.dev]` 用默认 `debug = true`（完整调试信息），单个 `.pdb` 257 MB；`src-tauri/target/debug` 里 `deps\` 24 GB、`incremental\` 19 GB。

### 约束（不能违反）

- target **不能**放在 `\\wsl.localhost` 文件系统上：Windows Cargo 的增量锁文件与原子重命名会失败（2026-11-23 结论，仍有效）。
- `scripts/build-installer.ps1` 需要从 target 的 `release\bundle\nsis` 取安装包，路径必须可预期。
- CI 与本地共用一个仓库，任何写死本机盘符的配置都不能入库。

## 技术方案与决策

### D-BC-1 target 放仓库外的 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk`

仓库内 `artifacts/cargo-target` 也在 D 盘，但会被 `du`、备份工具、杀软全盘扫描和 IDE 索引反复扫到；仓库外目录删仓库时不影响、也不参与仓库扫描。D 盘当前剩余 119.6 GB，容得下一份 40 GB 量级的缓存。

**执行时的修正**：`D:\` 根目录带 System 属性，在根级建目录被系统拒绝（`Access to the path 'D:\build-cache' is denied`）。实际路径改为 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk` —— 仍是仓库外、同在 D 盘，只是往上提了一层。`setup-build-cache.ps1` 的默认值已按此设定，可用 `-TargetDirectory` 或环境变量 `TOMATODESK_BUILD_CACHE` 覆盖。

### D-BC-2 单一 target，本地排队，不引入 sccache

本地开发选择「不重复编译」：所有入口落同一目录，并行构建交给 cargo 的独占锁排队。等待几十秒，远小于一次 15 GB 的冷编。sccache 能进一步让多目录共享编译结果，但多一个工具、多一份需要限额的缓存，在当前只有一份 target 的前提下收益不成立，暂不引入。

CI 不受此决策影响：每个 run 是一台全新机器、单 job 串行，本来就没有可排队的对象，也没有配 `actions/cache`。

### D-BC-3 config 不入库，由脚本生成；脚本显式设同一路径

`.cargo/config.toml` 写的是本机绝对路径，入库会让 CI 也去找 `D:`。因此：

- `.cargo/config.toml` 加入 `.gitignore`，由 `scripts/setup-build-cache.ps1` 生成（幂等）。
- `windows-cargo.ps1` 与 `build-installer.ps1` 调用该脚本拿到路径后，**仍然显式设置 `CARGO_TARGET_DIR`**，指向与 config 完全相同的路径。
- 双保险的理由：Tauri CLI 是通过 `cargo metadata` 的 `target_directory` 找产物的，理论上读得到 config；但这条链路没有实测过。两条路指向同一路径时，无论 Tauri 读的是哪一边，都不会产生第二个目录。

### D-BC-4 dev profile 只保留行号级调试信息，依赖不带

```toml
[profile.dev]
debug = "line-tables-only"

[profile.dev.package."*"]
debug = false
```

- 自己写的 crate 保留行号表：断点仍能停在正确的行，panic 回溯仍有文件名与行号。
- 依赖一律不带调试信息：不会去单步 tokio / tauri 内部，而 `deps\` 的 24 GB 大头正是它们的调试信息。代价是回溯穿过依赖时只有函数名。
- `incremental` **保留**：它是「改一行重编」从分钟级降到秒级的主要来源，19 GB 在 D 盘可以接受。
- 注意 `debug` 只影响调试信息，不影响 `opt-level` 与 `debug-assertions`，运行时行为不变。

### D-BC-5 回收靠脚本 + 明文禁令，不靠自觉

- 新增 `scripts/clean-build-cache.ps1`：默认只报告各目录体积与最后写入时间；`-Purge` 清 `%TEMP%\TomatoDesk\cargo-*` 这类非主目录；`-Reset` 删主 target（等价 `cargo clean`）。只按白名单动作，不碰日志与 `t*-backup`。
- `AGENTS.md` 写明：禁止为并行构建新建 target 目录；需要并行就让 cargo 等锁。

## 范围

### 包含

- `scripts/setup-build-cache.ps1`：建目录、写 `.cargo/config.toml`、返回路径。
- `scripts/windows-cargo.ps1`、`scripts/build-installer.ps1`：改用统一路径，不再默认写 `%TEMP%`。
- `src-tauri/Cargo.toml`：新增 `[profile.dev]` 与 `[profile.dev.package."*"]`。
- `scripts/clean-build-cache.ps1`：缓存报告与回收。
- 清理 5 个旧目录。
- `docs/development.md`、`AGENTS.md` 更新；`.gitignore` 增加 `.cargo/config.toml`。

### 不包含

- CI 加 `actions/cache`（能省 3–5 分钟，另开计划）。
- sccache 或分布式编译。
- 兄弟仓库 `TomatoRouter` / `TomatoAgent` 的 target 布局。
- 清理 `artifacts\edge-profile`（164 MB）、`artifacts\build-tmp`（52 MB）等非 Rust 产物。
- `%TEMP%\TomatoDesk` 下的日志与 `t7-backup` / `t8-backup`（各 31 MB，是用户数据备份，不是缓存）。

## 实施步骤

1. [x] **S1 建缓存目录与 config。** 新增 `scripts/setup-build-cache.ps1`：解析仓库根，创建 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk`，在 `<repo>\.cargo\config.toml` 写入 `[build] target-dir = "D:/AbelTomato_Files/Developer/build-cache/tomatodesk"`（内容未变则不重写），最后输出该路径。支持 `-TargetDirectory` 覆盖与 `-Quiet`（只输出路径，供其他脚本调用）。
2. [x] **S2 收口两个包装脚本。** `windows-cargo.ps1` 去掉 `Join-Path $env:TEMP "TomatoDesk\cargo-target"` 的默认值，改为调用 S1 拿路径并显式设置 `CARGO_TARGET_DIR`；`build-installer.ps1` 同样处理，末尾从同一路径读 `release\bundle\nsis`。
3. [x] **S3 调整 dev profile。** 在 `src-tauri/Cargo.toml` 增加 D-BC-4 的两段配置。
4. [x] **S4 全仓清查残留。** grep `CARGO_TARGET_DIR`、`cargo-verify`、`cargo-clippy`、`TomatoDesk\cargo-target`，确认除 S2 之外没有第二处写入路径（含 `.workbuddy/`、`docs/` 里的历史命令示例）。另修 `2026-11-26-inbox-email-connector.md` 里一段会误导人手动设 `CARGO_TARGET_DIR` 的复跑命令。
5. [x] **S5 新增回收脚本。** `scripts/clean-build-cache.ps1`，按 D-BC-5 的白名单实现，默认只读。
6. [x] **S6 清理旧目录。** 确认无 cargo / tauri / node 构建进程后，删除 `src-tauri\target`、`%TEMP%\TomatoDesk\cargo-target`、`cargo-verify`、`cargo-clippy`、`artifacts\cargo-target`。实际执行时 `%TEMP%` 下三个 `cargo-*` 目录已被用户先行清理，只需删 `src-tauri\target`（63.2 GB）与 `artifacts\cargo-target`（6.6 GB）。
7. [x] **S7 更新文档。** `docs/development.md` 新增「构建缓存布局」一节，并修正第 235、357 行的 `%TEMP%` 表述；`AGENTS.md` 的「本机环境与工具链」改掉 `%TEMP%\TomatoDesk\cargo-target` 的说法并加入禁令。
8. [x] **S8 验证并记录。** 按「验证方式」逐条执行，结果写入当天开发日志与本文进度记录。

## 涉及文件与模块

- `scripts/setup-build-cache.ps1`：新增，生成 config 与目录。
- `scripts/clean-build-cache.ps1`：新增，报告与回收。
- `scripts/windows-cargo.ps1`：改 target 解析（第 15–22 行）。
- `scripts/build-installer.ps1`：改 target 解析（第 17–19 行）与产物目录（第 48 行）。
- `src-tauri/Cargo.toml`：新增 `[profile.dev]`、`[profile.dev.package."*"]`。
- `.gitignore`：新增 `/.cargo/config.toml`。
- `.cargo/config.toml`：新增，本机文件，不入库。
- `docs/development.md`、`AGENTS.md`：文档更新。

## 验证方式

| 检查 | 命令 | 预期 |
| ---- | ---- | ---- |
| config 生效 | `cargo metadata --manifest-path src-tauri/Cargo.toml --no-deps --format-version 1` | `target_directory` 为 `D:/AbelTomato_Files/Developer/build-cache/tomatodesk` |
| 裸 cargo 不写默认目录 | 在 `src-tauri` 下 `cargo check` | `src-tauri\target` 不存在 |
| 包装脚本一致 | `scripts\windows-cargo.ps1 clippy` | 打印的 target 为 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk`，且不新建其他目录 |
| dev 入口 | `pnpm tauri:dev` | 产物为 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk\debug\tomatodesk.exe` |
| 出包 | `scripts\build-installer.ps1` | 安装包从 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk\release\bundle\nsis` 取出，`artifacts\installers\<版本>\<短提交号>\` 内有 exe / `.sig` / `.sha256` / `manifest.json` |
| 并发行为 | 两个终端同时 `cargo check` | 第二个打印 `Blocking waiting for file lock`，结束后仍只有一个 target 目录 |
| 目录收敛 | `Get-ChildItem %TEMP%\TomatoDesk`、`Test-Path src-tauri\target` | 前者只剩日志与 `t*-backup`；后者为 False |
| 瘦身效果 | 比较 `.pdb` 体积与 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk` 总量 | 单 pdb 从 257 MB 降到几十 MB 量级；总目录明显低于 47 GB |
| 调试信息仍可用 | 触发一次 panic，看回溯 | 仍有文件名与行号 |
| CI 不受影响 | push 后看 `Validate Windows build` | 全绿；runner 上没有 `.cargo/config.toml`，走默认目录 |

## 风险与回滚

- **风险：Tauri CLI 不读 config 的 `target-dir`，产物落回 `src-tauri/target`，而打包脚本去新路径找安装包。** 缓解：S2 里两个脚本显式设 `CARGO_TARGET_DIR`，与 config 同路径；即使 Tauri 只认环境变量，落点也一致。这是本计划唯一的未实测环节，S8 第一条必须真跑一次出包确认。
- **风险：改 profile 触发全量重编。** 一次性成本，debug 几分钟、正式出包约 13 分钟。
- **风险：单一 target 下，dev 实例运行中执行 `cargo build` 会撞「exe 被占用」。** Windows 不能覆盖运行中的 exe。`cargo test` / `clippy` / `check` 不产出同名 exe，`tauri build` 走 `release/`，都不冲突；只有 `cargo build` 需要先关掉 dev 实例。写进 `docs/development.md`。
- **风险：自动化仍带 `CARGO_TARGET_DIR` 另开目录。** 缓解：S4 清查 + `AGENTS.md` 禁令 + `clean-build-cache.ps1` 能报告出非主目录。
- **回滚：** 删除 `.cargo/config.toml`，`git revert` 两个脚本与 `Cargo.toml` 的改动，即可回到「脚本写 `%TEMP%`、裸 cargo 写 `src-tauri/target`」的旧行为。旧目录已删，回滚后首次构建同样是冷编。

## 完成标准

- [x] 所有构建入口（裸 cargo、两个脚本、`pnpm tauri:dev`、出包）的 target 都是 `D:\AbelTomato_Files\Developer\build-cache\tomatodesk`
- [x] `src-tauri\target`、`%TEMP%\TomatoDesk\cargo-*`、`artifacts\cargo-target` 已清空，且连续两次完整构建后仍不存在
- [x] C 盘 `%TEMP%\TomatoDesk` 只剩日志与备份目录
- [x] 一次完整出包成功，`manifest.json` 的 `sha256` 与安装包实测一致
- [ ] CI 的 `Validate Windows build` 仍绿（本地无法验证，需 push 后看）
- [x] `docs/development.md` 与 `AGENTS.md` 已更新，当天开发日志已补

## 进度记录

- 2026-12-09 10:35：计划创建。已确认现状（5 个目录、合计约 98 GB）、四项决策与验收口径；未开始改动。
- 2026-12-09 15:35：S1–S8 执行完毕。S8 实测结果：`cargo metadata` 的 `target_directory` 为 `D:/AbelTomato_Files/Developer/build-cache/tomatodesk`；裸 `cargo check` 冷编 6m51s、未生成 `src-tauri\target`；`windows-cargo.ps1 clippy` 打印同一路径、51s 通过；完整出包 26m49s（release 冷编 24m37s），安装包从新目录取出并落到 `artifacts\installers\1.0.0\5664e7d\`，manifest 的 `sha256` 与实测一致（`bac56fd2…`）；并发两个 `cargo clippy`，第二个打印 `Blocking waiting for file lock` 后排队完成，仍只有一个目录。体积：缓存总量 3.3 GB（debug 1.2 + release 2.1，原 98 GB），最大 `.pdb` 12.8 MB（原 257 MB）。出包时为脏树，manifest 记 `workingTreeDirty: true`，正式 1.0.0 包需在提交后重出。
