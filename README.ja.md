[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · **日本語** · [Deutsch](README.de.md)

# udlex

[![PyPI](https://img.shields.io/pypi/v/udlex)](https://pypi.org/project/udlex/) [![crates.io](https://img.shields.io/crates/v/udlex-rs)](https://crates.io/crates/udlex-rs) [![CI](https://github.com/gulldan/udlex/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gulldan/udlex/actions/workflows/ci.yml?query=branch%3Amain) [![MIT ライセンス](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**udlex は 224 言語に対応した高速なレンマタイザーです。** 単語に分割されたテキストの各単語を
辞書の見出し語に変換します。たとえば `猫 が 魚 を 食べ た` は `猫 が 魚 を 食べる た` に
なります。検索で単語の活用形をまとめて見つけたり、コーパスでまとめて数えたりできます。
CPU だけでローカルに動作し、同じ入力には必ず同じ結果を返します。

## インストール

```sh
pip install udlex
udlex install jpn
```

2 行目のコマンドは日本語の辞書をダウンロードします。言語ごとに別のパッケージになっており、
[3 文字のコード](docs/languages.md)で指定します。日本語の辞書は商用利用できます。
**英語の辞書は非商用利用に限られます。**

[uv](https://docs.astral.sh/uv/) のプロジェクトでは、`uv add udlex` と
`uv run udlex install jpn` を実行し、続けて表示される `uv add` コマンドを実行してください。
辞書が `uv.lock` に記録されます。

Python 3.11 以降が必要で、ほかの Python パッケージは不要です。ビルド済みパッケージは、x86_64 と
ARM64 の Linux（glibc 2.28 以降）と macOS、および x86_64 の Windows 向けにあります。

## 使い方

```py
import udlex

lexicon = udlex.load("jpn")
print(lexicon.lemmatize(["猫", "が", "魚", "を", "食べ", "た"]))
# ['猫', 'が', '魚', 'を', '食べる', 'た']
```

コマンドラインから使う場合：

```sh
udlex lemma -q jpn 猫 が 魚 を 食べ た
```

- 先にテキストを単語に分割してください。udlex は単語のリストを受け取ります。
- 辞書は一度だけ読み込み、スレッド間で共有してください。
- 検索インデックスに使う場合は、索引の作成時と検索時の両方で `context=False` を渡してください。
  同じ単語が常に同じ見出し語になります。

## 言語とライセンス

コードは MIT ライセンスです。各辞書には、元になったデータのライセンスが適用されます。

| 辞書のライセンス | 言語 |
| --- | --- |
| CC BY-SA：商用利用可 | 185 言語。ドイツ語 `deu`、スペイン語 `spa`、フランス語 `fra`、ポルトガル語 `por`、ロシア語 `rus`、中国語 `cmn`、日本語 `jpn`、韓国語 `kor`、トルコ語 `tur` など |
| CC BY-NC-SA：**非商用利用のみ** | 39 言語。英語 `eng`、イタリア語 `ita`、ポーランド語 `pol`、オランダ語 `nld`、チェコ語 `ces`、ウクライナ語 `ukr`、アラビア語 `arb`、ヒンディー語 `hin` など |

[全言語の一覧](docs/languages.md)（精度とダウンロードサイズ） ·
[ライセンスの詳細](DICTIONARY_LICENSES.md)（一部のデータの追加条件を含む）

必要な言語がない場合やライセンスが合わない場合は、手持ちの単語リストから
[辞書を作成](docs/building-dictionaries.md)できます。

## 精度

Universal Dependencies 2.19 の公式テストセットで、udlex は **93.12%** の単語について正解と完全に
一致する見出し語を返します（103 言語の平均）。すべての単語をそのまま返した場合は 58.41% です。

見出し語が正しい単語の割合（%、最も高い値は太字）：

| 言語 | udlex | UDPipe 2 | Stanza | spaCy lg | simplemma |
| --- | ---: | ---: | ---: | ---: | ---: |
| アラビア語 `arb` | 95.28 | 95.25 | **95.50** | — | — |
| カタルーニャ語 `cat` | 98.81 | **99.49** | 99.08 | 96.55 | 95.38 |
| デンマーク語 `dan` | 97.31 | **97.65** | 96.99 | 94.85 | 94.91 |
| オランダ語 `nld` | 95.99 | **96.48** | 95.50 | 91.34 | 91.11 |
| 英語 `eng` | 98.63 | **99.06** | 98.72 | 96.61 | 94.72 |
| フィンランド語 `fin` | **96.30** | 92.33 | 95.22 | 81.73 | 84.00 |
| ドイツ語 `deu` | **99.00** | 98.09 | 98.50 | 83.06 | 97.08 |
| ギリシャ語 `ell` | **98.38** | 96.16 | 96.58 | 88.93 | 92.81 |
| ヒンディー語 `hin` | **98.87** | **98.87** | 96.84 | — | 95.24 |
| イタリア語 `ita` | 98.25 | **98.92** | 98.35 | 97.47 | 95.20 |
| 日本語 `jpn` | 98.16 | **98.53** | 98.32 | — | — |
| 韓国語 `kor` | 93.23 | **94.39** | 94.16 | 87.10 | — |
| ポーランド語 `pol` | 98.32 | **98.41** | 97.33 | 93.74 | 94.76 |
| ルーマニア語 `ron` | **96.19** | 95.85 | 95.85 | 70.19 | 86.93 |
| ロシア語 `rus` | **97.66** | 97.58 | 96.69 | 85.86 | 93.25 |
| スロベニア語 `slv` | 98.26 | **98.73** | 97.88 | 95.93 | 95.31 |
| スペイン語 `spa` | 98.90 | 99.12 | **99.31** | 98.57 | 92.84 |
| スウェーデン語 `swe` | **98.36** | 97.89 | 98.01 | 91.74 | 94.21 |
| トルコ語 `tur` | 93.62 | **94.73** | 93.64 | — | 91.16 |
| ウクライナ語 `ukr` | 97.68 | **97.76** | 96.67 | 89.68 | 91.84 |

5 つのシステムすべてが対応する 15 言語と、一部のシステムが対応していない主要な 5 言語です。
フランス語とポルトガル語は、ほかのシステムが別のツリーバンクで評価されているため含めていません。
この 20 言語のうち、UDPipe 2 は 12 言語、Stanza は 8 言語で udlex より高い精度ですが、差はほとんどが
1 ポイント未満です。どちらもニューラルネットワークを使います。

各システムと udlex がともに対応する全言語の平均：

| システム | 言語数 | システム、% | udlex、% | udlex が上 / 下の言語数 |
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

行ごとに対象の言語が異なるため、平均の比較は同じ行の中だけで行ってください。UDPipe 2 に対する差は
少数の言語によるもので、差の中央値はほぼゼロです。udlex、UDPipe、Stanza、Trankit は、テストセットと
同じツリーバンクで学習しています。ほかのシステムは、見出し語の決め方が異なる単語リストやコーパスも
使っているため、値が低くなることがあります。たとえば spaCy のドイツ語、ロシア語、ウクライナ語のモデルです。

[全言語の精度](docs/languages.md) ·
[精度の比較方法](benchmarks/README.md#accuracy)

## 速度

AMD Ryzen 9 7950X の 1 コアで Python から呼び出したときの、1 秒あたりの単語数です。辞書やモデルは
読み込み済みです。各行は、両方のシステムが対応する言語だけを対象にしています。

| システム | 言語数 | システム、語/秒 | udlex、語/秒 | udlex の速さ | メモリ、MB：システム / udlex |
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

M は 100 万、k は 1000 です。LemmaGen3 と simplemma 以外は、この時間で品詞の付与も行います。
RTX 4090 では、spaCy trf が毎秒 20k 単語、Stanza が 16k、Trankit が 3.9k です。UDPipe 2 の速度は
測定していません。

udlex 1.2.2 には、初めて読むテキストを 256 単語ずつ渡しました。169 言語の中央値は、Python から
毎秒 5.2M 単語、Rust から 7.4M 単語です。同じテキストを繰り返すと、19.5M と 35.7M になります。

[速度の測定方法](benchmarks/README.md#speed)

## 制限

- **単語のみ。** udlex は単語や文への分割も、品詞の付与も行いません。
- **あいまいな単語。** 英語の *left* のような単語では、`lemmatize` は前後 2 単語までを参照しますが、
  見出し語を誤ることもあります。品詞がわかっている場合は `upos=` で渡してください。
- **未知の単語。** 多くの辞書は文字から見出し語を推測します。`load` に `use_rules=False` を渡すと、
  未知の単語はそのまま返ります。
- **精度のばらつき。** 40% 未満からほぼ 100% まで幅があり、小さなコーパスに基づく推定も多くあります。
  使う言語の精度を[一覧表](docs/languages.md)で確認してください。

## Rust、Go、C

| 言語 | パッケージ | インストール |
| --- | --- | --- |
| Python | [udlex](https://pypi.org/project/udlex/) | `pip install udlex` |
| Rust | [udlex-rs](https://crates.io/crates/udlex-rs) | `cargo add udlex-rs` |
| Go | [udlex-go](https://github.com/gulldan/udlex-go) | `go get github.com/gulldan/udlex-go` |
| C | [libudlex_capi](docs/api.md#c-api) | [Linux / macOS 用アーカイブ](https://github.com/gulldan/udlex/releases/latest) |

4 つとも同じバージョン番号で、同じ辞書を読み込みます。

## ドキュメント

以下は英語です。

- [API](docs/api.md)（Python、コマンドライン、Rust、C、オフラインでのインストール）
- [個々の単語の結果を修正する](docs/user-dictionary.md)
- [辞書を作成する](docs/building-dictionaries.md)
- [変更履歴](CHANGELOG.md)

## 信頼性とサポート

リリースは GitHub Actions がこのリポジトリからビルドします。PyPI では各ファイルの
[来歴](https://pypi.org/project/udlex/#files)を確認できます。GitHub のリリースは公開後に変更できず、
SHA-256 チェックサムが付いています。

[質問と不具合の報告](https://github.com/gulldan/udlex/issues) ·
[脆弱性の報告](SECURITY.md) ·
[開発に参加する](CONTRIBUTING.md) ·
[udlex を引用する](CITATION.cff)
