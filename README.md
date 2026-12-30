<div align="center">
  <img src="resources/alula.png" alt="Alula" width="88" />
  <h1>Alula</h1>
  <p>为 AI 编程时代打造的轻量级代码编辑器</p>
  <p>Rust + GPUI · Apple Silicon · macOS 13 及以上 · MIT</p>
  <p><strong>简体中文</strong> · <a href="README.en.md">English</a></p>
</div>

当 AI 承担了大部分编码工作，开发者的重点也随之转向理解代码、审阅改动和判断影响。Alula 把代码导航、Git 审阅和编辑放在同一个窗口里，让你从一处改动追到相关实现，再回到原处继续审阅。

为了降低日常阅读和审阅时的内存占用，Alula 通过本地索引提供常用的代码导航功能。语言服务器默认关闭，需要时再按语言开启。

Alula 默认跟随系统语言。你可以在 **设置 → 通用 → 界面语言** 中随时切换简体中文和英文。

![在 Alula 中阅读 Go 重试逻辑，左侧显示文件树和大纲，行号旁显示每行的作者和提交日期](docs/images/line-authors.png)

## 核心功能

### Git 审阅与冲突处理

- **Git 审阅**　查看工作区、暂存区、提交历史和分支之间的差异，支持并排对比、逐词高亮和逐行历史。
- **从差异跳到源码**　直接在改动行查定义、找引用，沿调用链浏览多个文件后可返回原来的审阅位置。
- **按块管理改动**　单独暂存、取消暂存或回滚同一文件中的部分改动。
- **三栏合并**　并排查看当前版本和传入版本，在中间编辑合并结果，逐块解决冲突。

![从 deliver.go 的 Git 差异跳到 backoff.go 中的 NextDelay 定义，再返回原来的改动行](docs/images/diff-navigation.gif)

### 查找调用与实现

按住 **⌘** 单击方法定义，查看哪些地方调用了它。候选较多时，可以按文件名或代码片段筛选，选中一行就能跳到对应的调用位置。

![在 Handler.Send 的定义上按住 ⌘ 单击，输入 fall 将 13 处引用筛到 3 处，再跳到 fallback.go 中的备用通道调用](docs/images/reference-picker.gif)

<details>
<summary>查看 Go 接口的 5 个实现（⌥⌘ 单击）</summary>

按住 **⌥⌘** 单击同一个 Go 接口方法，即可在候选框中对照不同类型的实现，选择要阅读的源码。

![Handler.Send 的实现列表，包含 Channel、Fallback、Router、Timeout 和 Webhook，当前选中 Webhook](docs/images/go-implementations.png)

</details>

### 代码导航与搜索

- **代码导航**　无需配置语言服务器即可追踪 Go 接口实现、查找 Vue 组件定义，或在 Java 方法与 MyBatis SQL 之间双向跳转。
- **跨仓库搜索**　同时搜索多个仓库的文件和正文，按路径或文件类型筛选，在预览中查看上下文。
- **按需启用 LSP**　按语言连接本机语言服务器，使用服务器支持的代码补全、函数签名提示和格式化功能。

![搜索 NextDelay，按定义、测试和调用筛选结果，在右侧预览源码](docs/images/search-preview.png)

### 多项目工作台与 Markdown 写作

- **多项目切换**　分别保留每个项目的文件标签、滚动位置、代码折叠和 Git 审阅进度。
- **草稿保护**　源码默认只读。编辑时若检测到外部工具改写了文件，Alula 会暂停自动保存，保留草稿供你与磁盘版本对比。
- **内置终端**　在本地项目或已连接的 SSH 主机上运行命令，每个项目和 SSH 标签可独立保留多个终端会话。
- **SSH 远程文件**　在项目栏同时打开多个 SSH 标签，从本机配置选择主机或添加新主机。像本地项目一样展开目录，已有文件默认只读，按需解锁编辑。支持通过 SFTP 上传和下载。
- **Markdown 写作**　实时排版或分栏预览，直接编辑表格，在本地渲染 Mermaid 图表和数学公式，支持导出 HTML 和 PDF。

![左侧编辑 Markdown 源码，右侧实时预览 Webhook 重试流程图和策略表格](docs/images/markdown-split.png)

## macOS 安装与更新

从 [GitHub Releases](https://github.com/maboo-run/Alula/releases/latest) 下载 Apple Silicon 版 DMG，打开后将 Alula 拖入「应用程序」。更新时，先保存工作并退出 Alula，再用新版替换旧版。自 0.4.7 起，也可以在「设置 → 关于」中检查并下载更新，下载后仍需手动安装。

当前版本尚未通过 Apple 公证。首次打开或替换为新版后，macOS 可能提示无法验证开发者。如果已确认安装包来自本仓库且未被篡改，可按 [Apple 的说明](https://support.apple.com/zh-cn/102445) 前往「系统设置 → 隐私与安全性」，点按「仍要打开」。

也可以在终端运行以下命令，移除 Alula 的下载隔离标记。命令只对当前安装的副本生效，更新后可能再次出现提示。

```bash
xattr -d com.apple.quarantine /Applications/Alula.app
```

如果 macOS 提示应用已损坏或会损害电脑，请停止安装，不要绕过警告。

[查看使用手册](docs/user-guide.md)
