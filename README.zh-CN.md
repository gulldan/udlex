[English](README.md) · [Русский](README.ru.md) · **简体中文**

# udlex

**用 CPU 将单词还原为词典中的基本形式。** 给英语词典输入已分词的
`mice were running`，udlex 会返回 `mouse be run`。可以用它让搜索索引匹配同一个词的
不同形式，也可以统计某个词在语料库中出现的总次数。

Rust 引擎在本地查询由 Universal Dependencies 标注语料和开放词典编译而成的表，
相同输入会得到相同结果。可以通过 Python、命令行、Rust、C 或
[Go](https://github.com/gulldan/udlex-go) 调用。

[224 种语言和许可证](docs/languages.md) · [API](docs/api.md) · [评测方法](benchmarks/README.md) · [发布版本](https://github.com/gulldan/udlex/releases)

## 安装

需要 Python 3.11 或更高版本和 [uv](https://docs.astral.sh/uv/)。
在空目录中请先运行 `uv init --bare`。已有 uv 项目可直接运行以下命令。

引擎和词典分别安装。**英语词典仅限非商业用途。** 请先查看
[各语言的许可证](DICTIONARY_LICENSES.md)，也可以按下文示例使用自己的数据构建词典。

```sh
uv add udlex
uv add "udlex-dict-eng-nc @ https://github.com/gulldan/udlex/releases/download/v1.2.1/udlex_dict_eng_nc-1.2.1-py3-none-any.whl"
uv run udlex lemma -q eng mice were running
```

输出按输入顺序排列，每行一个词元。

```text
mouse
be
run
```

## 使用

```py
import udlex

lexicon = udlex.load("eng")
print(lexicon.lemmatize(["mice", "were", "running"]))
# ['mouse', 'be', 'run']
```

请先对文本分词。每个进程只需加载一次词典，多个线程可以共享。
构建搜索索引时，如果希望同一词形始终对应同一个键，请在建立索引和处理查询时
都向 `lemmatize` 传入 `context=False`。

## 语言

引擎发布在 PyPI 上。[1.2.1 版](CHANGELOG.md)使用
[v1.2.1 的词典](https://github.com/gulldan/udlex/releases/tag/v1.2.1)。
[语言表](docs/languages.md)列出 ISO 639-3 三字母代码、许可证、下载大小和准确率。

- `uv run udlex languages` 列出已安装的词典。
- `uv run udlex install --dry-run fin rus` 打印芬兰语和俄语词典的下载地址。
  使用 `uv add` 和 wheel 的地址将依赖写入 `uv.lock`。
- 在 uv 项目外，`udlex install <iso> ...` 使用 `uv pip` 或 pip 安装到当前环境。
  在项目内它会打印应执行的 `uv add` 命令，因为 `uv sync` 会移除未锁定的包。

<details>
<summary>支持的平台、包名和离线安装</summary>

预编译包支持 glibc 2.28 及更高版本的 Linux（x86_64、aarch64）、macOS
（arm64、x86_64）和 Windows（x86_64）。在其他平台上，如旧版 Linux 和 Alpine，
从源码构建需要 Rust 1.101 或更高版本。

提前下载 `udlex_dict_<iso>-1.2.1-py3-none-any.whl`，用 `uv add` 安装本地文件。
非商业包在语言代码后加 `_nc`。Python 和命令行会在 `udlex_bundle` 命名空间中查找词典。

`udlex-dict-<iso>-1.2.1-bundle.tar.gz`（非商业包在语言代码后加 `-nc`）
会解压到 `bundle/<iso>`。多个归档可解压到同一目录。未安装词典 wheel 时，
udlex 会读取 `./bundle`。也可以设置 `UDLEX_BUNDLE` 或调用 `udlex.load(directory, iso)`。

</details>

<details>
<summary>用本地文件构建包含两个词的词典</summary>

使用 `uv add udlex` 安装引擎即可，无需下载词典。将示例保存为 `quickstart.py`，
运行 `uv run quickstart.py`。表格每行包含一个词形及其词元，中间用制表符分隔。

```python
from pathlib import Path

import udlex

bundle = Path("example-bundle")
bundle.mkdir(exist_ok=True)
words = bundle / "lemmas.tsv"
words.write_text("cats\tcat\nmice\tmouse\n", encoding="utf-8")

udlex.build_lexicon(
    str(bundle / "eng"),
    train=None,
    dev=None,
    test=None,
    paradigms=[("example", str(words), False, False)],
    name="eng",
    language="English",
    iso639_3="eng",
)
lexicon = udlex.load(bundle, "eng")
print(lexicon.lemmatize(["cats", "mice", "unknown"]))
# ['cat', 'mouse', 'unknown']
```

```sh
uv run udlex --bundle example-bundle lemma -q eng cats mice
```

</details>

## 文档

以下文档为英文。[快速入门](docs/quickstart.md) · [Python、命令行和 C API](docs/api.md) · [自定义词条](docs/user-dictionary.md) · [构建词典](docs/building-dictionaries.md)

## 准确率

在 **103 种语言**的官方测试集上，udlex 的词元精确匹配率按语言等权平均为 **93.12%**。
评测使用 Universal Dependencies 2.19 中已分词的数据。基线方法直接原样返回输入。
[各语言的结果](dictionaries/catalog/evaluation.json)

| 语言数 | 评测方式 | udlex，宏平均 % | 原样复制，% |
| --- | --- | ---: | ---: |
| 103 | 官方测试集 | 93.12 | 58.41 |
| 109 | 二折估计（没有独立的测试集） | 85.67 | 57.54 |
| 12 | 没有标准词元：未测量 | — | — |

词典从训练集和开发集学习。对没有官方开发集的语言，开发集的替代方案是在第一次
测试评估后才引入的，这部分结果具有探索性。

<details>
<summary>在相同测试词上与十种词形还原工具比较</summary>

请只比较**同一行**中的两列准确率，因为每行的语言集合不同。
[评测方法](benchmarks/README.md#comparison-rules)说明了如何排查训练集与测试句的重叠。
spaCy 的五种语言因训练数据版本未知而无法检查。

| 系统 | 语言数 | 该系统，% | udlex，% |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 96.40 |
| UDPipe 2 | 77 | 94.48 | 96.03 |
| Trankit | 46 | 91.32 | 96.71 |
| UDPipe 1 | 44 | 91.36 | 97.51 |
| simplemma | 33 | 90.75 | 97.25 |
| spaCy sm | 17 | 89.55 | 97.59 |
| spaCy lg | 17 | 90.63 | 97.59 |
| spaCy trf | 7 | 93.98 | 98.37 |
| LemmaGen3 | 16 | 82.27 | 97.83 |
| CoreNLP | 1 | 96.37 | 98.63 |

udlex 在 65 种语言中的 54 种上领先 Stanza，在 77 种语言中的 45 种上领先 UDPipe 2。
与 UDPipe 2 差值的中位数接近零。udlex 平均领先约 1.5 个百分点，很大程度上归功于乌兹别克语等少数语言。
去掉乌兹别克语和扎尔语后，平均优势降到 0.8 个百分点。
在韩语上，两个系统都领先 udlex 约一个百分点。

</details>

## 速度与内存

**Python，udlex 1.1.1。** 下表是预先加载两个系统的词典后每个词的处理时间。
每行中的两个系统使用相同的语言集合。测试期间机器还在运行其他任务。

| 比较对象 | 语言数 | udlex，首遍 / 重复 | 其他系统，首遍 / 重复 |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0.42 / 0.10 µs | 0.75 / 0.16 µs |
| LemmaGen3 | 17 | 0.47 / 0.11 µs | 0.22 / 0.20 µs |

<details>
<summary>版本差异和 udlex 1.0.0 的历史吞吐量</summary>

udlex 会缓存最近的猜测。从 Python 调用时，1.1.0 首遍处理文本所需时间是
1.0.1 的 2.3 倍，重复处理时是 1.2 倍（212 种语言的几何平均，每批 256 个词）。
在 39 种语言上，1.1.1 所用时间分别为 1.1.0 的 91% 和 96%。

**下表使用 udlex 1.0.0 及其词典。** 测试采用已分词的 UD 2.19 测试句，
在 AMD Ryzen 9 7950X（16 核）和 RTX 4090 上运行。速度是各语言的中位数。
加速比是各语言单核速度之比的几何平均。并行速度取 16 个进程与 16 个线程中较高者，
神经网络系统使用一块 GPU。内存为相同语言集合中，单核进程加载模型和测试文本后的
常驻内存中位数。

| 系统 | 语言数 | 单核 词/秒 | udlex 快多少倍（Rust / Python） | 并行 词/秒 | 内存，MB（该系统 / Rust / Python） |
| --- | ---: | ---: | ---: | ---: | ---: |
| **udlex, Rust** | 169 | 54.4M | — | 759M | 6 |
| **udlex, Python** | 169 | 18.0M | — | 142M | 29 |
| simplemma | 37 | 6.6M | 5.4 / 2.2 | 57.8M | 81 / 32 / 55 |
| LemmaGen3 | 17 | 3.5M | 9.5 / 3.9 | 32.5M | 35 / 59 / 82 |
| CoreNLP | 1 | 27k | 1,965 / 696 | 336k | 251 / 25 / 47 |
| spaCy sm | 20 | 27k | 1,422 / 586 | 218k | 699 / 41 / 64 |
| spaCy lg | 20 | 25k | 1,568 / 646 | 165k | 1,516 / 41 / 64 |
| UDPipe 1 | 50 | 15k | 2,177 / 910 | 151k | 125 / 26 / 49 |
| Stanza | 90 | 4.5k | 8,160 / 3,447 | 16k (GPU) | 1,016 / 10 / 34 |
| spaCy trf | 8 | 278 | 143,271 / 55,319 | 20k (GPU) | 1,239 / 41 / 64 |
| Trankit | 53 | 74 | 433,457 / 186,480 | 3.9k (GPU) | 2,938 / 27 / 50 |

从 Rust 调用有查询表的词典，单核每秒可处理 620 万至 1.2 亿词。
169 个测速包中有 16 个只复制输入，最高可达每秒 8.58 亿词。
去掉它们后中位数为每秒 4590 万词。simplemma 只在格鲁吉亚语上更快，
比 Rust 快 1%，比 Python 快 30%。Python 绑定在 16 个线程上提速 1.46 倍，
在 16 个进程上提速 8.9 倍。未测量 UDPipe 2 的速度。结果取决于处理器和词的分布。

[生成的表格](benchmarks/generated/numbers.tex) · [计时记录](benchmarks/evidence/speed) · [表格生成方法与测试工具的限制](benchmarks/README.md)

</details>

## 局限

- **输入。** 需要预先分词。引擎不进行分句、分词或词性标注。
- **歧义。** 英语 *left* 的词元可以是 *leave* 或 *left*。`lemmatize` 最多看前后各两个词，
  `lemma` 不使用上下文。可用 `upos=` 指定词性来消除歧义。
- **未登录词。** 多数词典会根据词的字母推测词元，13 个包原样返回未登录词。
  在 Python 中使用 `use_rules=False`，或在命令行中传入 `--lookup-only`，可关闭猜测。
- **准确率差异。** 不同语言准确率从低于 50% 到接近 100%，许多估计基于小型语料库。
  使用前请查看[语言表](docs/languages.md)。
- **内存。** 一半的下载文件小于 0.4 MB。芬兰语下载文件为 392 MB，解压后占
  1005 MB，俄语占 275 MB，波兰语占 202 MB，塞尔维亚语占 155 MB。
  打开词典时会将整个文件读入共享文件缓存。内存不足时系统会回收部分缓存，查找可能变慢。

## 其他接口

- **Rust。** 运行 `cargo add udlex-rs`，解压词典后调用
  `let lexicon = udlex_rs::load("bundle", "eng")?;` 和
  `lexicon.lemma("mice", false)`。[Rust API](https://docs.rs/udlex-rs)
- **C。** [下载 Linux 或 macOS 预编译包](https://github.com/gulldan/udlex/releases/tag/v1.2.1)
  （`udlex-native-1.2.1-*.tar.gz`），或在仓库根目录运行
  `cargo build --locked --release --manifest-path rust/Cargo.toml -p udlex-capi`
  构建 `libudlex_capi`。[头文件](rust/capi/include/udlex.h) · [C API](docs/api.md#c-api)
- **Go。** [gulldan/udlex-go](https://github.com/gulldan/udlex-go)

## 许可证

引擎使用 [MIT](LICENSE) 许可证。各词典有各自的[来源和许可证](DICTIONARY_LICENSES.md)。
v1.2.1 的 224 个包中，185 个采用 CC BY-SA（184 个为 4.0 版，1 个为 3.0 版），
其余 39 个采用 CC BY-NC-SA 4.0，包括英语、捷克语、阿拉伯语和意大利语。
**名称以 `-nc` 结尾的包仅限非商业用途。**

每张表保留来源许可证。发布的词典没有使用语言模型标注的词元。`SOURCES.json`
列出了各来源的网址、版本、作者和许可证。分发词典时请遵守其许可证，并保留
`NOTICE` 和 `SOURCES.json`。

## 引用

[引用 udlex](CITATION.cff) · [参与贡献](CONTRIBUTING.md)
