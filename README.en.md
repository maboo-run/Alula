<div align="center">
  <img src="resources/alula.png" alt="Alula" width="88" />
  <h1>Alula</h1>
  <p>A lightweight code editor for AI-assisted development</p>
  <p>Rust + GPUI · Apple Silicon · macOS 13 or later · MIT</p>
  <p><a href="README.md">简体中文</a> · <strong>English</strong></p>
</div>

When AI writes much of the code, more of your work goes into understanding what changed and how it affects the rest of the project. Alula brings code navigation, Git review, and editing into one window. Jump from a diff to the implementation, follow the calls across files, then return to the exact line you were reviewing.

To keep memory use low during review, Alula handles everyday code navigation with a local index. Language servers are off by default. You can enable them for individual languages as needed.

Alula follows your system language by default. Switch between English and Simplified Chinese in **Settings → General → Interface language**.

![Go retry logic in Alula with the file tree, symbol outline, and each line’s author and commit date](docs/images/line-authors.png)

## Key features

### Review changes and resolve conflicts

- **Git review** — Review staged and unstaged changes, browse commit history, and compare branches. See diffs side by side, highlight individual word changes, and trace the history of a line.
- **Navigation from diffs** — Jump to definitions and find references directly from a changed line. Follow a call chain across files without losing your place in the diff.
- **Hunk-level controls** — Stage, unstage, or discard individual changes within a file.
- **Three-way merge** — Compare the current and incoming versions side by side while editing the result in the center pane. Resolve conflicts one hunk at a time.

![Jump from a change in deliver.go to the definition of NextDelay in backoff.go, then return to the same line in the diff](docs/images/diff-navigation.gif)

### Find callers and implementations

**⌘-click** a method definition to see where it’s called. For longer lists, filter by filename or code snippet, then select a match to jump to the call site.

![Command-click Handler.Send, type fall to narrow 13 references to 3, then jump to the backup call in fallback.go](docs/images/reference-picker.gif)

<details>
<summary>See five implementations of a Go interface method (⌥⌘-click)</summary>

**⌥⌘-click** the same Go interface method to compare implementations by receiver type and open the one you want to read.

![The implementation picker lists Channel, Fallback, Router, Timeout, and Webhook for Handler.Send, with Webhook selected](docs/images/go-implementations.png)

</details>

### Navigate and search code

- **Built-in code navigation** — Find Go interface implementations, locate Vue component definitions, and jump between Java methods and MyBatis SQL statements without setting up a language server.
- **Cross-repository search** — Search file names and contents across repositories, filter by path or file type, and preview matches in context.
- **Optional language servers** — Enable a local language server for code completion, signature help, and formatting where supported.

![Search for NextDelay, filter matches by definition, test, or call, and preview the source on the right](docs/images/search-preview.png)

### Work across projects and write Markdown

- **Project switching** — Each project remembers its open tabs, scroll positions, folded code, and place in a Git review.
- **Draft protection** — Source files open in read-only mode. If another tool changes a file while you edit it, Alula pauses autosave and keeps your draft so you can compare it with the version on disk.
- **Integrated terminal** — Run commands in a local project or on a connected SSH host. Each project and SSH tab can keep multiple terminal sessions open.
- **Remote files over SSH** — Open multiple SSH sessions alongside local projects. Choose hosts from your SSH config or add new ones, browse folders, and transfer files over SFTP. Existing files open read-only. Unlock a text file when you want to edit it.
- **Markdown editing** — Edit formatted Markdown directly or preview it alongside the source. Edit tables in place, render Mermaid diagrams and math locally, and export to HTML or PDF.

![Edit Markdown on the left and preview a Mermaid diagram of webhook retries and a policy table on the right](docs/images/markdown-split.png)

## Installing and updating on macOS

Download the Apple Silicon DMG from [GitHub Releases](https://github.com/maboo-run/Alula/releases/latest), open it, and drag Alula into Applications. To update, save your work and quit Alula before replacing the existing app. Starting with 0.4.7, you can also check for and download updates in **Settings → About**. Installation is still manual.

Apple has not yet notarized Alula. On first launch or after an update, macOS may say it cannot verify the developer. If you've confirmed that the package came from this repository and hasn't been modified, follow [Apple’s instructions](https://support.apple.com/en-us/102445). After trying to open Alula, go to **System Settings → Privacy & Security** and click **Open Anyway**.

If you prefer Terminal, you can remove the download quarantine flag from the installed copy of Alula. This applies only to that copy, so the warning may return after an update.

```bash
xattr -d com.apple.quarantine /Applications/Alula.app
```

If macOS says the app is damaged or will harm your Mac, stop the installation and do not override the warning.

[Read the user guide (in Chinese)](docs/user-guide.md)
