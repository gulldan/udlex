[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [日本語](README.ja.md) · **Deutsch**

# udlex

[![PyPI](https://img.shields.io/pypi/v/udlex)](https://pypi.org/project/udlex/) [![crates.io](https://img.shields.io/crates/v/udlex-rs)](https://crates.io/crates/udlex-rs) [![CI](https://github.com/gulldan/udlex/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gulldan/udlex/actions/workflows/ci.yml?query=branch%3Amain) [![MIT-Lizenz](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**udlex ist ein schneller Lemmatisierer für 224 Sprachen.** Er führt jedes Wort eines in
Wörter zerlegten Textes auf seine Grundform zurück: Aus `Die Mäuse liefen schnell` wird
`der Maus laufen schnell`. So findet eine Suche alle Formen eines Wortes, und in einem
Korpus lassen sie sich gemeinsam zählen. udlex läuft lokal auf der CPU und liefert für
dieselbe Eingabe immer dasselbe Ergebnis.

## Installation

```sh
pip install udlex
udlex install deu
```

Der zweite Befehl lädt das deutsche Wörterbuch herunter. Jede Sprache ist ein eigenes Paket
und wird mit ihrem [dreibuchstabigen Code](docs/languages.md) angegeben. Die Lizenz des
deutschen Wörterbuchs erlaubt kommerzielle Nutzung; seine Quelle nennt
[zusätzliche Bedingungen](DICTIONARY_LICENSES.md). **Das englische Wörterbuch ist nur für
nichtkommerzielle Nutzung.**

In einem [uv](https://docs.astral.sh/uv/)-Projekt führen Sie `uv add udlex` und
`uv run udlex install deu` aus und danach den angezeigten Befehl `uv add`, damit das
Wörterbuch in `uv.lock` steht.

udlex braucht Python 3.11 oder neuer und keine weiteren Python-Pakete. Fertige Pakete gibt
es für Linux (ab glibc 2.28) und macOS auf x86_64 und ARM64 sowie für Windows auf x86_64.

## Verwendung

```py
import udlex

lexicon = udlex.load("deu")
print(lexicon.lemmatize(["Die", "Mäuse", "liefen", "schnell"]))
# ['der', 'Maus', 'laufen', 'schnell']
```

Auf der Kommandozeile:

```sh
udlex lemma -q deu Die Mäuse liefen schnell
```

- Zerlegen Sie den Text zuerst in Wörter: udlex erwartet eine Liste von Wörtern.
- Laden Sie ein Wörterbuch einmal und nutzen Sie es in allen Threads.
- Übergeben Sie für einen Suchindex `context=False`, beim Indexieren und beim Suchen, damit
  ein Wort immer dasselbe Lemma erhält.

## Sprachen und Lizenzen

Der Code steht unter der MIT-Lizenz. Für jedes Wörterbuch gilt die Lizenz seiner Quellen.

| Lizenz des Wörterbuchs | Sprachen |
| --- | --- |
| CC BY-SA: kommerzielle Nutzung erlaubt | 185, darunter Deutsch `deu`, Spanisch `spa`, Französisch `fra`, Portugiesisch `por`, Russisch `rus`, Chinesisch `cmn`, Japanisch `jpn`, Koreanisch `kor` und Türkisch `tur` |
| CC BY-NC-SA: **nur nichtkommerzielle Nutzung** | 39, darunter Englisch `eng`, Italienisch `ita`, Polnisch `pol`, Niederländisch `nld`, Tschechisch `ces`, Ukrainisch `ukr`, Arabisch `arb` und Hindi `hin` |

[Alle Sprachen](docs/languages.md) mit Genauigkeit und Downloadgröße ·
[Einzelheiten zu den Lizenzen](DICTIONARY_LICENSES.md), auch zu Zusatzbedingungen einiger
Quellen

Fehlt Ihre Sprache oder passt die Lizenz nicht, können Sie aus einer eigenen Wortliste
[ein Wörterbuch bauen](docs/building-dictionaries.md).

## Genauigkeit

Auf den offiziellen Testdaten von Universal Dependencies 2.19 liefert udlex für **93,12 %**
der Wörter genau das Referenzlemma, gemittelt über 103 Sprachen. Ließe man jedes Wort
unverändert, wären es 58,41 %.

Dieselben Testwörter mit anderen Lemmatisierern:

| System | Sprachen | System, % | udlex, % |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95,32 | 96,40 |
| UDPipe 2 | 77 | 94,48 | 96,03 |
| spaCy lg | 17 | 90,63 | 97,59 |
| simplemma | 33 | 90,75 | 97,25 |

Vergleichen Sie nur innerhalb einer Zeile, denn jede Zeile umfasst andere Sprachen. Der
Vorsprung vor UDPipe 2 stammt von wenigen Sprachen; der Median der Differenz liegt nahe
null. Im Koreanischen sind Stanza und UDPipe 2 etwa einen Prozentpunkt besser.
[Alle zehn Systeme und die Methode](docs/benchmarks.md)

## Geschwindigkeit

Zeit pro Wort aus Python bei geladenen Wörterbüchern, gemessen mit udlex 1.1.1:

| Verglichen mit | Sprachen | udlex, erster / wiederholter Durchlauf | Anderes System, erster / wiederholter Durchlauf |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0,42 / 0,10 µs | 0,75 / 0,16 µs |
| LemmaGen3 | 17 | 0,47 / 0,11 µs | 0,22 / 0,20 µs |

[Durchsatz, Speicher und neuronale Systeme](docs/benchmarks.md)

## Einschränkungen

- **Nur Wörter.** udlex zerlegt keinen Text in Wörter oder Sätze und bestimmt keine
  Wortarten.
- **Mehrdeutige Wörter.** Bei einem Wort wie *weise* berücksichtigt `lemmatize` höchstens zwei
  Wörter auf jeder Seite und kann trotzdem das falsche Lemma wählen. Ist die Wortart
  bekannt, übergeben Sie sie mit `upos=`.
- **Unbekannte Wörter.** Die meisten Wörterbücher erraten das Lemma aus den Buchstaben. Mit
  `use_rules=False` in `load` kommen unbekannte Wörter unverändert zurück.
- **Ungleiche Genauigkeit.** Sie reicht von unter 40 % bis fast 100 %, und viele Schätzungen
  beruhen auf kleinen Korpora. Prüfen Sie Ihre Sprache in der [Tabelle](docs/languages.md).

## Rust, Go und C

| Sprache | Paket | Installation |
| --- | --- | --- |
| Python | [udlex](https://pypi.org/project/udlex/) | `pip install udlex` |
| Rust | [udlex-rs](https://crates.io/crates/udlex-rs) | `cargo add udlex-rs` |
| Go | [udlex-go](https://github.com/gulldan/udlex-go) | `go get github.com/gulldan/udlex-go` |
| C | [libudlex_capi](docs/api.md#c-api) | [Archiv für Linux oder macOS](https://github.com/gulldan/udlex/releases/latest) |

Alle vier tragen dieselbe Versionsnummer und lesen dieselben Wörterbücher.

## Dokumentation

Auf Englisch:

- [Schnellstart](docs/quickstart.md), auch zur Installation ohne Netz
- [API](docs/api.md) für Python, Kommandozeile, Rust und C
- [Einzelne Wörter korrigieren](docs/user-dictionary.md)
- [Ein Wörterbuch bauen](docs/building-dictionaries.md)
- [Änderungen](CHANGELOG.md)

## Vertrauen und Hilfe

GitHub Actions baut die Releases aus diesem Repository. PyPI zeigt die
[Herkunft](https://pypi.org/project/udlex/#files) jeder Datei, und die Releases auf GitHub
sind nach der Veröffentlichung unveränderlich und enthalten SHA-256-Prüfsummen.

[Frage stellen oder Fehler melden](https://github.com/gulldan/udlex/issues) ·
[Sicherheitslücke melden](SECURITY.md) ·
[Mitarbeiten](CONTRIBUTING.md) ·
[udlex zitieren](CITATION.cff)
