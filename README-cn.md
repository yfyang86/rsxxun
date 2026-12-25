# xxun

> **关于本仓库。** 这是 [xxun](https://crates.io/crates/xxun) 项目相应的源代码。开发记录和测量工具（`Sprints/`、`problems/`、`harness/`、`benchmarks/`、`scripts/`、`tools/` 等）单独保存，不在本仓库中。构建、测试和使用 xxun 所需的一切都在这里。

xxun 用纯 Rust 批量转换旧版和现代 Office 文档：

- `doc→docx`、`xls→xlsx`、`ppt→pptx`
- `doc/docx/xls/ppt/pptx→pdf`
- `doc/docx/ppt/pptx→markdown(+媒体)`

无需 LibreOffice、Java、OCR 或 LLM。转换后的文档逐字节保留图片。电子表格和演示文稿也支持转为 Markdown，使用 `md --ir-mode`。实验性支持 WPS 自有格式（`.wps`、`.et`、`.dps`）和 OpenDocument（`.odt`、`.ods`、`.odp`）。

名称来自许逊（许旌阳，239–374），四大天师之一，以“点石成金”传说闻名；“un”代表非结构化数据。

当前版本：**0.7.0**。详见 [发布说明](RELEASE_NOTES.md) 和 [变更日志](CHANGELOG.md)。

## 两种模式

xxun 有两类引擎，三种选择方式：

| 选择 | 行为 | 适用场景 |
|---|---|---|
| 默认 | 给出人期望的结果；引擎拒绝的文件由内置引擎挽救，并标注 `salvaged` | 大多数场景 |
| `--fast-mode` | 追求吞吐量和有界内存，内容优先，布局可能丢失 | 大量文档的快速处理 |
| `--accurate-mode` | 保留布局；无法忠实保留的文件直接失败 | 每个文件都必须保真，或运行必须停止 |

叙事型引擎（wordcraft、gridcraft、deckcraft）保留形状、表格和图形的位置与格式；内置引擎（office_oxide、rxls、anydoc、排版 PDF）保留内容，速度最快。

`md` 有独立模式 `--ir-mode`。

### 各格式默认行为

- **Word `docx`**：wordcraft 读取，保留节尺寸和方向、文本框锚点、格式、脚注、页眉、域、合并单元格、单元格内表格、标题编号、批注和重建目录。wordcraft 拒绝的文件由内置引擎挽救。
- **`docx --fast-mode`**：只保留文本、表格、图片和注释；无页面布局，文本框内联，域变纯文本。
- **`docx --accurate-mode`**：与默认相同，但 wordcraft 拒绝的文件直接失败。
- **工作簿 `xlsx`**：gridcraft 读取值、类型、公式、字体、填充、边框、数字格式、合并单元格、列宽、行高、隐藏工作表、验证、定义名称，并附加批注、单元格图片、超链接、冻结窗格、自动筛选、条件格式和页面设置。图表不携带。
- **`xlsx --fast-mode`**：使用内置引擎，保留值、公式、部分格式、图片和超链接；无批注、条件格式或自动筛选，格式保真较低。
- **`xlsx --accurate-mode`**：与默认相同，但 gridcraft 拒绝的工作簿直接失败。
- **演示文稿 `pptx`**：deckcraft 读取，保留链接、表格、组合、渐变、图片和演讲者备注；图表保持为图片。被拒绝的演示文稿由宽松读取器挽救，保留内容但不保留布局。
- **`pptx --accurate-mode`**：与默认相同，但 deckcraft 拒绝的演示文稿直接失败。
- **文档 `pdf`**：wordcraft 按文档自身页面排版，保留节、页眉页脚、字体、表格、目录和可选文本；缺失字体用替代字体并注明。拒绝的文件改为排版。
- **`pdf --fast-mode`（文档）**：进程内 typst 引擎重新排版，A4，吞吐量高，页面不保证与原文一致。
- **工作簿 `pdf`**：gridcraft 按应用程序方式逐表打印，保留列宽、填充、边框、数字格式、合并单元格、分页、页眉页脚；支持 CJK 字形嵌入，公式无存储结果时先计算。
- **`pdf --fast-mode`（工作簿）**：每个工作表排版为一个长表格，保留所有值，但无列宽、填充、数字格式或页面设置。
- **演示文稿 `pdf`**：deckcraft 按 PowerPoint 外观逐页渲染，图片在可选文本层下，默认 `--pdf-dpi 150`；隐藏幻灯片跳过，备注不渲染。
- **`pdf --fast-mode`（演示文稿）**：内容级页面，每张可见幻灯片一页，内容流动，文件小、速度快。
- **`md`**：所有格式一个读取器，输出文本、标题、列表、表格和媒体；Word 丢失节编号和部分表格结构，工作簿不显示公式，演示文稿无幻灯片边界。
- **`md --ir-mode`**：从统一 IR 派生 Markdown，并旁写 JSON。Word 保留节编号、列表标签、合并单元格、批注、脚注和目录锚点；工作簿保留每行、单元格地址和公式，并显示计算结果；演示文稿每张幻灯片一节，包含图片、按阅读顺序的形状和演讲者备注。读取器无法打开时回退到默认读取器。

### Markdown IR 选项

- `--md-comments inline`（默认）：批注作为引用放在锚定段落之后。
- `--md-comments end`：所有批注放到文件末尾。
- `--md-comments off`：Markdown 不含批注，JSON 保留。
- `--dpi N`（默认 96）：演示文稿幻灯片图片分辨率；`0` 不写图片。

### 运行选项

- `--profile single`：单文件、单线程、严格限制，适合调试。
- `--profile safe`：两线程、小分块、严格模式，适合不可信输入。
- `--profile balanced`（默认）：线程数为核心数（最多 8），4 GB 预算。
- `--profile fast`：所有核心、更大分块、8 GB 预算，适合可信语料。
- `--nthread`、`--mem-limit`：直接设置线程和内存预算。
- `--force`：输出已存在时仍重新转换；默认跳过，便于中断后恢复。
- `--input-file FILE`：从文件读取输入列表，每行一个路径。
- `-v`、`-vv`、`-vvv`、`--log-file`、`--log-level`：控制日志详细程度。

## 构建

```sh
cargo build --release
# 二进制：target/release/xxun
```

需要 Rust ≥ 1.95（edition 2024）。首次构建会从 GitHub 获取精确模式引擎（deckcraft、wordcraft、gridcraft 及共享库），各自固定到一个提交；后续构建可离线。无运行时依赖；系统字体会自动选取。转换 CJK 文档的服务器应安装 Noto CJK、Source Han 或文泉驿字体。

从 crates.io 安装：

```sh
cargo install --locked xxun
```

从检出安装：

```sh
cargo install --path .
```

xxun 对上游 crate 的修改以自有名称 fork 到 `crates/`，例如 `xxun-docbin`、`xxun-rtf`、`xxun-ppt`、`xxun-deck-pdf`、`xxun-typst-pdf`、`xxun-sheet-pdf`、`xxun-fonts`。每个 fork 含 `UPSTREAM.md`、`OURS.diff` 和 `LOCAL-CHANGES.md`。

## 快速开始

```sh
xxun docx letters/  -o out/                        # .doc → .docx
xxun docx memo.rtf  -o out/                        # .rtf → .docx
xxun xlsx ledgers/  -o out/                        # .xls → .xlsx
xxun pptx decks/    -o out/                        # .ppt → .pptx
xxun pdf  docs/     -o out/pdf                     # 文档 → PDF，按原页面
xxun pdf  docs/     -o out/pdf --fast-mode         # 文档 → PDF，快速重排
xxun md   reports/  -o out/md --media-path out/media
xxun md   ledgers/  -o out/md --ir-mode
xxun md   decks/    -o out/md --ir-mode

xxun docx letters/  -o out/ --fast-mode
xxun docx letters/  -o out/ --accurate-mode
xxun xlsx ledgers/  -o out/ --accurate-mode
xxun pptx decks/    -o out/ --accurate-mode
xxun pdf  decks/    -o out/pdf
xxun pdf  decks/    -o out/pdf --fast-mode
xxun pdf  ledgers/  -o out/pdf
xxun pdf  ledgers/  -o out/pdf --fast-mode

xxun pdf  logo.svg chart.svgz -o out/pdf
xxun pdf  report.svg -o out/pdf --outside-pictures
```

输入可以是文件或目录（递归遍历）。`--input-file` 接受每行一个路径的清单，支持 `#` 注释，相对路径相对于清单所在目录解析。完整标志参考见 `xxun --help`。

**RTF**：`.rtf` 可走 `docx`、`pdf` 和 `md --ir-mode`，保留标题、列表、表格、图片、脚注、批注、链接、页眉页脚。表格单元格内的表格不保留为表格，但保留文本。`--fast-mode` 下 `pdf` 和 `md` 用内置引擎读 RTF，但不生成 `.docx`。

**绘图**：`xxun pdf` 接受按名称给出的 `.svg`/`.svgz`，形状保持矢量，文本保持文本。文件夹遍历不会拾取绘图。每个绘图在独立进程中读取，限时 20 秒（`XXUN_VECTOR_SECONDS`）。默认不读取绘图自身文件夹外的图片，除非给出 `--outside-pictures`。

**非西文代码页旧文件**：若中文、日文、韩文、俄文等旧文件输出为 `ÖÐÎÄ` 之类，使用 `--codepage gbk`（或 `big5`、`shift_jis`、`euc-kr`、`1251` 等）。详见 [docs/encodings.md](docs/encodings.md)。

目录遍历接受 `.doc`、`.docx`、`.rtf`、`.xls`、`.ppt`、`.pptx`、`.pps`、`.pot`、`.wps`、`.et`、`.dps`、`.ods`、`.odt`、`.odp`；`pdf` 下也接受，其中 `.xls` 变为工作表 PDF；`--ir-mode` 下还接受 `.xlsx`、`.xlsm`、`.xlsb`、`.ods`。按名称给出的工作簿都会被读取。

文件按字节内容识别，不仅按扩展名。已经是目标格式的文件会逐字节复制并注明 `copied as it is`。跨家族文件会跳过并说明真实类型。PDF 不是 `md` 的输入。

**WPS Office（实验性）**：`.wps`、`.et`、`.dps` 分别按 `.doc`、`.xls`、`.ppt` 处理；`WpsCustomData`、`ETExtData` 等自有流不读取。

**OpenDocument（实验性）**：
- `.ods`：读取每个工作表、带类型的值、合并单元格；公式写为存储结果，无结果则为空白并计数；字体、填充、边框、图片、图表省略；数字格式仅保留日期、时间、百分比、货币。
- `.odt`：按 Word 方式读取样式、列表、表格和图片，由 wordcraft 按文档页面排版。
- `.odp`：按绘制方式读取幻灯片，保留文本框、图片、形状、组合、表格和演讲者备注；母版背景、动画、切换、图表和渐变不携带。隐藏页面不打印。

## 保真度要点

### 快速模式

- **xls → xlsx**：值和类型、公式、字体/填充/边框、数字格式、合并单元格、列宽行高、隐藏工作表、数据验证、定义名称、图片重新锚定。图表、条件格式、批注不携带；EMF/WMF、组合图片及两个内置引擎都不接受的文件会失败。
- **ppt → pptx**：deckcraft 重建定位形状，组合保持组合，渐变和图案填充延续，图片逐字节写入，演讲者备注保留，链接保留在文字上。图表或嵌入工作表保持为图片，其数字在 `md --ir-mode` 中。表格保留行列、合并单元格、文本、填充和边框。deckcraft 拒绝的演示文稿由 office_oxide 宽松读取，保留内容但不保留布局，标注 `salvaged`。
- **doc → docx**：只保留文本、表格、图片和注释；节属性缺失，尺寸和方向丢失，文本框内联，域变纯文本。
- **pdf**：文档由进程内 typst 引擎排版；EMF/WMF 图片跳过并注明。演示文稿渲染为内容级页面。
- **md**：GitHub 风格 Markdown，媒体逐字节提取。

### IR 模式

文档读入统一 IR，Markdown 从中派生，JSON 写在 `<stem>.json`，包含 `source` 和 `ir`。每个块有 id，文本携带粗体、斜体、删除线、下划线、颜色、大小、字体、基线等提示；表格保留跨度和表头行；列表项保留源标签；无法携带的内容列在 `ir.losses`。

- **Word**：保留节编号、列表标签、目录书签、堆叠表头、跨行合并单元格、脚注、批注、数学、页眉页脚、图片题注。批注为带作者的引用，可用 `--md-comments end/both/off` 控制。Markdown 无法计数的列表标签保留为项目符号文本。页眉页脚在文件末尾，页码写作 `{PAGE}`。
- **演示文稿**：每张幻灯片一节，图片在前，然后按阅读顺序的形状、表格、图表数据、演讲者备注；母版和布局文本在文件末尾。隐藏幻灯片标注 `(hidden)`。JSON 保留每个块的框架、文本提示、形状填充和线条、幻灯片尺寸和布局。
- **工作簿**：每个工作簿一个文件，每个工作表一节；工作表以带列字母和行号的网格呈现，每个值有地址，公式以 `$=...$` 或 `\[=...\]` 显示。空行、批注、图片、隐藏行列、隐藏工作表、定义名称都会处理；样式、列宽、合并范围、冻结窗格、验证、条件格式、打印设置只在 JSON 中。

尚未携带：形状绘制的图表；`.xls` 读取器不导入批注、图片、超链接或图表，共享公式每表展开最多 262,144 个；`.ppt` 不读取批注、动画或切换。每个文件第一行 HTML 注释列出未携带内容。

### 大工作表与日志

工作簿逐行写入：单元格在工作线程上分批渲染为 Markdown 和 JSON，由一个写入器按顺序写入，在途批次数量有界；内存上升时批次变小，行不丢弃。输出与 `--nthread` 无关。一百万行三列约 5 秒读取、1 秒写入，读取器内存约 2.1 GB。

日志级别：`error`、`warn`、`info`、`debug`、`trace`。`--log-file FILE` 写入从 `--log-level` 起的所有事件。`.timing.csv` 保存文件注释和耗时报告。

### 精确模式

对照 Word、PowerPoint、Excel 自身生成的文件，以及 Apache POI 语料和 python-docx、python-pptx、openpyxl 评分。举例而言，在一个更大的私有测试集上：

- **ppt → pptx**：与默认相同的 deckcraft 读取器；默认挽救的，精确模式拒绝。
- **doc/docx → pdf**：wordcraft 按文档自身页面排版，嵌入字体子集、链接和标题大纲；对照 LibreOffice PDF，页面尺寸和页数正确，墨迹位置约 91% 一致（排版 PDF 为 45%）。隐藏文本和修订删除不显示，批注不绘制。差距：含表格的列会被加宽；奇偶/首页不同页眉部分错误。
- **演示文稿 → pdf**：每个可见幻灯片一页，按 PowerPoint 布局，图片在可选文本层下；默认 150 dpi 每页约 0.4 MB；隐藏幻灯片跳过，备注不渲染。
- **doc → docx**：保留节尺寸方向、文本框锚点、脚注、页眉、域、合并单元格跨度和单元格边框；目录重建；批注保留文本、作者和位置，但不保留覆盖范围、日期和回复。差距：Word 6/95 表格会散开。
- **工作簿 → pdf**：gridcraft 打印路径保留打印区域、缩放、分页、页眉页脚、网格线；`.xls` 页面设置由 xxun 读取。对照 LibreOffice Calc PDF，91% 页面尺寸正确、82% 文件页数正确（排版 PDF 为 57% 和 36%）。CJK、西里尔、希腊文使用机器字体嵌入字形；拉丁文本按工作簿字体度量绘制。差距：每种文字每工作簿一个字体面；`.xls` 图表不导入；PDF 文本提取时相邻单元格词可能连在一起。
- **xls → xlsx**：对照 LibreOffice 的 `.xlsx`，保留 97% 填充单元格、99.6% 带边框单元格、99% 字体大小、99.3% 值、83% 公式，以及 LibreOffice 找到的全部批注、超链接、冻结窗格、自动筛选和条件格式。整个 POI 语料 4.3 秒，内置引擎 36 秒。不携带图表和图表工作表、组合形状内图片、数据条、色阶、图标集。共享公式每表最多展开 262,144 个。Excel 5.0/95 由内置引擎转换。

## 测试

```sh
cargo test        # 222 个测试：单元、夹具转换、CLI 行为、每种模式
cargo test -p xxun-docbin              # .doc 读取器（237）
cargo test -p xxun-rtf --features doc  # RTF 读取器（175）
cargo test -p xxun-ppt                 # .ppt 读取器（66）
cargo test -p xxun-deck-pdf            # 演示文稿 PDF 写入器（22）
cargo test -p gridcraft-pdf            # 工作簿 PDF 写入器（57）
cargo test -p xxun-typst-pdf           # typst PDF 导出器（2）
cargo test -p xxun-fonts               # 字体名称和度量（11）
python3 harness/same_outputs.py --help # 两个构建是否输出相同？
```

`tests/fixtures/` 包含合成的 docx、xlsx、pptx 夹具，以及从 Apache POI 测试数据 vendored 的真实旧版二进制文件（Apache-2.0，见 `tests/fixtures/LEGACY.md`）。

测试框架：

```sh
python3 harness/run.py --work /tmp/xxun-harness --real tests/fixtures/doc
python3 harness/report.py /tmp/xxun-harness/results.json --gate harness/baseline.json
```

它生成已知内容的合成语料，让 LibreOffice 保存为 Word/Excel/PowerPoint 97-2003，在每条路径上转换并用不共享代码的读取器评分；门禁在保留内容少于上次接受值时失败。计划和记录在 `Sprints/` 下。

## 基准测试

真实语料包括 522 个真实 `.doc`/`.docx`（专利披露、IPO 备案、电厂维护包）、Apache POI 旧版演示文稿和 78 个生成的多页文档；热运行，`/usr/bin/time` 计墙钟，进程树峰值 RSS 每 0.5 秒采样，输出由独立读取器验证。环境为 Apple Silicon 20 核和 Linux x86-64。

Word 行（`.doc → .docx`、文档 → PDF）在内置引擎上测量，即当前 `--fast-mode`。默认排版 PDF 在单页文档上约慢 2.8 倍，在很长文档上更快。

| 运行 | 时间 | 结果 |
|---|---|---|
| 100 个真实 `.doc` → `.docx`（8T） | 1.13 秒 | 0 失败 · 0.36 GB RSS |
| 120 个真实文档 → Markdown（8T） | 0.32 秒 | 0 失败 · 0.21 GB RSS |
| 120 个真实文档 → PDF（8T） | 12.0 秒 | 0 失败 · 893 页 · 1.86 GB |
| 600 个混合文档 → PDF（12T） | 32.9 秒 | 9,227 页 · 预算保持 |
| 600 个小文档 → PDF（12T） | 0.43 秒 | ~1,400 文件/秒 |

内存预算压力（48 × 45 MB 文档 + 552 个小文档，20 线程）：

| `--mem-limit` | 墙钟 | E2E P99 | 峰值树 RSS |
|---|---|---|---|
| 16 GB | 76.9 秒 | 68.3 秒 | 2.6 GB |
| 32 GB | 36.1 秒 | 31.6 秒 | 5.1 GB |
| 64 GB | 20.5 秒 | 17.0 秒 | 8.9 GB |
| 128 GB | 15.8 秒 | 15.2 秒 | 9.1 GB |

64 GB 是该工作负载的拐点。600 文档 PDF 运行输出 33,264 页、7220 万字符、1110 万词、282 MB PDF，最高 2,105 页/秒（128 GB）。

Linux x86-64（taskset 20 核）：Apache POI 语料上 360 个 `.xls`、115 个 `.ppt` 转换，拒绝仅按设计（加密、损坏、外来载荷）；600 个小文档 → PDF 用时 0.43 秒，约 1,400 文件/秒，在此路径上比 Apple Silicon 主机快约 2.5 倍。小文档吞吐量约在 1,400 文件/秒饱和；预留限制并发而非精确字节，对抗性负载下预期最多约 15% 超出。

精确模式在 Apache POI 语料上（Apple Silicon，8 线程，默认设置）：

| 运行 | 快速模式 | 精确模式 |
|---|---|---|
| 147 个 `.ppt` → PDF（150 dpi） | 132 转换 · 0.33 秒 · 0.84 GB RSS | 120 转换 · 9.5 秒 · 2.6 GB RSS · 903 页，358 MB |
| 418 个 `.xls` → `.xlsx` | 407 转换 · 24.3 秒 · 0.57 GB RSS | 391 转换 · 1.4 秒 · 0.56 GB RSS（当前默认：409 转换，18 个挽救） |
| 159 个 `.doc` → `.docx` | 153 转换 · 0.19 秒 | 149 转换 · 0.24 秒 |
| 147 个 `.ppt` → `.pptx` | 133 转换（11 挽救）· 0.14 秒 | 122 转换 · 0.17 秒 |

渲染幻灯片是重步骤：每个工作者的内存随 `--pdf-dpi` 平方增长，高分辨率时应降低 `--nthread`。

## 后记

项目本来想取名Midas，在加入中国元素后，特别寻找到了中国版本的点石成金xxun。读音是/ˈkrɔːsʌn/。项目除了benchmark外，做了大量兼容测试，但文档编辑器的编辑问题繁多，所以现在也只是一个坎坎和libreoffice比较可用的状态。这里需要感谢一众开源项目的贡献，在代码里面都能看到，不在赘述。

## 许可证

版权所有 2026 Yifan Yang。根据 **Apache 许可证 2.0 版**授权，见 [LICENSE](LICENSE)。
