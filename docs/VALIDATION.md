# 构建与验收

下列命令在仓库根目录执行。应用、归档和签名材料分开存放。构建目录为 `target/`，交付目录为 `dist/`，二者都不入库。工作区锁定 Rust 1.100.0、gpui-fast 0.1.24 和 gpui-fast-platform 0.1.24。首次构建需要 Cargo 依赖源，之后可用 `CARGO_NET_OFFLINE=true` 复测。

发行脚本统一从 `scripts/release-build.py` 调用 Cargo，按 [rustc 源码路径映射](https://doc.rust-lang.org/rustc/remap-source-paths.html) 将本机 Cargo 仓库路径写为 `/cargo`，避免保留构建账户的主目录。调用时兼容 [Cargo 指定的 Rust 编译参数顺序](https://doc.rust-lang.org/cargo/reference/config.html#buildrustflags)。苹果目标同时传递链接器的 `-reproducible` 选项。Android 保留 16 KiB 最大页对齐参数。签名校验还会检查发布的程序、扩展及 Android DEX 中是否含有本机构建目录、主目录和常见 Cargo 绝对路径。仅检查所列路径和编码，不保证任意第三方资源都不含调试信息。

独立源码副本应使用各自的构建目录。发行构建会检查 Cargo 为主应用及 iOS 扩展写出的 `.d` 文件，发现核心模块指向其他工作区时中止打包。此检查能发现缓存引用旧副本的情况，不证明二次构建逐字节相同。

运行 Mac 的三种 Metal 呈现测试时，可用 `python3 scripts/mac-present.py --prepare target/metal-probes` 在新的目录中预编译。在含 `--mac-present`、`--mac-visible` 或 `--mac-burst` 的命令后增加 `--mac-prepared target/metal-probes` 便会使用对应的测试程序。每次运行前比对源码与程序文件的 SHA-256。若源码、构建参数文件或程序发生变化，请在另一新目录构建。此选项仅缩短保持显示器可见的准备时间，计时起止点相同。

## 存储故障复测

```sh
cargo test --locked -p tap2v-core --lib write_faults
cargo test --locked -p tap2v-core --test history attachment
```

测试在临时目录中用 SQLite 的 [max_page_count](https://www.sqlite.org/limits.html#max_page_count) 限制数据库增长，触发 `SQLITE_FULL`。分别验证新增、保存草稿、多条同步接收失败时的记录、版本、索引和对端进度，放宽限制后再次提交。另在 Unix 独立子进程内设置单个文件的大小上限，检查附件写入中断后清理临时文件，父进程和实际数据库不受影响。进程在插入后、提交前退出时，数据库保留之前已提交的内容。未被引用的附件可由维护操作回收。这些测试不模拟硬件断电，也不要求填满磁盘。

## macOS

需要完整 Xcode、可用的 macOS SDK、Swift、Python 3 和 rustup。最低部署版本为 14.6。默认启用 gpui-fast 的运行时着色器编译。包内只含单一架构。

正在使用电脑时可以运行 `nice -n 12 scripts/verify.sh --background`。它默认限制编译并行度，在独立的 `target/reports/background.*` 目录记录结果。此模式使用临时历史库和专用剪贴板，检查面板保持隐藏并回读 Metal 离屏画面，跳过会抢占焦点的交互流程。没有打开桌面窗口的结果不能用于证明真实窗口可见或计算呈现延迟。需要完整交互回归时再执行下列常规命令。

```sh
rustup component add rustfmt clippy
scripts/verify.sh
scripts/package-macos.sh arm64
rustup target add x86_64-apple-darwin
scripts/package-macos.sh x86_64
codesign --verify --strict --deep dist/macos-arm64/Tap2V.app
dist/macos-arm64/Tap2V.app/Contents/MacOS/Tap2V --mac-smoke
dist/macos-arm64/Tap2V.app/Contents/MacOS/Tap2V --smoke-ui
dist/macos-arm64/Tap2V.app/Contents/MacOS/Tap2V --smoke-ui --background
```

需要保留桌面焦点时，可单独运行 `--mac-smoke` 和 `--smoke-ui --background`，或用 `python3 scripts/mac-frames.py --background` 回读演示数据的离屏纹理。后台启动在创建窗口时就关闭显示和焦点。原生检查要求初始化前面板不可见，初始化后和退出前仍然隐藏，且应用没有键盘焦点窗口。正常的 `--smoke-ui`、`--exercise-ui` 和可见窗口计时会显示面板。`scripts/verify.sh` 包含可见窗口检查。

后台 Metal 示例将隐藏测试窗口放在整数坐标，使用 818 × 542 逻辑点，按当前缩放比例核对纹理宽高。GPUI 内的测试悬停点移出绘制范围，系统鼠标位置保持不变。对比 PNG 时应使用相同的缩放比例。此设置只在 `metal-qa` 的后台截图测试中启用，普通窗口仍按用户偏好定位。

如需复测 gpui-fast 体积基线，运行 `python3 scripts/mac-baseline.py`。它使用与交付包相同的依赖锁文件和 Release 配置，单独构建含中英文文字的隐藏窗口样例，临时签名并校验，运行一次布局并统计包内文件。报告默认写到 `target/reports/minimal-mac.json`。这一项没有采集个人剪贴板，也不测量上屏时间。

未指定签名身份时使用本地临时签名。设置 `TAP2V_SIGN_IDENTITY` 后可使用钥匙串中的开发者身份。iCloud 需要同时提供与 `app.tap2v.mac` 和 `iCloud.app.tap2v` 匹配的 `TAP2V_PROFILE`。生成快捷指令的编译与元数据提取见 `scripts/compile-intents.sh`。归档未自动提交公证。

分应用辅助功能检查依据 macOS 27.3 SDK 中 `HIServices.framework/Headers/AXUIElement.h` 的 `AXIsProcessTrustedWithOptions` 选项。以旧 SDK 构建或在旧系统运行时使用进程级授权。仅在用户点击权限项时发起授权请求。目标失效、切换或未获授权时取消发键，保留剪贴板。测试中的授权范围、模拟拒绝及中英文权限页使用合成目标，不请求系统授权。实际跨应用 [CGEvent 投递](https://developer.apple.com/documentation/coregraphics/cgevent/posttopid(_:))、用户批准和动态撤回须在可操作的桌面单独验证。

`scripts/verify.sh` 检查 Rust 格式，运行工作区所有目标的 Clippy、测试和自有生产代码行数检查。它还会调用 `python3 scripts/test-timings.py` 在临时目录构造边界值和损坏样本，验证毫秒舍入、原始数据、计时分段、双向传输的下标关联及超时明细。另检查功能清单中用例缺失、重复构建跳过和失败的处理。测试数据不会计入性能报告。macOS 还会用临时库运行专用 NSPasteboard 冒烟和 GPUI 操作回归。回归会同时打开主面板和独立置顶窗，确认后台操作仍绑定主面板，随后在该窗口的 `NSTextInputClient` 上检查候选框坐标、拼音组合、含表情的 UTF-16 选区、提交及越界读取。`scripts/mac-input.m` 只在 QA 构建中链接。该检查不发送系统按键，也不替代真实输入法候选窗测试。`scripts/mac-consumer.m` 在 QA 构建内使用同一份 macOS 适配代码，读取专用剪贴板并在新建的 NSTextView 内替换选区，核对文字和实际字体属性。两份测试文件的名称、顺序、URL 及读取到的字节也由 AppKit 独立检查。同一组验证分别在主进程和独立编译的 AppKit 接收进程中执行。后一项只接受以 `app.tap2v.qa.` 开头的专用板，进程没有应用沙盒。测试没有向外部程序发送系统按键，不代表真实目标的激活和文件授权。默认报告在 `target/reports/`，可通过 `TAP2V_REPORTS` 改变位置。

## Windows x64

此仓库包含从 macOS 交叉打包的脚本。需要 LLVM MinGW、Windows SDK 的 fxc、Wine、OpenSSL、osslsigncode 及 zip。设置 `TAP2V_LLVM_MINGW`、`TAP2V_FXC` 和 `TAP2V_WINE` 指向本机工具。也可将匹配该 GPUI 版本的 DXBC 文件放到 `GPUI_SHADERS_DIR`，跳过 Wine 编译着色器。

```sh
rustup target add x86_64-pc-windows-gnullvm
scripts/package-windows.sh
```

脚本剥离符号、签名、检查签名和 DLL 导入，输出 `dist/windows-x86_64/Tap2V/Tap2V.exe` 和 `Tap2V-x86_64.zip`。缺少外部证书时，仅在 `target/` 中生成本地测试证书并在验证命令中指定它。不会导入系统信任库。正式签名使用 `TAP2V_WIN_PFX` 和 `TAP2V_WIN_PASSWORD_FILE`，可用 `OSSLSIGNCODE` 指定工具路径。Windows 实机需单独验证系统托盘、D3D11、输入法、自动粘贴和快捷键冲突。

### Wine 兼容性验证

Windows 原生系统仍需单独验收。Wine 中的 UI 验证使用 `scripts/wine-qa.py` 生成的隔离副本。测试副本将 gpui-fast-windows 的 Direct Manipulation 初始化改为可选，在缺失该组件时跳过对应的手势回调。另在测试目录提供单个 `u_strlen` 函数及 DXVK 的 D3D11 库，关闭 DirectComposition。脚本不会写入 Cargo 注册表源码或分发目录。Windows 的同步基准和 Win32 单元测试都使用锁文件原始依赖。测试环境需要可显示中文的系统字体。本次使用测试虚拟设备中的 Noto Sans CJK，仅在隔离的 Wine 前缀中注册，不随应用分发。

```sh
# 指定 Wine 可执行文件、测试用前缀、DXVK x64 库所在目录和已编译着色器目录
export TAP2V_DXVK_X64 GPUI_SHADERS_DIR WINEPREFIX
scripts/package-windows.sh --wine-qa
export GPUI_DISABLE_DIRECT_COMPOSITION=true
export WINEDLLOVERRIDES="d3d11,d3d10core=n,b;mscoree,mshtml,winedbg="
export COMPAT_EXE="$PWD/target/wine-smoke/qa-release.exe"
mkdir -p target/reports
TAP2V_WINE="$WINE" scripts/package-windows.sh --wine-tests >target/reports/windows-tests.log 2>&1
"$WINE" "$COMPAT_EXE" --exercise-ui >target/reports/wine-exercise.log 2>&1
python3 scripts/benchmark.py --only ui --ui both --wine "$WINE" --wine-qa "$COMPAT_EXE"

# 另编译独立的 D3D11 回读探针
TAP2V_WINE_FRAMES=1 scripts/package-windows.sh --wine-qa
mkdir -p target/reports
scripts/mac-frames.py --wine "$WINE" --reports target/reports >target/reports/wine-frames.log 2>&1
python3 scripts/benchmark.py --only ui --ui d3d --wine "$WINE" --wine-qa target/wine-smoke/qa-frames.exe
```

`--wine-tests` 单独为测试进程关闭桌面驱动，使用 Cargo 给出的 Windows 测试程序逐项检查应用、核心库、同步库、扩展库、历史及通道。扩展库可能没有该平台的测试用例，仅确认能完成编译和启动。其余目标必须有通过的测试。全部进程退出后输出完成标记和用例总数，汇总时核对总数是否一致。后续的 `--exercise-ui`、窗口计时和 D3D11 回读会打开 Wine 窗口，需要空闲桌面。

Metal 与 D3D11 回读使用各自演示窗口的纹理，不截取系统桌面。检查 PNG 尺寸、重复帧和强调色，并逐个检查正常列表与英文列表前五条、网格前六格是否有实际内容。需结合截图核对中文字体、遮挡和可读性。离屏回读计时含 GPU 等待与拷回内存，不代表显示器首帧。

Windows 收到文本变化、面板唤起和采集成功事件后，使用 [InvalidateRect](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-invalidaterect) 为本进程的可见主窗口请求一次正常重绘。隐藏、最小化或没有有效句柄时跳过。多次请求可由系统合并，仍由 GPUI 绘制。

## iOS arm64

部署目标为 iOS 17.6。需要 Xcode 的 iPhoneOS SDK 或 iPhoneSimulator SDK。模拟器测试应指定专门创建的测试设备 UUID，避免使用已有私人数据的设备。

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
python3 scripts/package-ios.py simulator
python3 scripts/package-ios.py device
xcrun simctl install "$UDID" dist/ios-simulator-arm64/Tap2V.app
xcrun simctl launch "$UDID" app.tap2v --demo
mkdir -p target/reports
scripts/ios-smoke.py --simulator "$UDID" --reports target/reports >target/reports/ios-tests.log 2>&1
scripts/ios-smoke.py --simulator "$UDID" --reports target/reports --link >target/reports/ios-link.log 2>&1
scripts/ios-smoke.py --simulator "$UDID" --reports target/reports --keyboard >target/reports/ios-keyboard.log 2>&1
scripts/ios-smoke.py --simulator "$UDID" --reports target/reports --pinyin >target/reports/ios-pinyin.log 2>&1
TAP2V_IOS_QA=1 python3 scripts/package-ios.py simulator
scripts/ios-smoke.py --simulator "$UDID" --reports target/reports --native >target/reports/ios-native.log 2>&1
```

iOS 自动验证需要 XcodeGen 和已启动的独立 iPhone 17 模拟器，名称以 `Tap2V-QA-` 开头。脚本安装模拟器 Release 包并逐份校验二进制，在该设备的 App Group 中检查历史，用独立测试宿主、系统分享面板和软件键盘验证存储。测试附件保存在运行目录下的 `frames/`，不导入本机 PasteNow 数据。示例设备可用 `xcrun simctl create Tap2V-QA-1 com.apple.CoreSimulator.SimDeviceType.iPhone-17` 创建，再用 `xcrun simctl bootstatus "$UDID" -b` 启动。新建或刚重置的 iOS 27.3 模拟器首次迁移数据后，建议在运行 `--link` 前重启该模拟器，打开「设置」后切换一次深色再切回浅色。若 `simctl ui` 报告的外观与「设置」界面的实际颜色不同，应检查模拟器并重新跑外观用例。

第一条测试命令在共享容器中核对软键盘输入、离开未保存草稿再继续编辑、草稿内查找替换、分享取消、中文文本、网址、PNG 的实际像素尺寸、PDF 文件头和末尾标记、HTML 与 RTF 的原始字节以及机密内容的拦截。第二条命令在应用运行时切换系统外观，用截图像素检查时钟对比度与搜索栏底色，再使用这批测试数据里的真实条目标识核对两次深链接后的高亮位置。第三条命令会在专用模拟器的系统设置中添加 Tap2V 键盘，检查选择页已关闭后再核对已安装列表，并终止主应用，让另一应用验证刷新、插入、退格和中英文组合。第四条命令在专用模拟器添加简体中文全键盘拼音，逐键输入 `nihao`，在候选栏点选「你好」后保存。脚本确认新增记录只有上屏文本。该步骤依赖系统键盘、系统词库和模拟器布局，会留下键盘设置与测试数据。请按以上顺序在独立设备中执行。主应用、分享扩展和键盘扩展均校验安装前后的二进制摘要。键盘使用 [Apple 的只读共享容器能力](https://developer.apple.com/documentation/uikit/configuring-open-access-for-a-custom-keyboard)，不请求完全访问。最后的 `--native` 会换装 QA 构建，在专用剪贴板写入两项内容，检查富文本、变更序号、多文件路径的顺序、第二项携带机密标记时整批拦截和返回前台后共享库刷新。测试完毕可删除专用模拟器。真实设备仍需验证沙盒、进程间文件锁与隐私授权。

主应用与 `Share.appex`、`Keyboard.appex` 分别签名。默认构建 `dist/ios-device-arm64/Tap2V-unprovisioned.ipa`，仅用于检查链接、资源和包体。真机打包需同时提供 `TAP2V_IOS_IDENTITY` 和 `TAP2V_IOS_PROFILES`。后者为含 `Tap2V.mobileprovision`、`Share.mobileprovision`、`Keyboard.mobileprovision` 的目录。三份描述文件必须匹配各自 Bundle ID、同一团队及同一 App Group。默认主应用名为 `app.tap2v`，共享组为 `group.app.tap2v.shared`。可分别用 `TAP2V_IOS_BUNDLE` 和 `TAP2V_GROUP` 配置。主应用还需与 macOS 共享 iCloud Documents 容器。

iOS 真机打包先检查每份描述文件的有效期、标识、团队和共享组。Apple 的[描述文件说明](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles)区分了获准的权限和程序实际声明的权限。[FileManager](https://developer.apple.com/documentation/foundation/filemanager/url%28forubiquitycontaineridentifier%3A%29) 使用默认参数时会选择授权数组的首个容器。Tap2V 只为主应用签入获准的 `iCloud.app.tap2v` 和 `CloudDocuments`，不会写入其他容器、通配符或 CloudKit 权限。描述文件未明确允许该容器与文档服务时保留本地功能并提示云同步不可用。分享和键盘扩展仅申请所选 App Group，不申请 iCloud。归档检查还会读取各程序实际签入的共享组和云权限。

还可在全新的专用 iPhone SE 第三代、iPhone 17 和 11 英寸 iPad Pro M5 模拟器上运行下列布局检查。安装的是模拟器发行程序，测试会将该虚拟设备切到浅色模式，在独立的演示库中打开中文列表和英文深色网格。需要本地 FFmpeg 读取截图颜色，同时检查两种布局和演示内容没有进入 App Group。使用同一模拟器进行上面的写入验证后应换一个全新的模拟器。

```sh
scripts/ios-smoke.py --layout --simulator "$UDID" --reports target/reports
```

第三代 iPhone SE 还在 750 × 1334 的竖屏截图中核对两处边界。英文网格模式下，末个内置分类 Colors 须完整可见。首张卡片正文的第四行与来源信息之间须保留空白，避免第五行露出半截。两个判断同时要求对应文字区域存在。用例基于演示数据、默认字号和固定方向。若有意调整该布局，需要对照新的截图检查取样范围。

重启检查会重新启动测试应用，用 `lsof` 按进程号确认同一个共享数据库已打开，再用只读连接核对保存前后的文字。界面检查使用 XCTest 保留的附件，不需要对主机桌面截屏。键盘扩展测试先编译、安装和核对独立输入框应用，再打开模拟器的键盘设置。若模拟器报 `IXErrorDomain`，先查看安装步骤和 `keyboard_host_installed_before_settings`，确认容器及文件内容后再排查插入、刷新、退格。

## Android arm64-v8a

使用 JDK 21、Android SDK 和 NDK。默认读取 `ANDROID_HOME` 或 `~/Library/Android/sdk`，配置见 `scripts/package-android.sh` 的 `ANDROID_PLATFORM`、`ANDROID_BUILD_TOOLS`、`ANDROID_NDK_HOME`、`ANDROID_NDK_HOST`。当前默认平台目录为 `android-37.0`，Build Tools 36.0.0，NDK 29.0.14206865，最低 API 29，目标 API 36。平台适配代码在 `crates/tap2v/src/backend/`，主界面仍由 GPUI 的元素、场景、文本布局和事件系统驱动。

```sh
rustup target add aarch64-linux-android
scripts/package-android.sh
TAP2V_ANDROID_QA=1 scripts/package-android.sh
scripts/android-smoke.py --emulator "$SERIAL"
scripts/android-smoke.py --release --emulator "$SERIAL"
```

签名检查会对 APK 执行 `zipalign -c -P 16`，并直接解析 ARM64 ELF 装载段的对齐值、文件范围、偏移和虚拟地址，覆盖 [Android 16 KiB 内存页](https://developer.android.com/guide/practices/page-sizes)所需的两层文件检查。黑盒测试另用 `getconf PAGE_SIZE` 检查实际内核。可在两条安装命令后增加 `--page-size 16384` 或 `--page-size 4096`，页大小不符会在安装前中止。模拟器的结果不覆盖实体设备。

正式配置输出 `dist/android-arm64-v8a/Tap2V.apk`，采用应用窗口防截屏标记，默认本地测试密钥位于 `target/android-local.jks`。对外分发应提供 `TAP2V_ANDROID_KEYSTORE` 与 `TAP2V_KEY_PASS`。脚本校验签名和 16 KiB 对齐。单独的 QA 构建在 `dist/android-qa-arm64-v8a/`，允许调试、截图和读取专用测试结果，不应分发。

Android 黑盒脚本仅接受名为 `Tap2VPhone`、竖屏 800×1600、320 dpi 的专用 AVD。它会安装 QA 包，在同一进程内切换系统外观并检查状态栏和面板。以系统时钟区域的相对亮度计算前景与背景对比度，采用 [WCAG 普通文字对比度](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) 的 4.5∶1 作为该项测试门槛。通过 `cmd uimode night` 记录夜间模式，支持开、关、自动、按时段和就寝时间模式。测试后恢复并核对原值，遇到未知模式则在切换前中止。脚本还会临时切换输入法，添加测试条目和一张测试图，并在结束时恢复输入法、清理测试图。不要在日常使用的设备上运行。加 `--release` 会换装分发配置，验证安装包哈希、调试权限、窗口保护和冷启动后的进程状态。

## 移动端共享库

在已启动的专用设备上分别执行。iOS 模拟器的名称须以 `Tap2V-QA-` 开头，Android 使用 `Tap2VPhone` ARM64 模拟器。命令不打开界面，不访问用户剪贴板或应用历史。

```sh
mkdir -p target/reports
scripts/mobile-tests.py --simulator "$UDID" >target/reports/ios-shared.log 2>&1
scripts/mobile-tests.py --emulator "$SERIAL" >target/reports/android-shared.log 2>&1
```

脚本根据 Cargo 的输出分别启动历史、同步通道和三个库的原生测试程序。Android 先在独立临时目录中核对每份二进制的 SHA-256，结束后清理该目录。测试在临时数据库中模拟附件写入中断、进程意外退出、并发初始化、错误恢复密钥、离线重连和删除。云目录只使用临时文件，不接入 iCloud。扩展库在没有测试用例的平台只检查启动。汇总时要求每个程序顺利退出且用例数吻合，缺失任一程序或完成标记会使复核失败。

可单独复测校验文件的并发初始化和同一修改时间下的同步。第二个用例连续替换同一个文件，将每个版本的修改时间设为同一固定值，核对等长编辑、重复读取和删除。两个测试均不使用真实账户。

```sh
cargo test --locked -p tap2v-sync --lib competing_initializer
cargo test --locked -p tap2v-sync --test channels cloud_replacements
```

## 四端数据互通

`scripts/interop.py` 在四个互不共享的临时目录运行生产同步库。每个节点生成独立身份，连接时重新认证，使用完后删除临时库。脚本默认在本机启动四个节点，可先检查测试流程。加入以下三个参数，Mac 宿主进程会先后与 iOS 模拟器、Android 模拟器和 Wine 中的 Windows x64 进程互相发送。Windows 进程使用未修改的同步依赖。所有节点均使用合成数据，不访问系统剪贴板。

```sh
mkdir -p target/reports
scripts/interop.py >target/reports/interop-local.log 2>&1
scripts/interop.py --simulator "$UDID" --emulator "$SERIAL" --wine "$WINE" >target/reports/interop.log 2>&1
```

每个进程先核对重复采集、第二项敏感标记，以及混合二进制、UTF‑16 和列表名中的合成恢复密钥，检查被拦截的条目没有留下需要发送的记录。再逐字节核对 HTML、RTF、含表情的中文文本、多个文件路径及带大附件的 PNG。四端断线修改同一条目的标题，另在两台设备上分别删除一个列表成员并修复引用，以及重新复制另一个条目。重新打开临时库后按不同顺序连接，比较所有版本记录、普通列表顺序和智能列表结果。清除对端游标并重放，检查删除不会复活，双方无重复回传。让 Mac 节点停止参与，在 iOS 与 Android、Windows 与 Android、iOS 与 Windows 之间依次直连。每对的两端分别修改一次，逐次确认对端保存，重开数据库并验证游标和版本。最后 Mac 重新连接，确认六条连接上的数据都已收敛。测试走回环与模拟器 NAT，未测真实 Wi-Fi、移动系统后台限制或 iCloud。

### 两台电脑实测保存回执

`performance` 示例支持在两台可控测试机上使用应用的加密通道和存储逻辑。以下示例用于两台经授权、能直连的电脑。两端各准备一次同版本构建，示例只使用临时数据库和合成文字，不读取应用历史、系统剪贴板或已有的配对关系。

```sh
python3 scripts/release-build.py --locked --release --features qa -p tap2v-sync --example performance
```

两端分别指定自己局域网接口的私有 IPv4 地址。示例中的地址要换成两台设备的实际地址。主机只在指定接口分配一次性端口，客机只连接输入的主机地址。Windows 原生构建在文件名后加 `.exe`，把 `python3` 换成已安装的 Python 命令。请将标准输出重定向至新的 UTF-8 文件。

```sh
# 在主机执行
target/release/examples/performance host 10000 --lan=192.168.1.30 --reopen > host-10000.json
# 在客机执行
target/release/examples/performance guest 10000 --lan=192.168.1.31 --reopen > guest-10000.json
```

两台电脑都输出一次性测试配对码后，通过可信渠道互相核对。先在主机输入客机的码并回车，然后在客机输入主机的码并回车。只在本次专用测试进程之间配对，不要把该码导入普通应用。两端必须使用相同的历史规模和重开选项。两端分别发出 1,000 条不同的 1 KiB 文本，发送端在同一台设备上计时，主机和客机无需对时。握手和测试配置核对发生在计时前。收到加密保存回执和完成本地游标更新分别计时，双向测试完成后两端都重开数据库，核对内容和顺序，再交换读数。两个输出文件都含双向结果，不记录地址或配对码。连接失败或中途退出时，丢弃未完成的输出，换新文件名重跑。

把两条命令的规模和输出文件名同时改成 `100000` 并重复一次。两次结果在主机或客机一侧即可离线复算。使用新的输出目录，已有目录不会被覆盖。

```sh
python3 scripts/lan-report.py host-10000.json host-100000.json --out target/reports/lan-reopen
```

`summary.json` 统计回执样本数和两个时点各自的超时数量，`timings.json` 给出两方向四档分位统计，`over-budget.json` 保留所有超时项的两种读数。两端都省略 `--reopen` 可另测刚写入历史后的表现。返回码 0 表示该批读数符合预算，1 表示至少一项超时，2 表示不能完整复核。不能混合两种数据库状态、相同规模或不同路由。两端都传 `--lan=127.0.0.1` 可在同机验证整个流程，报告标为 `loopback`。私网地址仅表明使用了对应接口，不证明一定经过实体 Wi-Fi 或两台物理设备。此脚本不启动生产应用的常驻同步服务。

### 同步测量中断

每次运行 `scripts/benchmark.py` 都输出到新目录。双向同步在每档历史完成后核对两个进程返回的方向、规模、回执类型和各 1,000 个样本，随后以同目录临时文件原子替换该组数据。若在十万条的测量或写文件期间中断，已保存的一万条结果仍可查阅。汇总和失败记录也逐文件替换。中断可能发生在不同文件更新之间，应以原始数组核对，不能把不完整的文件集合当作通过。

补测时可用 `--only paired` 搭配 `--peer-history live` 或 `--peer-history reopen`，通过 `--transport exchange` 或 `--transport service` 限定连接方式。保留旧目录，重新测量缺失组合的两档规模，避免重复统计。若主机正用于其他工作，双进程同步可以在无界面的情况下运行，桌面 UI 和真实呈现测试应另选空闲时段。

## 测量方法与边界

```sh
python3 scripts/source-share.py --output target/reports/source-share.json
cargo run --locked --release -p tap2v-core --example policy_cost >target/reports/policy-cost.json
python3 scripts/benchmark.py --ui window
python3 scripts/benchmark.py --only ui --ui metal
python3 scripts/benchmark.py --only ui --ui metal --appkit-peer
python3 scripts/benchmark.py --only ui --ui window --mac-present
python3 scripts/benchmark.py --only ui --ui window --mac-visible
python3 scripts/benchmark.py --only ui --ui window --mac-burst
python3 scripts/benchmark.py --only receive
python3 scripts/benchmark.py --ui scene --emulator "$SERIAL"
python3 scripts/benchmark.py --only paired --remote-only --simulator "$UDID"
python3 scripts/benchmark.py --only paired --remote-only --wine-peer "$WINE"
python3 scripts/benchmark.py --only paired --guest-links --simulator "$UDID" --emulator "$SERIAL" --wine-peer "$WINE"
python3 scripts/mobile-benchmark.py --emulator "$SERIAL"
python3 scripts/mobile-benchmark.py --emulator "$SERIAL" --cadence settled
TAP2V_IOS_QA=1 python3 scripts/package-ios.py simulator
python3 scripts/mobile-benchmark.py --simulator "$UDID"
python3 scripts/mobile-benchmark.py --simulator "$UDID" --cadence focused
```

- 每个打包脚本写入 `size.json`。按已签名完整应用内常规文件的逻辑字节数求和，含扩展和资源。Android 按 ZIP 条目解压字节加签名、目录等额外开销。10,000,000 字节门槛不使用压缩下载体积，也不包含用户历史、系统框架及系统运行时生成的缓存。换用分发签名后需重测。
- 生产代码比例仅统计 `crates/` 和 `packaging/` 中自行编写的 Rust、Swift、Objective-C 和 Java 等运行时代码。排除空行、注释、依赖、测试、基准、构建脚本和生成器。按文件列出行数，低于 60% 返回非零状态。
- 使用 10,000 和 100,000 条混合历史，每个操作 1,000 次。基准共用 `crates/core/tests/fixtures/mixed.rs`，每十项含五条中英文文本、一条链接、一条颜色、一条文件路径、一条带 HTML 和 RTF 的富文本，以及一张 16 × 16 PNG。PNG 来自 Tap2V 自己的图标，用附加类型区分记录。桌面面板保留九条演示数据，其余位置用同一数据集填充。计时的新增内容为 1 KiB 文本，没有把大附件传输算在该样本内。脚本复核原始样本、按最近秩计算 P50、P95、P99 和最大值，并统计未四舍五入前超过 30 ms 的次数。任意一项缺少样本、运行失败或有超时即返回非零。每轮新建报告目录，保留 `summary.json`、`timings.json`、`failures.json` 和原始数组。
- `--only core` 覆盖索引搜索、写库、读取和准备粘贴、加密回环与热文件缓存下重开最近记录。后者从打开数据库到读取首屏和列表，不包含冷启动、进程加载及首帧。
- `--only receive` 为独立的接收端压力测试。每种规模在重新打开的数据库中连续追加 12,000 条 1 KiB 消息，按原顺序每千条汇总。间隔 540 微秒放在单次计时外，模拟已经连通的对端不断送达新内容。包含隐私检查、写库、同事务更新对端游标及提交，结束时重新打开并逐条检查正文及游标。此项不含网络和回执。SQLite 的 [PASSIVE 回写](https://www.sqlite.org/c3ref/wal_checkpoint_v2.html)在后台运行，前台写入仍保留自动回写上限。
- macOS 的后台被动检查点在短尾写入时立即追赶，若一次回写中又新增至少 8 条记录，就让持续写入的队列回到普通唤醒节奏。保留 SQLite 自动检查点的页数限制、原有同步级别与系统的日志回收策略。此调整只影响后台是否立即重试，被接收的消息仍在写入完成后才确认。
- Android 在成批写入后的回写结束时，再等待 256 毫秒。只有计数和数据库版本不变时才尝试一次额外的被动检查点。确认所有页已回写后，以零等待的写事务将 [SQLite 应用标识](https://www.sqlite.org/pragma.html#pragma_application_id) 按原值写回，尽量把 [WAL 新日志头的同步](https://www.sqlite.org/pragma.html#pragma_synchronous) 放在空闲期。若前台或其他进程正在写入，会跳过准备。该优化不更改同步级别，会增加少量后台写入。需要另测不同存储设备的耗电和持续负载。
- `--only ui --ui window` 要求未锁屏且无窗口遮挡。macOS 面板在测试中隐藏，再走进程内 Carbon 事件和正常窗口路径。复制使用独立剪贴板，粘贴构造系统事件后丢弃，不向其他程序发送。窗口测试观察 GPUI 绘制提交。锁屏时该项不能验收。macOS 主面板可能在其他应用仍持有焦点时显示，已取消 GPUI 对非活跃主面板的 33.33 毫秒帧间隔下限。按需绘制、低电量及过热时的帧率限制保留。`--ui scene` 仅测构建绘制场景。`--only ui --ui metal` 启用专用 `metal-qa` 特性，按同样的步骤绘制，但前三项还要等 gpui-fast 返回包含整个窗口的 Metal 离屏像素。它包含纹理回读成本，可以在锁屏时运行。上述模式都不测显示器物理发光或目标程序处理粘贴的耗时。
- `--only ui --ui metal --appkit-peer` 另起一个无窗口的 AppKit 进程。两个进程通过独立的命名剪贴板传递 1 KiB 文本。管道只传序号，启动握手在计时前完成。接收进程等到专用剪贴板版本有变化后进行一次插入，核验正文及读取前后的版本。等待、插入和核验都包含在粘贴计时中。复制从发出写入请求到 Tap2V 读回、验证、保存并回读 Metal 纹理。粘贴从选中历史项到独立进程的 NSTextView 在两个汉字之间插入文本，逐字核对后回执。计时包括进程调度及管道往返，保留 Cmd+V 事件构造，但不发送按键。该项不包含目标应用激活、辅助功能授权和通用剪贴板访问。
- `--only paired` 使用两个独立进程、独立数据目录和随机身份互认。加 `--emulator` 后另测 Android 模拟器的虚拟路由。`--simulator` 使用 iOS 模拟器的 Rust 同步可执行文件，`--wine-peer` 使用 Wine 中运行的 Windows x64 版本，两者都通过主机回环连接。测试使用应用同一个同步库，未启动设备上普通模式的剪贴板进程。`--remote-only` 跳过与本机第二进程的重复测量。`--guest-links` 只测试所选的两个或三个非 Mac 节点的两两直连。Android 通过模拟器 NAT 拨号，另一个进程监听回环地址，两个方向均传输。Mac 上执行的 Python 脚本只负责启动、传递本次配对码及收集结果，不转发同步内容。每个方向逐条传输 1 KiB 文本，结束后重开两份数据库核对顺序和全部内容。分别在刚完成批量写入和已有数据库重开的条件下测量。
- `--transport exchange` 从发送端本地写入后开始测量。每次传输共用一个单调时钟起点。接收端先提交事务再发送加密确认，发送端核验响应后立即记录 `ack_received_ms`，完成本机进度写入后再记 `samples`。前者对应 1 KiB 文本从开始发送到收到保存确认的验收口径。后者保留更长的端到端观察。`--transport service` 从发送端本地写入前开始，包含与应用相同的后台线程调度、传输、对端提交、加密回执和本地游标更新。默认两者都运行。已连接传输不包括首次握手，握手耗时在原始数据的 `handshake_ms` 字段。模拟器和主机回环都不能替代两台物理设备的局域网测试。
- 移动端使用单独的 QA 构建、临时配置和模拟输入，计时到 GPUI 完成场景处理。事件队列和同步服务会主动唤醒 GPUI。无事件时，移动端常规构建每 80 毫秒兜底轮询，测试模式每 8 毫秒驱动下一步。Android 同时采集前三类操作的 [渲染提交回调](https://developer.android.com/reference/android/view/ViewTreeObserver#registerFrameCommitCallback(java.lang.Runnable))。默认连续触发。加 `--cadence settled` 可单独测试等待上一个回调后触发下一次操作的情况。该回调不保证屏幕已经展示，也不会测到真实应用间的剪贴板权限弹窗。
- iOS 默认连续触发。补充场景 `--cadence focused` 先请求输入焦点，观察系统报告键盘占用区域后再输入。该次从请求到键盘区域回调的耗时单列，超过 30 毫秒同样记为失败。这个时点早于键盘动画播放结束。`before_frame_ms` 为操作开始到请求绘制的耗时，`native_write_ms` 为复制操作中写入隔离剪贴板所用的时间，两者不能代替完整样本。
- 启用分段记录的移动 QA 包另存 `capture_offsets_ms`。所有时间戳均相对于同一次剪贴板写入之前的单调时钟，顺序为读取、投递、处理、解析、校验、开始事务、查重、写入、提交及索引更新。报告校验每组有 1,000 个时间戳且逐次单调递增，再取相邻差值。`capture-stages.json` 包含分段分位数。`capture-trace.csv` 将同一样本的总耗时和各段实际耗时写在一行。分段的各自最大值可能来自不同操作，不能相加推算总耗时。`over-budget.csv` 为这些超时样本列出耗时最长的阶段。线程在某段被系统挂起，等待时间也计入该段，需结合实机跟踪判断具体原因。
- 只有对应设备和入口的实测才能作为该端的验收依据。模拟器、单元测试、开发签名与可重复打包各自验证不同的条件。iCloud 传输、Wi-Fi 抖动、系统调度及外部应用不具备逐次固定延迟保证。

`cargo run --release --locked -p tap2v-core --example smart_search` 分别验证一万与十万条历史下的全局编号、多关键词、单汉字、智能列表、列表内搜索和切回正则列表。它使用同一套合成历史，保留每组首次查询和全部 1,000 笔结果。程序仅复用最近一个智能列表的匹配结果。索引变更会插入或移除对应标记，筛选条件、相对日期范围和颜色分类改变时重算。首次打开含正则或通配符的大列表且没有关键词时，最多使用四个 CPU 线程，按原顺序收集结果。未能启动工作线程的部分仍在当前线程执行。

额外的 `policy_cost` 验证不同隐私规则数量下跨连接保存和刷新索引的耗时。两个库分别从一万与十万条记录开始，依次启用 2、32 和 256 条规则，各追加 1,000 条 1 KiB 文本。结果保留单次保存、刷新及总时间，不包含剪贴板和绘制。

### macOS 的窗口呈现计时

macOS 的「低延迟显示」只影响主面板，使用 [CAMetalLayer.displaySyncEnabled](https://developer.apple.com/documentation/quartzcore/cametallayer/displaysyncenabled)。默认使用低延迟模式，允许主面板脱离垂直同步。若出现撕裂，在设置中关闭即可。置顶预览和其他应用不受影响。自动回归同时检查偏好持久化和原生图层属性。在低延迟模式下，若面板唤起 24 毫秒后首次绘制还未开始，下一个计时周期只追加一次帧请求。窗口被遮住或已隐藏时不追加。正常绘制开始即清除计时。

低延迟模式下，后台写入回执更新主面板后，会把同一轮的新记录合并为一次绘制请求。主队列执行请求前重新检查图层和窗口。主面板隐藏、最小化、正在调整大小或已恢复垂直同步时跳过。窗口完全遮挡、未连接屏幕、刚唤起的 100 毫秒内，或距离上次主动提交不足该屏幕的一个最快刷新周期时，也交给 GPUI 正常绘制。无法取得最大刷新率时按 60 Hz 限制。此处只限制主动提交，不延迟扫描或写入。键盘搜索和窗口唤起仍使用原绘制路径。

在已解锁的 Apple Silicon Mac 上用 Python 3.11 或更高版本运行上面的 `--mac-present` 命令。测试会反复显示和隐藏独立面板。保持窗口可见，不要锁屏或切换空间。脚本用离线 Cargo 元数据定位 gpui-fast-apple 0.1.24，在 `target/` 下复制工作区与渲染器，检查锁文件中的所有包名、版本和其余依赖的校验值。计时只在副本中启用。发行应用和 Cargo 缓存中的代码保持原状。

GPUI 绘制该次操作时绑定序号。在实际提交该场景的 Metal 命令缓冲区和 drawable 上分别登记完成回调和 [呈现回调](https://developer.apple.com/documentation/metal/mtldrawable/addpresentedhandler(_:))。显示耗时用 [presentedTime](https://developer.apple.com/documentation/metal/mtldrawable/presentedtime) 减去同一操作的开始时刻。回调返回的时间单独记录。收到呈现回调与命令完成信号后才开始下一项操作，防止后一次隐藏窗口遮住前一次的帧。超时未回调、时间戳为零、缺少 GPU 结果或超预算都会使这组验收失败。结果不包含外部键盘硬件延迟或显示器的物理像素响应时间。

每组窗口记录用 `mac_cadence` 标明首帧等待、后续画面观察或连续操作，启动脚本和离线复核都会检查两个规模的记录是否使用同一模式。较早版本未写入该字段的记录仍可复算，不推断当时的操作节奏。

两个规模各测唤起、复制及搜索 1,000 次，粘贴本身不产生该窗口的新帧。原始 `window-*.json` 和常规 GPUI 提交结果一起保留。通过 `python3 scripts/mac-present.py --inspect <这批测量的目录>` 重新生成 `frames.csv`、`observations.json`、`endpoints.json` 和 `exceptions.json`。缺失呈现时间的组不计算呈现分位数。独立表中的呈现时间和 GPUI 提交时间来自同一次操作，不将其当成两次交互。新的测量构建还记录绘制标记以及请求、取得 Metal drawable 的时刻。原始数组为 `render_offsets_ms`，在 `frames.csv` 中对应 `armed_ms`、`requested_ms` 和 `got_drawable_ms`，各列都从同一操作开始计时。单个阶段耗时要取相邻读数的差值。

`--mac-visible` 单独复测。它保留以上所有首个 drawable 的检查。若该帧未呈现，会继续等待同一图层后续的正常绘制，最长等到该操作开始后的 500 毫秒，不主动请求补绘。原始记录 `mac_follow` 按样本和提交顺序保留后续绘制的编码、系统呈现和回调时刻。每次最多记录 64 次追加提交，超出即报错。仅在同一操作尚未切换，图层身份相同且时间顺序有效时归入该操作。追踪增加了两次操作之间的等待，不能将其与普通测试当作相同负载。

额外生成的 `visible.csv` 记录每次操作最早的有效呈现和对应帧序号，零号为首次提交。没有任何有效呈现时留空。`visible-summary.json` 单列后续帧呈现、超时和仍缺失的次数。`visible-times.json` 只为全组都有呈现时刻的操作计算分位数。后续看到有效画面时仍保留首次丢帧的失败判定。

`--mac-burst` 采用常规窗口测试的连续操作节奏，记录首次 drawable 及各步骤，但不等待呈现回调就能发出下一次操作。例如下一次快捷键会再次隐藏和显示面板，可能覆盖上一帧。该测试可观察高频操作下的绘制等待，不能用它独自判定面板稳定显示后的延迟，也不能同时指定 `--mac-visible`。

macOS 分段构建的 `mac_capture_offsets_ms` 记录写完专用剪贴板之后，处理下一轮采集、应用事件、读取类型、取得内容及各个存储阶段的时刻。`mac-capture-trace.csv` 按操作列出各段耗时。独立 AppKit 进程写入时，首段含管道请求及回执。

macOS 自动采集在主线程检查来源和规则，交给独立 SQLite 连接提交。接收进程和同步层沿用事务内隐私过滤，索引在主线程看到已提交的写入后更新。其他连接改变数据库版本时，重新读取隐私配置并按全部字段比较。只有配置一致才能复用已编译的规则。无效更新会使写入失败，保留原有保护。计时从写剪贴板前开始，包含线程切换、等待提交及回到界面更新索引。将任务放入队列不会触发计时结束。常规采集非阻塞地检查写入结果。导入、导出、批量维护和正常退出会等候此前已接受的任务。回归测试还在写入线程暂停时提交另一条合成数据、查询旧历史、修改排除规则，放行写入后核对索引及同步变更。在独立面板的 32 次连续复制测试里，暂停写入期间可搜索旧历史，查询尚未提交的条目得到空结果。恢复写入后核对全部条目的顺序。清空操作分别覆盖未收藏条目和全部条目，测试会在确认前把两条数据送入写入队列与导入缓冲区，再在批处理期间加入一条新记录。

### iOS 模拟器的 Metal 计时

可用 Python 3.11 及以上单独构建测量包。先按上面的步骤装好模拟器 SDK 并取得 Cargo 依赖。下列命令在 `target/` 内新建工作副本，核对锁文件中的版本，仅给副本中的 gpui-fast-apple 0.1.24 渲染器增加计时调用。它不会改动 Cargo 缓存、常规 QA 包和发行产物。只在独立测试模拟器上运行。计时脚本不满足预算时仍会写出原始数据，返回非零值。

```sh
WORK=$(python3 scripts/ios-metal.py --build)
python3 "$WORK/scripts/mobile-benchmark.py" --simulator "$UDID" --reports target/reports
python3 "$WORK/scripts/mobile-benchmark.py" --simulator "$UDID" --cadence focused --reports target/reports
```

对前台面板、私有剪贴板采集和搜索，在 GPUI 绘制相应操作的画面时登记编号。渲染器编码完毕后，在同一个 Metal 命令缓冲区上登记完成回调。以操作开始为共同起点，对照 GPUI 提交、[GPU 执行时间](https://developer.apple.com/documentation/metal/mtlcommandbuffer/gpustarttime)和主机收到命令完成回调的时间。最后一项还包括回调调度开销。粘贴只写测试剪贴板，不要求下一帧。复制和搜索测试使用合成数据。

模拟器 SDK 中的 `MTLDrawable.h` 未声明真机的 [屏幕呈现时间](https://developer.apple.com/documentation/metal/mtldrawable/presentedtime)。GPU 结束与回调时间都不能证明用户看到画面的时间。没有完成状态、缺失或顺序异常的时间戳单独计数，缺少样本时不计算该组的分位数。使用 `python3 scripts/ios-metal.py --inspect "$TRACE"` 复算，`TRACE` 为任一轮计时脚本首行给出的目录。返回 1 表示有超时，2 表示有端点未能采集完整。结果在 `metal-summary.json`、`metal-timings.json`、`metal-frames.csv` 和 `metal-over-budget.json`，同一操作的多个时间戳不能相加。若在 `scripts/release-report.py` 中指定这一批，四个文件会写入报告的 `metal/<批次>/`，也纳入离线复算。原始应用计时照常计入总表，GPU 和回调耗时单独核验。

## 复核同一批产物和原始样本

在 macOS 上打包四端后，`scripts/verify-packages.py` 可核对每份产物的签名、架构、深链接声明、快捷指令元数据、iOS 扩展配置以及 APK 对齐与调试标记。Apple 归档还会解压到临时目录，再次验证深层签名、主程序和扩展的执行权限及二进制一致性。脚本核对 Mach-O 的平台和最低系统版本，对使用 macOS 27.3 及更新 SDK 构建的应用还检查分应用授权符号采用了弱链接。加入 `--run-macos` 后，还会从解压目录启动两种架构的 Mac 应用，使用临时数据库检查专用剪贴板和面板。Apple Silicon 需要 Rosetta 才能执行 Intel 包。脚本使用各平台打包时的工具环境变量。Windows 本地签名仅对照测试证书验证，不能据此认定签名受 Windows 信任。Apple 临时签名通过完整性验证也不代表真机安装或云服务已授权。

macOS 使用 `scripts/mac-frames.py` 导出十二张独立的 Tap2V 演示界面图，包含未保存草稿的对话框。它根据首行输出的目录保存结果，只读取进程内的 Metal 纹理，不访问桌面截屏或用户历史。测试构建附加的 gpui-fast `test-support` 依赖不打进分发包。

各端测试输出可按 `scripts/release-report.py` 的 `LOGS` 文件名存入同一报告目录。Android 普通版和 QA 版需要分别记录。iOS 先测试普通版，再安装 QA 版，避免覆盖待测二进制。每次基准启动时打印独立报告目录，保留该目录即可复核原始数据。

```sh
mkdir -p target/reports
export JAVA_HOME="$(/usr/libexec/java_home -v 21)"
scripts/verify-packages.py --run-macos --background >target/reports/package-checks.log
scripts/mac-frames.py --release --reports target/reports >target/reports/mac-frames.log 2>&1
for arch in arm64 x86_64
do
    app="dist/macos-$arch/Tap2V.app/Contents/MacOS/Tap2V"
    ("$app" --mac-smoke && "$app" --smoke-ui --background) >"target/reports/package-mac-$arch.log" 2>&1
done
scripts/android-smoke.py --emulator "$SERIAL" >target/reports/android-tests.log
scripts/android-smoke.py --release --emulator "$SERIAL" >target/reports/android-release-tests.log
scripts/ios-smoke.py --simulator "$UDID" >target/reports/ios-tests.log
python3 scripts/release-report.py --tests target/reports --out dist/reports \
  --run "桌面=$DESKTOP_REPORT" --run "连续=$ANDROID_REPORT" \
  --run "逐次=$SETTLED_REPORT" --run "模拟器=$IOS_REPORT"
(cd dist && shasum -a 256 -c reports/SHA256SUMS)
```

报告会逐文件比对归档和应用，再检查逻辑字节总数、SHA-256 和自有代码占比。`test-counts.json` 只列出实际提供的测试组。缺失、截断、跳过或失败的测试会记入 `test-gaps.json` 并返回非零退出码。`sample-gaps.json` 标明未提交任何计时或各操作缺少历史规模的情况，这两种情况也会返回非零。脚本只汇总调用时交给它的批次，未提供某平台的计时不会被当作该平台性能测试通过。`timings.json` 的分位数从组内全部原始计时重新计算，`stages.json` 按平台、操作与传输方向汇总两种规模，`operations.json` 保留按历史规模和具体操作拆分的结果，`totals.json` 汇总超时次数。`timing-summary.json` 分开统计操作样本和单次键盘观察。`over-budget.csv` 逐行给出每次超时的原始文件、操作、字段、从零开始的样本下标和未舍入的毫秒数。在有分段计时的记录中，另列请求绘制之前、等待和绘制、原生写入耗时。原生写入已包含在请求绘制之前，空白表示无该字段。`sub-stages.json` 和 `keyboard-start.json` 分别保留操作内部耗时和首次键盘区域回调记录。`capture-stages.json` 汇总有分段计时的移动端复制记录，`capture-trace.csv` 的每行对应同一个样本，列出总耗时和 13 段互不重叠的耗时。不同阶段的峰值可能出现在不同样本，不能直接相加。任一计时超出 30 毫秒时，复核仍会写出结果并返回非零退出码。窗口重绘、场景生成、模拟器系统提交和两台实体设备的体验有不同的测量边界。`android-frames.csv` 按同一操作的渲染标记和样本下标配对应用提交与系统回调时间，最后一列是两次读数之差。

Windows 上可用 Python 运行 `scripts/benchmark.py --only ui`。用于排查 Wine 兼容性的独立构建可加 `--wine "$WINE" --wine-qa "$COMPAT_EXE"`，这部分计时单独标为 Wine。正式压缩包始终使用锁文件指定的 gpui-fast。

直连确认的统计单列在 `ack-summary.json`。其中 `samples` 是有确认时间的样本数，`over` 统计确认本身的超时，`over_including_cursor` 统计同批计入发送端更新进度后的超时，`legacy_without_ack` 是旧批次仅有完整计时的直连样本数。`ack-links.json` 和 `ack-operations.json` 分别按连接和按规模、方向、写入状态显示确认延迟。`ack-over-budget.csv` 逐个列出本批完整耗时超过 30 ms 的操作，其中最后一列为 1 表示收到确认时已经超过预算。确认时间与完整时间来自同一操作，样本数不叠加。

功能清单、后台传输及接收端的明细可在生成报告后单独复算。第一条将 `docs/PARITY.md` 中每行与 `tests.json` 的检查名称逐个匹配，对未执行、跳过和失败的子项返回非零状态。第二条适用于包含后台服务计时的报告，按规模、方向、下标和对应端关联超过预算的操作与分段观察。在 `service-phases.json` 中，每个阶段保留超过 3 毫秒的发生次数及当中最大值。后台线程的 `scheduled` 还含主动休眠，和前台采集可能同时进行。不同端读数也会重叠，不能相加或据此断定磁盘故障。服务样本包括发送前的本地提交和收讫后的进度保存，不能用于推算直连确认的精确时间。

接收端压力测试的 `receive-phases.json` 单独标出每一条超时的消息，保存历史规模、从 1 开始的千条分组、从零计的组内下标与连续序号。仅列出超过 1 毫秒的开始事务、写入和提交阶段。没有具体分段的超时仍会记录。

```sh
python3 scripts/parity.py dist/reports
python3 scripts/sync-phases.py dist/reports
```

### 离线复算延迟

在源码根目录运行以下命令。只需 Python 3 标准库，不需要重新运行应用或安装平台 SDK。

```sh
python3 scripts/release-report.py --recheck-timings dist/reports
python3 scripts/release-report.py --recheck-timings dist/reports/revision-local
```

第一条复核跨端主批次。第二条只适用于含有 `revision-local` 的交付包，单独验证最新同步修复之后的本机补测。两组使用各自的样本和统计，归档校验会核对两组。即使主批次超时，也会检查补测明细是否完整。

如果一次 iOS 计时已经生成 `iOS-10000.json` 和 `iOS-100000.json`，但采集脚本在汇总时出错，可用 `python3 scripts/mobile-benchmark.py --ios-raw 原始文件目录` 在新目录生成汇总。预先请求键盘的批次需要附加 `--cadence focused`。使用原始报告的单调时钟数据，不重启模拟器。实时等待键盘有五秒保护，已实际测到的更长回调会完整保留，仍按 30 毫秒判断失败。缺少回调、零值、非有限值或重复回调会使相应批次无效。离线汇总与原数据属于同一批，不能同时计入总样本数。

如果使用单独的验收压缩包，将 `dist/reports` 换成解压后的 `Tap2V-validation`。此模式在临时目录中逐个检查计时文件，重新计算分位数、最大值、分阶段数据和每一条超时记录，再与交付表格比对。返回值 0 表示所给计时批次通过，1 表示复算一致但未达标或规模不完整，2 表示数据无法验证。该操作不校验应用签名，也不补测未提供的平台。

### 归档及核对完整交付

在 Git 工作区的各端签名构建、测试、功能关联和同步分段结果齐全后，运行以下命令。

```sh
python3 scripts/package-evidence.py --write
python3 scripts/package-evidence.py
(cd dist && shasum -a 256 -c reports/SHA256SUMS)
```

第一条将工作区的源码、测试、打包脚本和文档写入 `dist/Tap2V-source.zip`，将验证数据写入 `dist/Tap2V-validation.zip`，更新校验和。它会拒绝源文件链接、混入报告的原始日志、私有目录前缀和已知密钥标记。它无法识别所有敏感信息，只应使用合成数据和专用测试环境采集的报告。

第二条使用当前工作区、各端原始应用目录及归档做只读比对。它会复算体积、Rust 占比、功能关联和每一项延迟，逐文件检查源码包、报告包及归档的 SHA-256。退出码 0 表示全部检查通过，1 表示数据核对一致但时延验收未通过，2 表示材料或校验不完整。没有构建目录时可以只用上节的独立计时复算命令。
