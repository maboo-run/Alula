---
title: Alula Markdown 排版示例
author: Alula
---

# 一篇笔记的发布流程 :rocket:

这篇笔记记录了从**起草**到*发布*的过程。试着点进表格，修改一格，再用撤销恢复原文。切到「源码」可以对照每种写法。

## 进度表

| 阶段 | 状态 | 耗时 |
| :--- | :---: | ---: |
| **起草** | 完成 | 35 分钟 |
| 技术校对 | 进行中<br>等待复核 | 15 分钟 |
| 发布 | 待开始 | 5 分钟 |

第一列靠左，状态居中，耗时靠右。下一张表预留了两个空行，点击中间一列输入中文，按上下方向键切换行。

| 负责人 | 分工 | 备注 |
| --- | :---: | ---: |
|  |  |  |
|  |  |  |
| 小林 | 校对 | A\|B |

> [!TIP]
> 草稿保留 Markdown 原文。对比 **加粗文字** 和行内代码 `**文字**`，后者和 `:rocket:` 都应原样显示。

- [x] 补齐代码示例
- [x] 校对流程图
- [ ] 发布前再读一遍

---

## 编辑手记

初稿有 ~~四处~~ **三处**改动，其中一处需要 **再次*核对*数字**。排版约定参见 [GitHub Flavored Markdown](https://github.github.com/gfm/)。

### 复核清单

1. 打开文件大纲，点击「复核清单」跳到这里。
2. 检查引用和列表。
   - 中文标点与英文缩写
   - 反斜线转义的 \*星号\*
3. 核对链接与图片说明。

#### 离线阅读

打开包含这篇文章和 resources 目录的项目，检查下方图标。在实时编辑中点击它，试着把宽度改成 96，再把光标移到下一段。

<p align="center"><img src="../resources/alula.png" alt="Alula 图标" width="128"></p>

<span>排版备注</span>　<strong>粗体中有 <em>斜体</em></strong>，<u>下划线</u>和 <mark>重点</mark>。<br>换行后可以看到 HTML 实体 A &amp; B。

##### 换行与空格

普通换行连接这一行
和下一行。这里用反斜线强制换行。\
这一句应另起一行。

###### 版本记录

初稿日期为 2026-12-18。待发布文件名是 `notes.md`。

## 同一项检查的不同写法

在空行键入三个反引号，接着输入 `sql` 并按回车。编辑器会补好结束标记。

```SQL
SELECT title, COUNT(*) AS pending
FROM tasks
WHERE status = 'open'
GROUP BY title;
```

```rust
// 校对未结束时，继续等待。
fn can_publish(pending: usize) -> bool {
    pending == 0
}
```

```python
def can_publish(items):
    return all(item["checked"] for item in items)
```

```typescript
const canPublish = (pending: number): boolean => pending === 0;
```

~~~javascript
const draft = { title: "校对", pending: 3 };
console.log(draft.pending === 0);
~~~

```java
class Draft {
    boolean ready(int pending) { return pending == 0; }
}
```

```go
func ready(pending int) bool {
    return pending == 0 // 已校对
}
```

```c++
bool ready(int pending) {
    return pending == 0; // 校对结束
}
```

```bash
# 列出待校对的文档
find ./drafts -name '*.md'
```

```json
{ "title": "编辑手记", "pending": 0, "ready": true }
```

```yaml
title: "编辑手记"
ready: true # 校对结束
```

```toml
[post]
title = "编辑手记"
pending = 0
```

```html
<article class="draft">编辑手记</article>
```

```css
.draft { color: #3260bc; margin: 12px; }
```

### 原文与空代码块

无语言标记的代码保留 Markdown 字符。

```
# 这行仍是代码
| A | B |
| --- | --- |
:rocket: $x^2$
```

未知语言保留内容。

```alula-example
**保留星号** <demo> | 文字
```

下面是一个空的 SQL 代码块，点击中间的空行可以开始输入。

```sql

```

## 发布流程

### 流程图

```mermaid
flowchart LR
  A[写作] --> B{校对通过}
  B -->|是| C[发布]
  B -->|否| A
```

### 时序图

```mermaid
sequenceDiagram
  作者->>编辑: 发送草稿
  编辑-->>作者: 返回校对意见
  作者->>编辑: 提交终稿
```

### 类图

```mermaid
classDiagram
  Draft --> Review
  Draft : String title
  Review : bool approved
```

### 状态图

```mermaid
stateDiagram-v2
  [*] --> Draft
  Draft --> Review
  Review --> Published
  Published --> [*]
```

### 实体关系图

```mermaid
erDiagram
  AUTHOR ||--o{ DRAFT : writes
  DRAFT ||--o{ REVIEW : receives
```

### 时间分布

```mermaid
pie
  "起草" : 35
  "校对" : 15
  "发布" : 5
```

### 发布日程

```mermaid
gantt
  dateFormat YYYY-MM-DD
  section 计划
  起草 :draft, 2026-12-15, 2d
  校对 :review, after draft, 1d
  发布 :publish, after review, 1d
```

### 另一种流程图写法

```flowchart
st=>start: 开始
check=>condition: 校对通过
edit=>operation: 修订
done=>end: 发布
st->check
check(yes)->done
check(no)->edit
edit->check
```

## 工时统计

共计 $35 + 15 + 5 = 55$ 分钟。写作占比为

$$
\frac{35}{55} \times 100\% \approx 63.6\%
$$

如果每天发布一篇，三天的累计用时为

```math
\sum_{i=1}^{3} 55 = 165
```

### 单篇各阶段用时

```vega-lite
{
  "data": {"values": [
    {"stage": "起草", "minutes": 35},
    {"stage": "校对", "minutes": 15},
    {"stage": "发布", "minutes": 5}
  ]},
  "mark": "bar",
  "encoding": {
    "x": {"field": "stage", "type": "nominal"},
    "y": {"field": "minutes", "type": "quantitative"}
  }
}
```

### 三日累计用时

```vega-lite
{
  "data": {"values": [{"day": "周一", "total": 55}, {"day": "周二", "total": 110}, {"day": "周三", "total": 165}]},
  "mark": "line",
  "encoding": {"x": {"field": "day"}, "y": {"field": "total"}}
}
```

### 各阶段用时与上次的差值

```vega-lite
{
  "data": {"values": [{"stage": "起草", "delta": -5}, {"stage": "校对", "delta": 2}, {"stage": "发布", "delta": 0}]},
  "mark": "point",
  "encoding": {"x": {"field": "stage"}, "y": {"field": "delta"}}
}
```

---

校对结束。回到文首可修改状态，或在这一行末尾继续输入。
