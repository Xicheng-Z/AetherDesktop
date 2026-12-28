# Windows 11 x64 复现说明

**请只用以下脚本测试 0.1.9，直接运行普通版或便携版会自动管理桌面上的现有窗口。** 测试脚本启用 --probe-only、AETHER_PROBE_ONLY 和 probe-only.flag，三者任意一个都只会缩小 Aether 可以操作的范围。隔离模式仅接受本次目录内已知名称并带有 .trace 和 .guard 的样例程序，枚举、操作和启动时都检查。

所有交互测试在可控的 Windows 会话中进行，保持桌面空闲并先正常退出其他 Aether 实例。不要在录入密码、聊天、游戏或其他前台工作时跑快捷键基准。脚本只接受新的测试目录。隔离模式仍可能显示全屏的 Aether 背景和覆盖任务栏。测试程序、诊断日志和浏览器调试参数都不随便携包分发。运行前请停止手动操作测试副本，以免改变焦点或提前退出。

## 构建与检查

需要 Node.js 24 或更新版本、npm、Rust stable MSVC、Windows SDK、Visual Studio C++ x64 工具和 WebView2 Runtime。实机验收脚本使用 Python 3.13 x64、psutil 7、Pillow 及 Windows 自带的 .NET Framework C# 编译器。Node 使用内置的 WebSocket 与 fetch。运行环境请先安装所需依赖。

```powershell
npm.cmd ci
npm.cmd run desktop
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --release --locked -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --release --locked
cargo test --manifest-path src-tauri/Cargo.toml --release --locked probe::desktop -- --ignored --nocapture
```

最后一项只读当前显示器、普通顶级窗口和本地程序入口，并验证应用图标提取。不会打印私人窗口标题。在 Windows x64 上构建可丢弃的 WinForms 测试窗。

```powershell
$run = Join-Path $env:TEMP ("Aether-QA-" + [guid]::NewGuid())
New-Item -ItemType Directory $run | Out-Null
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'src-tauri\target' }
$exe = (Resolve-Path (Join-Path $target 'release\aether-desktop.exe')).Path
$probe = Join-Path $run 'LayoutProbe.exe'
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$probe" tests\LayoutProbe.cs
```

## 0.1.9 本机索引缓存

在新的隔离目录用 file-cache 替代 files 运行，验证关闭时发生的新增、删除、改名，二次启动时的缓存读取、运行中变更与禁用清理。隔离测试的索引只写入测试副本 data。cache_bench.py 接受 release 模式的 Rust 测试程序、全新结果目录和排除目录，显式启用本机固定盘文件名索引。仅在允许该范围时执行。程序在私有临时目录中创建索引，使用两个独立进程验证后清理，日志仅记录汇总。

## 0.1.8 全盘测速

隔离用例 files 只读写本次副本内的 SearchFixtures，即使界面全盘开关打开也不会扩展范围。性能测试单独运行，在新的空路径设置 AETHER_BENCH_ROOT，执行 py tests/file_bench.py 创建 1000 个目录和 40000 个模拟文件，再运行 cargo test --manifest-path src-tauri/Cargo.toml --locked --release scan_bench -- --ignored --nocapture。fixed_drive_bench 为另行授权的本地只读全盘计数测试，使用 AETHER_COUNT_DRIVES=1 及 AETHER_QA_EXCLUDE 指定排除的目录，输出不含文件名。测试机的项数应超过 20 万。

## 0.1.7 文件搜索

运行 `node tests/release.mjs $exe $probe (Join-Path $run 'files') files`。测试仅访问副本的 data/SearchFixtures，创建同名文件和多级目录，核验中文、拼音、缩写、扩展名、后台变更、过期结果、设置开关与刷新。隔离模式禁止启动真实文件关联应用。Rust 测试 check_default_folders 仅统计本机已知文件夹数量与可用数，不列出文件。

## 0.1.6 自动跟随

auto-sync 使用下方 auto-quality 相同的独立引擎条件。测试将示例配置与冲突的本地偏好写入新测试目录，只操作内置场景的专用独立窗口。通过自有边带像素中值检查初次跟随和变更重载。installed_selection 是单独的只读探测，只输出匹配数和字段数。

## 0.1.5 壁纸参数

下方 auto-quality 已加上独立渲染项目参数测试。在只包含内置粒子项目的独立目录中，验证样式切换、数值滑块、颜色、暂停重播、越界拦截、单项和全部重置。tune_readback.py 只对 Aether 自有边带统计颜色中值。selected_counts 为可选的只读测试，仅打印当前项目字段的分类计数。

## 0.1.4 壁纸检查

在已有 Wallpaper Engine 正常运行并允许独立渲染时，设置 AETHER_TEST_WPE 为本机引擎安装目录，运行 auto-quality。用例仅在全新的隔离目录内写入内置粒子场景的旧版选择，确认缩略图被阻止、原项目确认流程、专用窗口和 DWM 裁切尺寸，并按名称释放。另有可选的 legacy_selection_readonly 仅检查普通版现有预览到原项目的映射，不运行项目，不输出私人标题。

## 0.1.3 定向检查

使用独立的新目录分别运行 auto-reentry 和 auto-strip。前者需要在 AETHER_TEST_FFMPEG 指定本地 FFmpeg，验证正常退出残留一条窗口记录、重启、原窗口重新出现和返回桌面。后者不启用测试程序，只检查空桌面和顶栏。设置 AETHER_MENU_SAMPLE 为一个新的空目录，再运行 Rust 测试即可导出顶栏原始透明图层。若其他窗口挡住了取景区域，测试不保存该区域的桌面内容。

## 独立引擎测试

只有在允许使用正在运行的 Wallpaper Engine 新建和撤下专用渲染窗时才运行这个用例。完成上面的编译步骤后执行以下命令。

~~~powershell
node tests/release.mjs $exe $probe (Join-Path $run 'auto-engine') auto-engine
~~~

此用例设置 `AETHER_ENGINE_TEST=builtin-scene`，隔离库只允许内置的 `shimmering_particles`。点击“引擎播放”并确认后，检查真实进程 PID 和创建时间、唯一命名的独立窗口及 DWM 图层。在自己的可见画布上稀疏取样。画布受遮挡时，仅可改在同一复制件的背景边带上采样。只保留像素差统计，不保存引擎壁纸画面。测试包括暂停、恢复、飞入飞出、恢复默认和正常退出。

## 使用当前发行二进制回归

```powershell
# auto-media 使用本机 FFmpeg 生成无声、无个人信息的测试媒体
$env:AETHER_TEST_FFMPEG = (Get-Command ffmpeg.exe).Source
foreach ($suite in 'auto-many','auto-resize','auto-media','auto-empty','auto-desktop','auto','auto-flight','auto-cycle','auto-rapid','auto-workspace','hover','hidden','lifecycle','stage','enroll','recovery','demo','compact','layout','ambiguous','launch','dock','prefs','gpu','conflict','stress') {
  node tests/release.mjs $exe $probe (Join-Path $run $suite) $suite
  if ($LASTEXITCODE) { throw "失败 $suite" }
}
```

每次将同一 EXE 复制到独立目录并建立便携标记。auto 开头的用例使用自动分组默认值，原有手动模式测试会先在隔离数据中关闭自动管理，再按原有流程操作。若 Dock、整屏演示或硬件加速用例未获得前台焦点，脚本只在确认该实例已注册默认切换键后用 Ctrl + Alt + D 唤起选择器。只为测试子进程传入 WebView2 回环调试参数，自动分配临时端口。只连接该目录新建浏览器配置中的两个常驻 Aether 页面以及按需打开的本地壁纸页。程序本身不包含测试专用控制接口。测试会启动自己的窗口，产生设置变更、临时热键注册、局部截图和日志。请勿将私有测试目录整个打包。

| 用例 | 核验方式 |
| --- | --- |
| auto-many | 七组九窗，最多五张，检查前台与 Dock 避让、滚轮轮换和还原 |
| auto-resize | 测试程序移动到左边、发送移动完成事件、手动扩宽、缩回与最大化，回读实际矩形 |
| auto-media | 需要包含 libx264 的 FFmpeg 与 Python 3.12 以上版本。生成 PNG、GIF、MP4、模拟引擎项目和坏文件。核对筛选、数据库、播放器时间、静音、暂停、前台画布像素、重启、节能与内置回退 |
| auto-empty、auto-desktop | 右键、双击、顶栏暂停与工作空间，核对底边命中的窗口、系统工作区、全屏避让与恢复 |
| auto | 启动时已有四窗，自动成三组，无需手选。追加第五窗、关闭、禁用飞行、调整工作区、停用后四窗还原 |
| auto-flight | 拍摄真实过渡前、中、后画面，仅允许来自测试目录的 Aether 背景与独立测试窗。截图耗时会影响帧节奏，与无截图压力测试分开 |
| auto-cycle、auto-rapid | 自动模式下连续切换 40 次，以及短间隔打断、过渡层回收、主面板挂起后 Dock 唤回 |
| auto-workspace | 普通工作空间确认恢复时先退出自动管理，避免两者争抢同一窗口 |
| hover、hidden | 核对原生卡片悬停前、中、后的几何和图标放大比例，验证临时隐藏窗口的重试与单文档替代保护 |
| lifecycle、stage | 从 Dock 切组、关闭组成员、替代进程保护、主动切换、合并、拆分、整体还原与关闭侧栏 |
| enroll、recovery | 追加窗口并完全退出。另一次只中断测试进程，重启检查暂停、用户确认和恢复 |
| demo | 以测试窗遮住背景，仅短暂调整测试窗自己的叠放顺序，在取景范围前景均属于本次测试时获取工作区截图。不会修改壁纸 |
| native、stress | 向已核实 PID、类名和分组的隔离侧栏卡片投递窗口鼠标消息，分别切换 14 和 40 次，逐次核对句柄和最小化状态 |
| compact、layout | 编辑、提交、撤销、最大与最小化、快捷键与空闲唤起。小尺寸使用 WebView 视口模拟 |
| ambiguous、launch | 重新打开并改名，验证候选去重、窗口增减。缺失项要明确确认，另测多窗、取消与超时 |
| dock | 固定、拖动、激活、最小化、启动、全屏避让、搜索结果、回车和历史 |
| prefs、gpu、conflict | 主题、模块与滑杆、硬件加速重启、真实占键与释放重绑 |

`readback.py` 从 SQLite 以只读模式读取状态，以 GetWindowRect、IsIconic、IsZoomed 和前台句柄核验窗口。日志仅记录测试程序的身份、几何和计数。遇到非测试路径立即失败。屏幕坐标单位为物理像素。部分最小化窗口的系统矩形会暂时在负坐标，需以状态位判断。

这些检查是真实 EXE 上的自动操作。WebView 通过其测试会话投递鼠标、按键或选择事件，原生侧栏点击走窗口消息。悬停测试临时将系统指针移到测试卡片内，未被用户移动时还原指针。没有接管用户工作窗口。主动分组前验证选中数与完整路径。此覆盖不能代表所有物理触控板、鼠标拖动或中文输入法的行为。

## 测试窗退出与手动复验

直接运行 `LayoutProbe.exe --pair` 可打开两个测试窗。F7 重置，F8 移到测试位置，F11 切换无边框全屏，Esc 关闭。关闭第一窗会带动第二窗关闭。在 EXE 旁创建同名后缀 `.trace` 可记录 Esc、WM_CLOSE、关闭来源与进程退出。加 `.guard` 后忽略 Esc，只有两标记都存在才启用同目录测试指令。各实例忽略启动前遗留指令。测试用的 `.slow`、`.pair` 分别控制延迟和双窗。测试窗仅改变自身位置和显示状态。演示时通过同一测试目录下的 Dock 识别图层顺序，测试背景短暂置于其下方，且不会向其他应用发送操作。

## 性能与交付物检查

```powershell
$env:AETHER_PROBE_EXE = $probe
py tests/perf_release.py $exe (Join-Path $run 'perf') 32 90
py tests/summarize.py (Join-Path $run 'perf') ([Environment]::ProcessorCount)
./scripts/pack.ps1 -Executable $exe -Destination $run
$zip = Join-Path $run 'Aether-Desktop-0.1.9-windows-x64-portable.zip'
py tests/artifacts.py $exe $zip (Join-Path $run 'package')
```

性能测试不启动调试端口，先打开 3 个独立样例应用。它们在 Aether 进程树以外，计入指标的只有 Aether 和 WebView2。进程以 `--background --diagnostics` 运行，主快捷键必须实际注册。测试先等待安静的桌面，再用 Alt + 空格唤起，核对前台归属后输入测试词和 Esc。鼠标悬停不点击。请确保至少三个应用槽位可见。发生焦点变化时停止本次输入，保留失败日志。空闲测试覆盖全进程树，按真实经过时间及逻辑处理器数计算 CPU。

交付物测试同时核对 ZIP 文件清单、EXE 哈希、便携路径、普通路径、冲突备用键、索引、搜索与正常退出。普通版仅为测试进程重定向 LOCALAPPDATA，避免覆盖用户数据。测试没有改写系统登录项、操作系统任务栏或重启 Explorer。
