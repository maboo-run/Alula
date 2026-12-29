# Alula 开发手册

仓库根目录是 Cargo 工作区，主要桌面目标为 Apple Silicon 上的 macOS 13 及以上版本。界面交互、文件读写与验收要求见[开发约定](../AGENTS.md)。

## 从源码运行

安装 macOS Command Line Tools、Git、Python 3、tar、patch 和 rustup。仓库通过 [rust-toolchain.toml](../rust-toolchain.toml) 指定 Rust 1.100.0、rustfmt 和 Clippy。首次构建需要下载依赖。

在仓库根目录运行以下命令，用 Alula 打开当前目录。将末尾的 `.` 换成其他本地仓库的路径即可切换项目。

```sh
bash scripts/cargo.sh run --locked -p alula-app -- .
```

请使用仓库的 Cargo 脚本。它会校验并解包 GPUI 和 GPUI Component，在 `build/` 下应用[编辑器补丁](../patches/)，保留 Cargo 缓存中的原始依赖。Windows 可用 `py -3 scripts/cargo.py` 调用同一构建流程。

## 代码结构

| 路径 | 职责 |
| --- | --- |
| [alula-app](../crates/alula-app/) | GPUI 工作台、编辑器、终端和虚拟窗口测试 |
| [alula-code](../crates/alula-code/) | 语言解析、索引、源码导航和 LSP |
| [alula-core](../crates/alula-core/) | Git 仓库、工作树、历史和差异 |
| [alula-platform](../crates/alula-platform/) | 设置、系统工具和平台接口 |
| [alula-view](../crates/alula-view/) | 阅读视图和缩略图布局 |
| [tests](../tests/) | 构建与打包测试、[共享测试代码](../tests/support/)和 [Spring 订单示例](../tests/spring-orders/) |
| [scripts](../scripts/) | Cargo 入口、补丁校验、macOS 打包和第三方许可收集 |
| [resources](../resources/) | 应用图标、启动动画、macOS 配置和第三方许可 |

跨模块的导航、索引和 Git 版本语义见[工作台引擎](workbench-engine.md)。

## Rust 后台测试流程

从仓库根目录运行。开发时先选受影响的包或用例，提交前执行全量验证。

```sh
bash scripts/cargo.sh test --locked -p alula-view
bash scripts/cargo.sh test --locked -p alula-code --test navigation
bash scripts/cargo.sh test --locked -p alula-app virtual_tests
bash scripts/cargo.sh verify
```

`verify` 依次运行 rustfmt 检查、工作区所有目标的编译检查、严格 Clippy 和工作区测试。任何一步失败都会停止。需要外部语言服务或指定工作区的测试默认跳过，可用下列命令列出。

```sh
bash scripts/cargo.sh test --locked --workspace -- --ignored --list
```

修改构建脚本时，另行运行 Python 测试。缓存清理测试只使用临时目录，构建入口测试还需要 Rust 工具链和 Cargo 依赖。

```sh
python3 tests/test_build_cleanup.py
python3 tests/build_driver.py
```

Git 回归用临时仓库和本地远端。交互回归在 [GPUI 虚拟窗口](../crates/alula-app/src/ui/virtual_tests.rs)中投递事件，并检查焦点、可见内容和布局。虚拟窗口无法验证原生输入法、GPU 绘制和触控板行为。后台测试应避免启动桌面应用或操作系统剪贴板。

## 可选的语言服务器测试

只在可信项目上运行 [workspace_jumps](../crates/alula-code/tests/lsp_workspace.rs)。将本机用例放在忽略的 `build/cases.tsv`，每行以制表符分隔入口相对路径、调用行、符号名、目标路径和声明行。行号从 1 开始。第六列可填 `document`、`implementation` 或 `offline-implementation`。

```sh
ALULA_WORKSPACE=/path/to/project ALULA_CASES="$PWD/build/cases.tsv" \
  bash scripts/cargo.sh test --locked -p alula-code --test lsp_workspace -- --ignored
```

## 构建与缓存

[scripts/editor-patch.py](../scripts/editor-patch.py) 校验锁定版本的压缩包，将 [GPUI](../patches/gpui-0.2.2.patch) 和 [GPUI Component](../patches/gpui-component-0.5.1.patch) 补丁应用到 `build/rust-patches/`。Linux 额外应用 [xattr 兼容补丁](../patches/xattr-0.2.3.patch)，使用系统的 `ENODATA` 表示扩展属性缺失。更新依赖时需要同步检查补丁、校验值和 Cargo.lock。直接运行 Cargo 会跳过这些路径覆盖。

编译产物默认位于 `build/rust-target/`。缓存预算默认为 8 GiB，可设置 `ALULA_CACHE_LIMIT_GIB`。用 `bash scripts/cargo.sh clean` 清理编译缓存。

```sh
bash scripts/build-macos.sh release
```

优化构建会在 `build/rust-macos/` 生成 Alula.app 和 ZIP。应用采用本地 ad-hoc 签名，未经 Apple 公证。用 `debug` 可生成单独的调试包。通过 `ALULA_RUST_BUILD_ROOT` 自定义输出目录。构建脚本会收集[第三方许可](../resources/licenses/README.md)。

调试包和发布包都应内置 GPUI 公共图标和 Alula 自有图标。运行 `--smoke-test` 时，应用会检查图标能否从可执行文件中加载。单元测试 `every_icon_is_embedded_and_renders_visible_pixels` 还会逐个渲染 SVG，检查是否有可见像素。

如需制作 DMG，[安装包脚本](../scripts/build-dmg.sh) 还需要 Swift、`SetFile` 和 Python 模块 `ds_store`、`mac_alias`。脚本会从 `build/dmg-tools/` 和 Python 环境中查找模块。默认会清理旧版安装包，保留旧版时使用以下命令。

```sh
# 使用 Python 3.12，确保 python3 指向同一个解释器
python3 -m pip install --only-binary=:all: --require-hashes -r scripts/dmg-requirements.txt --target build/dmg-tools
ALULA_KEEP_PREVIOUS_PACKAGES=1 bash scripts/build-dmg.sh
```

## 自动发布桌面版本

[发布工作流](../.github/workflows/release.yml)在推送 `vX.Y.Z` 格式的标签时运行。发布前同步更新 `Cargo.toml`、`Cargo.lock` 和 `resources/Info.plist` 中的版本号。将改动合入主分支后，确认当前提交就是要发布的版本，再在 macOS 上执行以下命令。

```sh
version=$(plutil -extract CFBundleShortVersionString raw resources/Info.plist)
git tag -a "v$version" -m "Alula $version"
git push origin "v$version"
```

工作流先核对标签、Cargo 工作区和 macOS 应用版本，再从同一提交并行构建三个平台的安装包。

| 平台 | 下载文件 | 自动检查 |
| --- | --- | --- |
| macOS 13 及以上，Apple Silicon | DMG | 验证签名、挂载并检查布局、应用内容和索引进程 |
| Windows x64 预览版 | ZIP | 运行布局测试，解压后逐文件核对 |
| Linux x86_64 预览版，基于 Ubuntu 24.04 | tar.gz | 运行布局测试，检查共享库、解压内容和可执行权限 |

只有发布任务拥有仓库写入权限。它会复核标签指向和每个安装包的 SHA-256，再通过 GitHub 自带的 `GITHUB_TOKEN` 创建 Release 并附上安装包与校验文件。macOS 版采用 ad-hoc 签名，未经 Apple 公证。预览版尚未全面验证桌面交互。

如果发布前构建失败，可在 GitHub Actions 中重试失败的任务。如果需要用新版工作流重新打包已存在的标签，可在 **Actions → Release Alula → Run workflow** 中选中主分支，填入原标签。工作流会从标签读取应用源码，不覆盖已有 Release。

## 反馈与贡献

请提供可复现步骤、预期行为、实际结果和最小示例。提交前检查差异，移除本机路径、凭据、真实仓库地址和业务源码。优先用合成样本复现问题，日志和截图也请先脱敏。
