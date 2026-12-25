# udlex

[English](README.md) · [Русский](README.ru.md) · **简体中文**

udlex 是一个基于词典的词形还原工具。它在由 Universal Dependencies 树库和开放词典
学习得到的编译表中查找每个词；多数词典包还会按字母构成猜测未登录词。核心用 Rust
编写；本包提供 Python 绑定和命令行，同一核心也可以编译成 C 库。它不使用神经网络：
不需要 GPU，结果是确定的。

## 安装

使用 [uv](https://docs.astral.sh/uv/) 把引擎和词典加入项目：

```sh
uv add udlex
uv add "udlex-dict-eng-nc @ https://github.com/gulldan/udlex/releases/download/v1.1.0/udlex_dict_eng_nc-1.1.0-py3-none-any.whl"
uv run udlex lemma eng mice were running
```

需要 Python 3.11 或更高版本。已为 glibc 2.28 或更高版本的 Linux（x86_64、
aarch64）、macOS（arm64、x86_64）和 Windows（x86_64）构建 wheel。在其他平台（包括
较旧的 Linux 和 Alpine）上 uv 会从源码构建，需要 Rust 1.101 或更高版本。

引擎发布在 PyPI 上，词典不在。每种语言是
[v1.1.0 发布版](https://github.com/gulldan/udlex/releases/tag/v1.1.0)中的一个独立
wheel，用 wheel 地址执行 `uv add` 会像普通依赖一样把它写入 `uv.lock`。
`uv run udlex install --dry-run fin rus` 打印任意语言的地址。
`udlex install <iso> ...` 用 `uv pip`（没有 uv 时用 pip）把它们装进当前环境；在 uv
项目中它会打印对应的 `uv add` 命令，因为 `uv sync` 会删除锁文件中没有的包。

wheel 的文件名是 `udlex_dict_<iso>-1.1.0-py3-none-any.whl`，[非商业](#许可证)包
（例如英语）在代码后加 `_nc`。它们安装到 `udlex_bundle` 命名空间，`udlex.load`
和命令行会自动找到。每个包也以 `udlex-dict-<iso>-1.1.0-bundle.tar.gz`（`-nc`
同理）发布，解压后得到 `bundle/<iso>`。多个归档可以解压到同一位置；没有安装词典
wheel 时 udlex 读取 `./bundle`，也可以用 `UDLEX_BUNDLE` 指定目录，或调用
`udlex.load(directory, iso)`。

## 使用

```py
import udlex

lexicon = udlex.load("eng")  # 每个进程加载一次；可在多线程间共享
print(lexicon.lemmatize(["The", "mice", "were", "running"]))
```

输入是一组词（token）：udlex 不做分词。语言用 ISO 639-3 代码表示。命令行：

```sh
uv run udlex lemma eng mice were running
uv run udlex languages
```

### 无需下载即可试用

下面的例子用一张 `词形<TAB>词元` 表构建一个只有两个词的词典并运行。保存为
`quickstart.py`，然后运行 `uv run quickstart.py`。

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

## 文档

文档为英文：

- [快速入门](docs/quickstart.md)
- [API：Python、命令行、C](docs/api.md)
- [语言与准确率](docs/languages.md)
- [用户词典](docs/user-dictionary.md)
- [构建词典](docs/building-dictionaries.md)

## 语言

v1.1.0 发布版包含 224 种语言的词典，每种语言一个包。[语言表](docs/languages.md)
列出每个包的许可证、评测方式和准确率。

## 准确率

在 Universal Dependencies 2.19 的标准词元上按精确匹配计算
（[`evaluation.json`](dictionaries/catalog/evaluation.json)）。*原样复制* 指把每个
词原样返回。

| 语言数 | 评测方式 | udlex，宏平均 % | 原样复制，% |
| --- | --- | ---: | ---: |
| 103 | 官方测试集 | 92.35 | 58.41 |
| 109 | 二折估计（没有独立的测试集） | 82.31 | 57.54 |
| 12 | 没有标准词元：未测量 | — | — |

与其他词形还原工具在相同测试词上的比较（来自
[`benchmarks/generated/numbers.tex`](benchmarks/generated/numbers.tex)）。每一行
只在两个系统都覆盖的语言上取平均，并去掉了对方模型见过我们测试句子的语言，因此
各行之间不可比较。

| 系统 | 语言数 | 该系统，% | udlex，% |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 95.79 |
| UDPipe 2 | 77 | 94.48 | 95.45 |
| Trankit | 46 | 91.32 | 96.19 |
| UDPipe 1 | 44 | 91.36 | 97.02 |
| simplemma | 33 | 90.75 | 96.88 |
| spaCy sm | 17 | 89.55 | 97.04 |
| spaCy lg | 17 | 90.63 | 97.04 |
| spaCy trf | 7 | 93.98 | 98.22 |
| LemmaGen3 | 16 | 82.27 | 97.58 |
| CoreNLP | 1 | 96.37 | 98.47 |

平均来看，udlex 高于所有这些系统，包括能看到整句的神经网络模型。它比 Stanza 高 0.5 个
百分点，在 65 种语言中的 42 种领先。与 UDPipe 2 相比，中位数语言上两者持平，77 种语言中
有 41 种 UDPipe 2 更好；平均高 1.0 个百分点来自少数语言，首先是乌兹别克语，去掉乌兹别克语
和扎尔语（Zaar）后为 0.3 个。落后最多的是韩语，比两者都低 5 个百分点。词典包从训练集和开发集学习。

## 速度与内存

以下数字是 udlex 1.0.0 及其词典包的结果。udlex 1.1.0 以时间换取准确率：从 Python
调用时，处理未见过的文本所用时间是 1.0.1 的 2.3 倍，处理刚见过的文本是 1.2 倍，因为它
会记住最近的猜测（212 种语言的几何平均，每批 256 个词）。udlex 1.1.1 所用时间是 1.1.0 的
0.91 和 0.96（39 种语言）。双方词典都预先加载时，udlex 1.1.1 第一遍处理文本每个词用
0.42 µs，之后各遍 0.10 µs；simplemma 为 0.75 µs 和 0.16 µs（37 种共有语言）。LemmaGen3
处理新文本更快，重复处理更慢：0.22 µs 和 0.20 µs，而 udlex 在它的 17 种语言上为 0.47 µs 和
0.11 µs。1.1.1 的时间是在机器同时运行其他任务时测得的。

所有系统都在同一台机器（AMD Ryzen 9 7950X，16 核，RTX 4090）上，用各系统支持的
全部语言的 UD 2.19 已分词测试句测速。速度是各语言的中位数。“udlex 快多少倍”是
在该系统测过的语言上，从 Rust 和从 Python 调用的 udlex 单核速度与其之比的几何
平均。“并行”取 16 进程与 16 线程中较好者，神经系统为一块 GPU。“内存”是单核进程
载入模型和测试文本后的常驻内存：先是该系统的中位数，再是从 Rust 和从 Python 调用
的 udlex 在相同语言上的中位数。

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

从 Rust 调用时，udlex 单核每秒处理 620 万到 1.2 亿词，因语言而异。169 个测速的
词典包中有 16 个只复制输入：它们最高达 8.58 亿词，去掉它们后中位数为 4590 万。
最快的其他系统 simplemma 只在格鲁吉亚语上更快：比从 Rust 调用的 udlex 快 1%，比从
Python 调用的快 30%。Python 绑定在 16 线程上提速 1.46 倍，在 16 进程上提速 8.9 倍。
UDPipe 2 未测速。数字取决于 CPU 和词分布。数值取自
[`numbers.tex`](benchmarks/generated/numbers.tex)，原始记录见
[`benchmarks/evidence/speed`](benchmarks/evidence/speed)。

## 局限

- **输入是词，输出是词元。** 没有分词器、分句器或词性标注器，请先切分文本。
- **上下文很少。** 对于有多个可能词元的词形（如英语 *left*：*leave* 或 *left*），
  `lemmatize` 最多只看前后各两个词，`lemma` 则完全不看。传入 `upos=` 时由给定的
  词性决定；传入 `context=False` 时同一词形总是得到同一个词元。
- **未登录词** 按其字母猜测，依据是从树库和词典的词中学到的规律，前提是该包学过。
  224 个包中有 13 个没有学过，会原样返回未登录词。传入 `use_rules=False`（命令行为
  `--lookup-only`）可关闭猜测。
- **准确率因语言而异**，从接近 100 % 到不足 50 %；使用前请查看
  [语言表](docs/languages.md)。109 种没有独立测试集的语言的准确率是二折估计，
  多数基于小树库，另有 12 种语言完全没有标准词元。
- **少数词典很大。** 半数下载文件小于 0.4 MB，但芬兰语为 392 MB，在磁盘上占
  1005 MB；俄语占 275 MB，波兰语占 202 MB，塞尔维亚语占 155 MB。打开词典时会读取
  全部内容。这部分内存是文件缓存：多个进程共享它，内存不足时系统会收回缓存，查找
  随之变慢。语言表列出每个下载文件的大小。
- **部分数字带有探索性。** 对没有官方开发集的语言，开发集的替代方案是在第一次
  测试评估之后才引入的。
- **没有语言模型标注的词元。** 发布的词典不包含由语言模型标注的词元；每个包在
  `SOURCES.json` 中列出其来源。
- **非商业树库。** 39 个包（包括英语、捷克语、阿拉伯语和意大利语）学习自采用
  非商业许可证的树库，只能用于非商业用途。

## 其他接口

- **Rust**：运行 `cargo add udlex-rs`，用
  `let lexicon = udlex_rs::load("bundle", "eng")?;` 打开解压后的
  `-bundle.tar.gz`，再调用 `lexicon.lemma("mice", false)`；见
  [docs.rs](https://docs.rs/udlex-rs)。
- **C 库**：`cargo build --locked --release --manifest-path rust/Cargo.toml -p udlex-capi`
  构建 `libudlex_capi`，头文件为 [`rust/capi/include/udlex.h`](rust/capi/include/udlex.h)；
  [v1.1.1 发布版](https://github.com/gulldan/udlex/releases/tag/v1.1.1)提供 Linux 和
  macOS 的预编译包（`udlex-native-1.1.1-*.tar.gz`）；见 [C API](docs/api.md#c-api)。
- **Go**：[gulldan/udlex-go](https://github.com/gulldan/udlex-go)。

## 许可证

代码采用 [MIT](LICENSE) 许可证。

每个词典包有自己的许可证，由其来源决定：v1.1.0 中有 185 个包采用 CC BY-SA
（184 个为 4.0 版，1 个为 3.0 版），39 个采用 CC BY-NC-SA 4.0。
名称以 `-nc` 结尾的包仅限非商业用途。包内每张表保留其来源的许可证，`SOURCES.json`
像 spaCy 的 `meta.json` 一样列出每个来源的 URL、版本、作者和许可证。分发词典时请
保留其 `NOTICE` 和 `SOURCES.json` 并遵守其许可证。全部来源和包许可证见
[DICTIONARY_LICENSES.md](DICTIONARY_LICENSES.md)。

## 引用

见 [CITATION.cff](CITATION.cff)。参与贡献：[CONTRIBUTING.md](CONTRIBUTING.md)。
