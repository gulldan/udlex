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

其他词形还原工具在相同测试词上的结果：

| 系统 | 语言数 | 该系统，% | udlex，% |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 96.40 |
| UDPipe 2 | 77 | 94.48 | 96.03 |
| spaCy lg | 17 | 90.63 | 97.59 |
| simplemma | 33 | 90.75 | 97.25 |

每行涵盖的语言不同，因此只能在同一行内比较。相对 UDPipe 2 的领先来自少数语言，差值的中位数接近零。
在韩语上，Stanza 和 UDPipe 2 约高一个百分点。
[全部十个系统和评测方法](docs/benchmarks.md)

## 速度

已加载词典时，从 Python 调用处理每个词的时间，使用 udlex 1.1.1 测得：

| 比较对象 | 语言数 | udlex，首遍 / 重复 | 其他系统，首遍 / 重复 |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0.42 / 0.10 µs | 0.75 / 0.16 µs |
| LemmaGen3 | 17 | 0.47 / 0.11 µs | 0.22 / 0.20 µs |

[吞吐量、内存和神经网络系统](docs/benchmarks.md)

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

- [快速入门](docs/quickstart.md)，包括离线安装
- [API](docs/api.md)：Python、命令行、Rust 和 C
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
