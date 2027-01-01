[English](README.md) · [Русский](README.ru.md) · **简体中文** · [Español](README.es.md) · [日本語](README.ja.md) · [Deutsch](README.de.md)

# udlex

[![PyPI](https://img.shields.io/pypi/v/udlex)](https://pypi.org/project/udlex/) [![crates.io](https://img.shields.io/crates/v/udlex-rs)](https://crates.io/crates/udlex-rs) [![CI](https://github.com/gulldan/udlex/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gulldan/udlex/actions/workflows/ci.yml?query=branch%3Amain) [![MIT 许可证](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**udlex 是支持 224 种语言的快速词形还原工具。** 它把已分词文本中的每个词还原为词典形式：
`mice were running` 变为 `mouse be run`。可以让搜索匹配同一个词的各种变形，也可以在语料库中
把它们合并计数。udlex 在本地 CPU 上运行，相同的输入总是得到相同的结果。

## 安装

```sh
pip install udlex
udlex install eng
```

第二条命令下载英语词典。每种语言是一个单独的包，用[三字母代码](docs/languages.md)表示。
**英语词典仅限非商业用途**；许多其他语言的词典允许商业使用，见下文。

在 [uv](https://docs.astral.sh/uv/) 项目中，先运行 `uv add udlex` 和
`uv run udlex install eng`，再运行它打印出的 `uv add` 命令，这样词典会记录到 `uv.lock`。

需要 Python 3.11 或更高版本，不依赖其他 Python 包。预编译包支持 x86_64 和 ARM64 上的
Linux（glibc 2.28 或更高版本）与 macOS，以及 x86_64 上的 Windows。

## 使用

```py
import udlex

lexicon = udlex.load("eng")
print(lexicon.lemmatize(["The", "mice", "were", "running"]))
# ['the', 'mouse', 'be', 'run']
```

在命令行中：

```sh
udlex lemma -q eng mice were running
```

- 请先分词：udlex 接收的是词的列表。
- 词典只需加载一次，可由多个线程共享。
- 用于搜索索引时，请在建立索引和查询时都传入 `context=False`，使同一个词始终得到相同的词元。

## 语言和许可证

代码采用 MIT 许可证。每个词典沿用其数据来源的许可证。

| 词典许可证 | 语言 |
| --- | --- |
| CC BY-SA：允许商业使用 | 185 种，包括德语 `deu`、西班牙语 `spa`、法语 `fra`、葡萄牙语 `por`、俄语 `rus`、汉语 `cmn`、日语 `jpn`、韩语 `kor` 和土耳其语 `tur` |
| CC BY-NC-SA：**仅限非商业用途** | 39 种，包括英语 `eng`、意大利语 `ita`、波兰语 `pol`、荷兰语 `nld`、捷克语 `ces`、乌克兰语 `ukr`、阿拉伯语 `arb` 和印地语 `hin` |

[全部语言](docs/languages.md)及其准确率和下载大小 ·
[许可证详情](DICTIONARY_LICENSES.md)，包括部分来源的附加条件

如果没有所需的语言，或许可证不合适，可以用自己的词表[构建词典](docs/building-dictionaries.md)。

## 准确率

在 Universal Dependencies 2.19 的官方测试集上，udlex 对 **93.12%** 的词给出与标准答案完全一致的
词元（103 种语言的平均值）。如果所有词都原样返回，这一数字是 58.41%。

词元正确的词所占百分比，最佳结果以粗体显示：

| 语言 | udlex | UDPipe 2 | Stanza | spaCy lg | simplemma |
| --- | ---: | ---: | ---: | ---: | ---: |
| 阿拉伯语 `arb` | 95.28 | 95.25 | **95.50** | — | — |
| 加泰罗尼亚语 `cat` | 98.81 | **99.49** | 99.08 | 96.55 | 95.38 |
| 丹麦语 `dan` | 97.31 | **97.65** | 96.99 | 94.85 | 94.91 |
| 荷兰语 `nld` | 95.99 | **96.48** | 95.50 | 91.34 | 91.11 |
| 英语 `eng` | 98.63 | **99.06** | 98.72 | 96.61 | 94.72 |
| 芬兰语 `fin` | **96.30** | 92.33 | 95.22 | 81.73 | 84.00 |
| 德语 `deu` | **99.00** | 98.09 | 98.50 | 83.06 | 97.08 |
| 希腊语 `ell` | **98.38** | 96.16 | 96.58 | 88.93 | 92.81 |
| 印地语 `hin` | **98.87** | **98.87** | 96.84 | — | 95.24 |
| 意大利语 `ita` | 98.25 | **98.92** | 98.35 | 97.47 | 95.20 |
| 日语 `jpn` | 98.16 | **98.53** | 98.32 | — | — |
| 韩语 `kor` | 93.23 | **94.39** | 94.16 | 87.10 | — |
| 波兰语 `pol` | 98.32 | **98.41** | 97.33 | 93.74 | 94.76 |
| 罗马尼亚语 `ron` | **96.19** | 95.85 | 95.85 | 70.19 | 86.93 |
| 俄语 `rus` | **97.66** | 97.58 | 96.69 | 85.86 | 93.25 |
| 斯洛文尼亚语 `slv` | 98.26 | **98.73** | 97.88 | 95.93 | 95.31 |
| 西班牙语 `spa` | 98.90 | 99.12 | **99.31** | 98.57 | 92.84 |
| 瑞典语 `swe` | **98.36** | 97.89 | 98.01 | 91.74 | 94.21 |
| 土耳其语 `tur` | 93.62 | **94.73** | 93.64 | — | 91.16 |
| 乌克兰语 `ukr` | 97.68 | **97.76** | 96.67 | 89.68 | 91.84 |

表中是五个系统都支持的 15 种语言，以及其中部分系统不支持的五种大语言。未列出法语和葡萄牙语，因为其他
系统在这两种语言上使用的是另一个树库。在这 20 种语言中，UDPipe 2 在 12 种上比 udlex 更准确，Stanza 在
8 种上更准确，差距大多不到一个百分点；两者都是神经网络系统。

各系统与 udlex 共同支持的全部语言的平均值：

| 系统 | 语言数 | 该系统，% | udlex，% | udlex 更好 / 更差的语言数 |
| --- | ---: | ---: | ---: | ---: |
| UDPipe 2 | 77 | 94.48 | 96.03 | 45 / 29 |
| Stanza | 65 | 95.32 | 96.40 | 54 / 11 |
| Trankit | 46 | 91.32 | 96.71 | 41 / 5 |
| UDPipe 1 | 44 | 91.36 | 97.51 | 44 / 0 |
| simplemma | 33 | 90.75 | 97.25 | 33 / 0 |
| spaCy lg | 17 | 90.63 | 97.59 | 17 / 0 |
| spaCy sm | 17 | 89.55 | 97.59 | 17 / 0 |
| LemmaGen3 | 16 | 82.27 | 97.83 | 16 / 0 |
| spaCy trf | 7 | 93.98 | 98.37 | 7 / 0 |
| CoreNLP | 1 | 96.37 | 98.63 | 1 / 0 |

每行涵盖的语言不同，因此平均值只能在同一行内比较。相对 UDPipe 2 的领先来自少数语言，差值的中位数
接近零。udlex、UDPipe、Stanza 和 Trankit 的训练数据与测试集来自相同的树库。其他系统还使用词元规则
不同的词表和语料库，得分可能因此偏低，例如 spaCy 的德语、俄语和乌克兰语模型。

[每种语言的准确率](docs/languages.md) ·
[准确率的比较方法](benchmarks/README.md#accuracy)

## 速度

在 AMD Ryzen 9 7950X 的单个核心上，从 Python 调用时每秒处理的词数，词典或模型已加载。每行只包括双方都
支持的语言：

| 系统 | 语言数 | 该系统，词/秒 | udlex，词/秒 | udlex 快多少倍 | 内存，MB：该系统 / udlex |
| --- | ---: | ---: | ---: | ---: | ---: |
| LemmaGen3 | 17 | 4.1M | 4.8M | 1.1× | 22 / 33 |
| simplemma | 37 | 1.5M | 4.7M | 2.9× | 66 / 29 |
| spaCy sm | 20 | 27k | 4.8M | 180× | 699 / 32 |
| spaCy lg | 20 | 25k | 4.8M | 200× | 1516 / 32 |
| UDPipe 1 | 50 | 15k | 4.6M | 260× | 125 / 29 |
| CoreNLP | 1 | 27k | 8.3M | 310× | 251 / 34 |
| Stanza | 90 | 4.5k | 3.5M | 840× | 1016 / 26 |
| spaCy trf | 8 | 278 | 5.2M | 20k× | 1239 / 32 |
| Trankit | 53 | 74 | 4.4M | 54k× | 2938 / 29 |

M 表示百万，k 表示千。除 LemmaGen3 和 simplemma 外，其他系统在这段时间里还会标注词性。在 RTX 4090
上，spaCy trf 每秒处理 20k 词，Stanza 16k，Trankit 3.9k。未测量 UDPipe 2 的速度。

测试时，udlex 1.2.2 每次处理 256 个词，文本是它从未见过的。169 种语言的中位数为：从 Python 每秒 5.2M
词，从 Rust 每秒 7.4M 词；同一文本再次出现时分别为 19.5M 和 35.7M。

[速度的测量方法](benchmarks/README.md#speed)

## 局限

- **只处理词。** udlex 不分词、不分句，也不标注词性。
- **有歧义的词。** 对于英语 *left* 这样的词，`lemmatize` 最多参考前后各两个词，仍可能选错词元。
  如果已知词性，请用 `upos=` 传入。
- **未知词。** 多数词典根据字母推测词元。向 `load` 传入 `use_rules=False`，未知词会原样返回。
- **准确率不均。** 从不到 40% 到接近 100% 不等，许多估计基于小型语料库。请在[语言表](docs/languages.md)
  中查看您的语言。

## Rust、Go 和 C

| 语言 | 包 | 安装 |
| --- | --- | --- |
| Python | [udlex](https://pypi.org/project/udlex/) | `pip install udlex` |
| Rust | [udlex-rs](https://crates.io/crates/udlex-rs) | `cargo add udlex-rs` |
| Go | [udlex-go](https://github.com/gulldan/udlex-go) | `go get github.com/gulldan/udlex-go` |
| C | [libudlex_capi](docs/api.md#c-api) | [Linux 或 macOS 归档](https://github.com/gulldan/udlex/releases/latest) |

四者使用相同的版本号和相同的词典。

## 文档

以下文档为英文：

- [API](docs/api.md)：Python、命令行、Rust 和 C，包括离线安装
- [修改个别词的结果](docs/user-dictionary.md)
- [构建词典](docs/building-dictionaries.md)
- [更新日志](CHANGELOG.md)

## 可信与支持

发布版本由 GitHub Actions 从本仓库构建。PyPI 显示每个文件的[来源证明](https://pypi.org/project/udlex/#files)，
GitHub 上的发布版本不可更改，并附有 SHA-256 校验和。

[提问或报告错误](https://github.com/gulldan/udlex/issues) ·
[报告安全漏洞](SECURITY.md) ·
[参与贡献](CONTRIBUTING.md) ·
[引用 udlex](CITATION.cff)
