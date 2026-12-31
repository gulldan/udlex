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

同じテスト単語でのほかのレンマタイザーの結果：

| システム | 言語数 | システム、% | udlex、% |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95.32 | 96.40 |
| UDPipe 2 | 77 | 94.48 | 96.03 |
| spaCy lg | 17 | 90.63 | 97.59 |
| simplemma | 33 | 90.75 | 97.25 |

行ごとに対象の言語が異なるため、比較は同じ行の中だけで行ってください。UDPipe 2 に対する差は
少数の言語によるもので、差の中央値はほぼゼロです。韓国語では Stanza と UDPipe 2 のほうが
約 1 ポイント高い精度です。
[全 10 システムと評価方法](docs/benchmarks.md)

## 速度

辞書を読み込んだ状態で、Python から呼び出したときの 1 単語あたりの時間です（udlex 1.1.1 で測定）。

| 比較対象 | 言語数 | udlex、初回 / 繰り返し | 相手のシステム、初回 / 繰り返し |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0.42 / 0.10 µs | 0.75 / 0.16 µs |
| LemmaGen3 | 17 | 0.47 / 0.11 µs | 0.22 / 0.20 µs |

[スループット、メモリ、ニューラルシステム](docs/benchmarks.md)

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

- [クイックスタート](docs/quickstart.md)（オフラインでのインストールを含む）
- [API](docs/api.md)（Python、コマンドライン、Rust、C）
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
