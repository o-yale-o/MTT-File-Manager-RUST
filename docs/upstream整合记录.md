# upstream 整合记录（基准账本）

> 目的：记录从原作者仓库（MTTamurex/MTT-File-Manager-RUST，本地 remote `upstream`）
> 整合了哪些提交、跳过了哪些、为什么。**下次整合前先读这份文档**，
> 只需评估「上次基准之后」的 upstream 新提交 + 上次跳过的候选。
>
> 追溯方式：每个整合提交都是 `git cherry-pick -x`，提交正文末尾带
> `(cherry picked from commit <upstream SHA>)`，所以
> `git log --grep "cherry picked from commit 4e18ec13"` 就能从本地 git
> 反查原作者的那次功能提交。

## 批次 2（2026-12-03）

- 整合分支：`integrate/upstream-batch2`（已合回 `main`）
- upstream 起点（上次基准）：`0c2e981b`
- **upstream 新基准（下次整合从这里往后看）**：`4e18ec13`
  （本批次挑入的最新 upstream 提交，也是 upstream `v0_2_15` 分支点附近）
- 净挑入：**41 个 upstream 提交**（40 个本批次 + 1 个批次1跳过表里的前置依赖）
  + 1 个本地适配提交
- 范围：GPU/渲染 12 个、启动体验 4 个、内存与性能 4 个、回收站/文件操作 3 个、
  驱动器与 BitLocker 2 个、索引与磁盘分析 5 个（含 2 个 access_scope）、
  工具栏/焦点/安装包/脚本/测试 6 个

### 前置补挑（批次1标记「下次整合候选」，本批次硬依赖）

| upstream | 本地 | 为什么必须先挑 |
|---|---|---|
| `990906d6` | `4516dd69` | 线程管理 + `startup_trace`。`0c2e981b` 之后的 GPU/驱动/索引提交大量调用 `crate::startup_trace::*`，不先挑会大面积编译失败 |
| `723ca3c6` | `9cf81a20` | 文件操作期间的缓存限额（`state/helpers/file_operation_memory.rs`）。`127147b4` 重写驱动器刷新时直接 `mod file_operation_memory;`，缺它无法编译 |

### ✅ 挑入（41 个，按 cherry-pick 顺序；本地提交 ← upstream）

| upstream | 本地 | 内容 |
|---|---|---|
| `990906d6` | `4516dd69` | 服务：索引线程管理 + 启动追踪（startup_trace，后续提交的诊断地基） |
| `29b2c1b0` | `0827fa11` | GPU：显卡适配器偏好（自动/独显/集显）+ 选择与持久化 |
| `723ca3c6` | `9cf81a20` | 状态：文件操作期间的缓存限额策略 |
| `127147b4` | `bb58d064` | 驱动器信息刷新 worker 重写 + 硬件查询调度 |
| `50f8a523` | `2ae935b1` | 工具栏：面包屑/地址栏渲染重构 |
| `390aac36` | `4d3b2035` | UI：图形后端与 GPU 偏好设置界面改进 |
| `ffe80567` | `139db72d` | GPU：vendor `egui-wgpu`，修「显示器由集显驱动时滚动卡顿」 |
| `7bd50919` | `bc5f08ff` | 脚本：PresentMon 抓帧分析脚本 |
| `290bde09` | `9c254bb4` | UI：提示「Intel 集显上 Vulkan 以拷贝方式呈现」 |
| `84cc0a94` | `c4797dcf` | GPU：可关闭主窗口 DWM blur-behind（性能） |
| `205a8ae6` | `17001eed` | GPU：检测并处理 Intel 集显渲染 |
| `d5432a12` | `3bfd8827` | GPU：移除 Intel 集显检测，改为 Vulkan 限制说明 |
| `5bd02ca2` | `1c1fec2f` | 复制引擎：删除时的回收站确认 + 自动消失 |
| `3b8328af` | `61a8ed89` | UI：后端设置里去掉跨适配器警告 |
| `d212f773` | `1a52ef72` | 视频：视频播放 GPU 选择（设置 + 播放） |
| `f1dfb6d0` | `5de14111` | Windows：检测 BitLocker 锁定盘 + 解锁向导 |
| `7ea6fafe` | `cd65384d` | Windows：BitLocker 解锁后刷新盘符图标 |
| `68c4751f` | `e57ed9e5` | 启动：cloak 主窗口，隐藏启动期几何变化/闪烁 |
| `24ed6188` | `071ade60` | 内存：空闲工作集修剪改为后台状态跟踪 |
| `4bad666c` | `bb08fc27` | mpv 预览：窗口缩放时停靠视频不再越界 |
| `4067aef7` | `d3266218` | 内存：工作集修剪后呈现一帧（避免空白） |
| `88f1ba2b` | `bfa0c46a` | 启动：时间线日志 + 字体预加载（首帧等字体就绪） |
| `775e05b2` | `11b1fdf3` | GPU：多 GPU 呈现 + Intel DX12 内存泄漏处理 |
| `6b3e5436` | `1925d204` | 启动：最终尺寸的一帧呈现后才撤 cloak |
| `0b6d096e` | `87d025c9` | GPU：始终在「驱动显示器的 GPU」上渲染 |
| `20276425` | `0c409c53` | GPU：集显检测 + 视频缩放档位（低负载 profile） |
| `2a819681` | `b5adccd1` | 视频：HDR/高负载也套用集显轻量 profile |
| `31cff739` | `52318698` | GPU：Glow 后端用 glFinish 节流帧，修滚动卡顿 |
| `bb0948c8` | `966ab26b` | 文档/文案：DX12 内存泄漏说明写清 |
| `782e975a` | `e54abf5b` | 基建：空闲修剪 + 规则监听器休眠逻辑 |
| `dbfb8ec9` | `f8eabf36` | 索引：用 MFT 更新跟踪并刷新硬链接名（**只取服务端部分**，见跳过表） |
| `d93c88f1` | `f5145d42` | 视频：单 GPU 场景的 GPU 偏好修正 |
| `31112117` | `da30b639` | access_scope：磁盘分析中限制客户端可见目录 |
| `72006b8b` | `43b6ee6a` | GPU：移除 Intel 的 Vulkan 渲染器偏好 |
| `df80dab0` | `aebd787a` | 文档：RTSS + DX12 多 GPU 内存泄漏已知问题 |
| `4bb1523c` | `723a83e1` | 安装包：关闭固实压缩，规避杀软误报 |
| `251a3bf4` | `95d0f812` | 回收站：大选择改为并行 Shell 操作 |
| `d26f2b72` | `2c04f364` | 焦点：文件操作后不再把焦点从别的应用抢回来 |
| `5325fef7` | `755eafec` | 测试：mpv 缩略图 PowerShell 对端加测试专用截止时间 |
| `8e66c88c` | `74c93b4d` | clippy：清理既有告警（含测试拆分） |
| `4e18ec13` | `0211ce2f` | access_scope：目录安全 ID 预取 + 持久缓存 |

### ❌ 跳过（评估后决定不合）

| upstream | 内容 | 跳过理由 |
|---|---|---|
| `3d3c7b01` | README 功能描述更新 | 本地 README 自管，与上游描述不符（同批次1的 `c6e9a8fc` 原则） |
| `dbfb8ec9` 的 **TS(MPEG-TS) 预览部分** | `content_preview`/`ts_preview`/`text_viewer` 一套预览架构 | 依赖批次1已跳过的 `8b7503e4`（文本查看器重做）；本地预览面板是自己的实现（`text_preview`/`docx_preview`/`xlsx_preview` 等），只保留该提交的服务端硬链接刷新部分 |
| `8e66c88c` 的 **service_control 测试拆分** | 把行内 `mod tests` 拆到 `service_control/tests.rs` | 上游那版拆分依赖批次1跳过表里的 `aa684952`（`prepare_install` 保留索引缓存），本地没有该函数，硬拆会编译不过 |

### 本地侧适配

- 整合适配提交 `41d2de6f`：
  - `app/operations/selection.rs`、`selection/detail_thumbnail.rs` 回退本地版
    （撤掉上游 TS 预览对选中判断的接入）；
  - `ui/app/lifecycle.rs` 取上游 3 参数签名 + `should_hold_startup_reveal`；
  - `app/operations/global_search.rs` 补 `InitialIndexingNoticeEvent::CacheReused` 分支；
  - `ui/tab_drag_preview/tests.rs` 补回上游拆出的测试模块；
  - `state/sidebar_tree_state/reveal/undo/tests.rs` 保本地版（上游新版测的是批次1
    跳过提交里的 API）；
  - 删除误带入的上游专属文件（`text_viewer/*`、`preview_panel/content_preview.rs`、
    `preview_panel/ts_preview.rs`、`service_control/tests.rs`）。
- `ui/theme/tests.rs`：面板填充色断言改为「按当前调色板推导」（`System` 主题会
  实采 Windows 调色板，不再是 egui 默认的 `#1B1B1B`）。
- 版本号：**仍由本地管理**，保持 `0.2.12`（上游 `0.2.14`/`0.2.15` 的版本号提交未取）。
- 验证：`cargo check --all-targets` 通过；`cargo test` 全量通过。

### 新增 vendor

- `vendor/egui-wgpu/`（来自 `ffe80567`，集显滚动卡顿补丁）+ `.gitignore` 白名单。

## 批次 1（2026-11-29）

- 整合分支：`integrate/upstream-batch1`（已合回 `main`）
- upstream 起点：`e11e0a69`（v0.2.13 版本号提交之前的最后一个评估点）
- **upstream 基准（下次整合从这里往后看）**：`0c2e981b`
  （本批次挑入的最新的 upstream 提交；`0c2e981b` 之后 upstream 的新提交
  才是下次要评估的对象）

### ✅ 挑入（11 个，按 cherry-pick 顺序）

| upstream | 内容 |
|---|---|
| `1b5073a0` | 删除操作时暂停/取消文件夹大小计算（delete_engine/activity + 目录索引失效 worker） |
| `4e9539de` | MTT 复制引擎：目录原子快速移动 + 遥测 |
| `ff7f5258` | 回收站批量删除追踪与回退（后续回收站提交的地基） |
| `b8ec51de` | 同卷快速回收（**注意**：后面被 upstream 自己在 `8d40e7e9` 撤销，成对挑入只为满足中间提交的依赖，净效果为零） |
| `1a4ec3eb` | 回收站批量资格追踪优化 |
| `d539e252` | 复制成功后进度窗自动关闭选项 |
| `6b16a46e` | 回收站流式枚举 + 变更通知 |
| `e9cb970d` | 主题化「清空回收站」（冲突已解：`file_operation_worker/handlers.rs` 保留本地 `handle_empty_recycle_bin` + 取 upstream 注释） |
| `619b0f27` | 清空回收站的主题/传统 UI 选择 |
| `8d40e7e9` | 撤销同卷快速回收（README 冲突已解：保 ours） |
| `0c2e981b` | 回收站删除选中项 + 实时进度 |
| `bd5b5e9a` | sevenz-rust2 升级 0.21.1 |

（表里 12 行是含成对撤销的完整清单，净挑入 11 个功能提交。）

### ❌ 跳过（评估后决定不合，理由如下）

| upstream | 内容 | 跳过理由 |
|---|---|---|
| `89eb75c8` | 保存页签分组 + 快速访问（67 文件） | **被本地取代**：我们的【快速打开】/收藏分组/左侧停靠栏重构（de2b2d86、fb448af0）功能更完整，合并会正面冲突 |
| `89009f88` | saved tab groups 的 workspace 持久化 | 同上，且直接改 folder_groups 表结构，与本地 schema 冲突 |
| `8b7503e4` | 文本查看器 Markdown 预览 + 高级解码（32 文件） | **被本地取代**：本地已有 Markdown 预览、encoding_rs+chardetng 解码链、虚拟化渲染 |
| `c6e9a8fc` | README 文案 | 与本地 README 状态不符 |
| `52296910` | 页签"替换"改"追加"语义 | 方向值得借鉴，但动页签打开核心路径，与本地页签改动需仔细核对（**下次整合候选**） |
| `723ca3c6` | 文件操作期间缓存限制 | 基建类，收益稳定性（**下次整合候选**） |
| `990906d6` | 线程管理 + 启动追踪 | 基建类（**下次整合候选**） |
| `aa684952` | 服务重装时保留搜索索引缓存 | 依赖 upstream 的 service 组件，本地未必齐全（**下次整合候选**） |
| `4950d743` | non-USN 扫描计划/延迟对账 | 小众场景（**下次整合候选**） |
| `fedcd63f` | published file staging/protect moves | 小众场景（**下次整合候选**） |
| `a1de93b6` | 导航时的文件夹锁与列表管理改进 | 已随依赖被动包含与否待下次核对（**下次整合候选**） |
| `79303202` + `912d6683` | DOCX small caps 渲染 + 诊断追踪 | 本地 DOCX 查看器已深度改造，需先核对可叠加性（**下次整合候选**） |
| `e11e0a69` | 版本号 0.2.13 | 版本号由本地自行管理 |

### 本地侧配套修复

- `folder_groups.rs` 测试的临时目录改为**每个测试独立**（原来共用 `{pid}` 目录，
  并行测试互相污染导致 `groups_round_trip` 假失败——这是本地测试自身缺陷，
  与 upstream 代码无关）。

## 下次整合操作指引

1. `git fetch upstream`
2. `git log 4e18ec13..upstream/main --oneline` → 评估新提交
   （基准已推进到 `4e18ec13`；upstream 另有 `v0_2_15` 分支，若 main 落后可一并看）
3. 重估「❌ 跳过」表中标注"下次整合候选"的提交（upstream 可能有后续修正）。
   批次 2 的教训：**依赖关系会跨批次传导**——`0c2e981b` 之后的提交硬依赖
   批次 1 跳过的 `990906d6`（startup_trace）与 `723ca3c6`（文件操作缓存限额），
   所以评估新批次时先扫一遍新提交里是否引用「跳过表」中的模块/函数。
4. 仍然按本次方法：`integrate/upstream-batchN` 分支 → cherry-pick -x → 冲突时
   **保本地实现**（本地取代过 upstream 的区域：预览面板/编码链、收藏分组、
   停靠栏、页签管理、DOCX 查看器、主题调色板）→ 编译 + 全量测试 → 合回 main → 更新本文档
5. 排错技巧（批次 2 实战）：
   - 冲突文件若「本地相对基准零改动」→ 可直接取 theirs，脚本化处理；
   - 若上游提交改动了**本地根本没采用的文件**（例如上游 TS 预览的 `ts_preview.rs`），
     不能 `checkout --theirs`，要 `git rm` 掉，否则会带回一堆孤儿模块；
     ——批次 3 教训：`4950d743` 的 `scan_schedule.rs` 就这样被误删，且因
     **日常编译只编主程序包**潜伏了两周；整合收尾必须 `cargo check --workspace`
     （所有 crate 都要编到），不能只跑主程序测试。
6. 服务安装的两个**安全模型约束**（批次 2 服务的身份/路径校验，便携分发必读）：
   - **兄弟目录校验**：服务只信任与自己**同目录**的 `mtt-file-manager.exe`。
     服务装进 `%ProgramFiles%\MTT File Manager\`（注意带空格）后，其它目录的
     主程序一律 `Authorization failed`。本地已提供开发模式：主程序/服务都在
     `target\release` 时，安装自动切换为原地注册（上游逃生口
     `MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL=1`），见
     `Install-mtt-search-service.ps1 -AllowUnsafeDevInstall` 与
     `search_service_install.rs`；
   - **数据目录 ACL 加固**：`install` 会清空 `C:\ProgramData\MTT-File-Manager\`
     并把该目录 ACL 强化为 SYSTEM+Administrators（普通进程连列目录都被拒绝），
     索引只由 LocalSystem 服务经 IPC 访问；索引数据的自定义路径
     （`MTT_SEARCH_DATA_DIR`）尚未实现，C 盘紧张时需注意。
   - **进度通知的 generation 依赖**：初始索引 toast 原本只在"安装器写入的
     `InstallGeneration`"存在时启用；便携机器没有该注册表值，进度 toast 会被
     整体抑制。本地已改为便携机器固定启用（哨兵 `portable`），完成标记不再
     抑制便携重装时的提示（`init_preferences.rs`）。
   - **2026-12-06 更正**：以上 Program Files 双模式与 `MTT_SEARCH_DATA_DIR`
     方案已由 bfd57597 取代——便携原地注册、数据目录跟随服务 exe；
     `-AllowUnsafeDevInstall` 参数已删除。
- 2026-12-06：搜索服务一期（协议契约 + 主程序接入层）已重构，分组、行为修复与上游合并指引见 [搜索服务重构记录.md](搜索服务重构记录.md)；服务 crate 内部去重留二期。
- 2026-12-06：预览面板已重构拆分（771b1234），合并上游时的老文件→新模块映射见 [预览重构记录.md](预览重构记录.md)。

