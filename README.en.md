<div align="center">
  <img src="resources/alula.png" alt="Alula" width="88" />
  <h1>Alula</h1>
  <p>A lightweight code editor for AI-assisted development</p>
  <p>Rust + GPUI · Apple Silicon · macOS 13 or later · MIT</p>
  <p><a href="README.md">简体中文</a> · <strong>English</strong></p>
</div>

When AI writes much of the code, more of your work goes into understanding what changed and how it affects the rest of the project. Alula brings code navigation, Git review, and editing into one window. Jump from a diff to the implementation, follow the calls across files, then return to the exact line you were reviewing.

To keep memory use low during review, Alula handles everyday code navigation with a local index. Language servers are off by default. You can enable them for individual languages as needed.

## Key features

- **Git review** — Review staged and unstaged changes, browse commit history, and compare branches. See diffs side by side, highlight individual word changes, and trace the history of a line.
- **Navigation from diffs** — Jump to definitions and find references directly from a changed line. Follow a call chain across files without losing your place in the diff.
- **Built-in code navigation** — Find Go interface implementations, locate Vue component definitions, and jump between Java methods and MyBatis SQL statements without setting up a language server.
- **Hunk-level controls** — Stage, unstage, or discard individual changes within a file.
- **Three-way merge** — Compare the current and incoming versions side by side while editing the result in the center pane. Resolve conflicts one hunk at a time.
- **Draft protection** — Source files open in read-only mode. If another tool changes a file while you edit it, Alula pauses autosave and keeps your draft so you can compare it with the version on disk.
- **Cross-repository search** — Search file names and contents across repositories, filter by path or file type, and preview matches in context.
- **Project switching** — Each project remembers its open tabs, scroll positions, folded code, and place in a Git review.
- **Optional language servers** — Enable a local language server for code completion, signature help, and formatting where supported.
- **Integrated terminal** — Run commands in your current project and keep multiple terminal sessions open.
- **Markdown editing** — Edit formatted Markdown directly or preview it alongside the source. Edit tables in place, render Mermaid diagrams and math locally, and export to HTML or PDF.

[Read the user guide (in Chinese)](docs/user-guide.md)
