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

Anteil der Wörter mit richtigem Lemma in Prozent, der beste Wert ist fett:

| Sprache | udlex | UDPipe 2 | Stanza | spaCy lg | simplemma |
| --- | ---: | ---: | ---: | ---: | ---: |
| Arabisch `arb` | 95,28 | 95,25 | **95,50** | — | — |
| Katalanisch `cat` | 98,81 | **99,49** | 99,08 | 96,55 | 95,38 |
| Dänisch `dan` | 97,31 | **97,65** | 96,99 | 94,85 | 94,91 |
| Niederländisch `nld` | 95,99 | **96,48** | 95,50 | 91,34 | 91,11 |
| Englisch `eng` | 98,63 | **99,06** | 98,72 | 96,61 | 94,72 |
| Finnisch `fin` | **96,30** | 92,33 | 95,22 | 81,73 | 84,00 |
| Deutsch `deu` | **99,00** | 98,09 | 98,50 | 83,06 | 97,08 |
| Griechisch `ell` | **98,38** | 96,16 | 96,58 | 88,93 | 92,81 |
| Hindi `hin` | **98,87** | **98,87** | 96,84 | — | 95,24 |
| Italienisch `ita` | 98,25 | **98,92** | 98,35 | 97,47 | 95,20 |
| Japanisch `jpn` | 98,16 | **98,53** | 98,32 | — | — |
| Koreanisch `kor` | 93,23 | **94,39** | 94,16 | 87,10 | — |
| Polnisch `pol` | 98,32 | **98,41** | 97,33 | 93,74 | 94,76 |
| Rumänisch `ron` | **96,19** | 95,85 | 95,85 | 70,19 | 86,93 |
| Russisch `rus` | **97,66** | 97,58 | 96,69 | 85,86 | 93,25 |
| Slowenisch `slv` | 98,26 | **98,73** | 97,88 | 95,93 | 95,31 |
| Spanisch `spa` | 98,90 | 99,12 | **99,31** | 98,57 | 92,84 |
| Schwedisch `swe` | **98,36** | 97,89 | 98,01 | 91,74 | 94,21 |
| Türkisch `tur` | 93,62 | **94,73** | 93,64 | — | 91,16 |
| Ukrainisch `ukr` | 97,68 | **97,76** | 96,67 | 89,68 | 91,84 |

Das sind die 15 Sprachen, die alle fünf Systeme abdecken, und fünf große, die einigen davon
fehlen. Französisch und Portugiesisch fehlen, weil die anderen Systeme dort auf einer anderen
Baumbank geprüft wurden. In 12 dieser 20 Sprachen ist UDPipe 2 genauer als udlex, in 8 ist es
Stanza, meist um weniger als einen Prozentpunkt; beide sind neuronal.

Mittelwerte über alle Sprachen, die ein System mit udlex gemeinsam hat:

| System | Sprachen | System, % | udlex, % | udlex besser / schlechter, Sprachen |
| --- | ---: | ---: | ---: | ---: |
| UDPipe 2 | 77 | 94,48 | 96,03 | 45 / 29 |
| Stanza | 65 | 95,32 | 96,40 | 54 / 11 |
| Trankit | 46 | 91,32 | 96,71 | 41 / 5 |
| UDPipe 1 | 44 | 91,36 | 97,51 | 44 / 0 |
| simplemma | 33 | 90,75 | 97,25 | 33 / 0 |
| spaCy lg | 17 | 90,63 | 97,59 | 17 / 0 |
| spaCy sm | 17 | 89,55 | 97,59 | 17 / 0 |
| LemmaGen3 | 16 | 82,27 | 97,83 | 16 / 0 |
| spaCy trf | 7 | 93,98 | 98,37 | 7 / 0 |
| CoreNLP | 1 | 96,37 | 98,63 | 1 / 0 |

Vergleichen Sie Mittelwerte nur innerhalb einer Zeile, denn jede Zeile umfasst andere
Sprachen. Der Vorsprung vor UDPipe 2 stammt von wenigen Sprachen; der Median der Differenz
liegt nahe null. udlex, UDPipe, Stanza und Trankit haben aus denselben Baumbanken gelernt,
aus denen die Testdaten stammen. Die übrigen nutzen auch Wortlisten und Korpora mit
anderen Regeln für Lemmata, was ihre Werte senken kann: zum Beispiel die spaCy-Modelle für
Deutsch, Russisch und Ukrainisch.

[Genauigkeit jeder Sprache](docs/languages.md) ·
[Wie die Genauigkeit verglichen wurde](benchmarks/README.md#accuracy)

## Geschwindigkeit

Wörter pro Sekunde auf einem Kern eines AMD Ryzen 9 7950X, aus Python aufgerufen, mit
bereits geladenem Wörterbuch oder Modell. Jede Zeile umfasst die Sprachen, die beide Systeme
haben:

| System | Sprachen | System, Wörter/s | udlex, Wörter/s | udlex ist schneller | Speicher, MB: System / udlex |
| --- | ---: | ---: | ---: | ---: | ---: |
| LemmaGen3 | 17 | 4,1 Mio. | 4,8 Mio. | 1,1× | 22 / 33 |
| simplemma | 37 | 1,5 Mio. | 4,7 Mio. | 2,9× | 66 / 29 |
| spaCy sm | 20 | 27 Tsd. | 4,8 Mio. | 180× | 699 / 32 |
| spaCy lg | 20 | 25 Tsd. | 4,8 Mio. | 200× | 1516 / 32 |
| UDPipe 1 | 50 | 15 Tsd. | 4,6 Mio. | 260× | 125 / 29 |
| CoreNLP | 1 | 27 Tsd. | 8,3 Mio. | 310× | 251 / 34 |
| Stanza | 90 | 4,5 Tsd. | 3,5 Mio. | 840× | 1016 / 26 |
| spaCy trf | 8 | 278 | 5,2 Mio. | 20 Tsd.× | 1239 / 32 |
| Trankit | 53 | 74 | 4,4 Mio. | 54 Tsd.× | 2938 / 29 |

Alle außer LemmaGen3 und simplemma bestimmen in dieser Zeit auch die Wortarten. Auf einer
RTX 4090 schafft spaCy trf 20 Tsd. Wörter pro Sekunde, Stanza 16 Tsd. und Trankit 3,9 Tsd.
Die Geschwindigkeit von UDPipe 2 wurde nicht gemessen.

udlex 1.2.2 bekam Listen von 256 Wörtern aus einem Text, den es noch nicht gesehen hatte.
Im Median über 169 Sprachen liest es 5,2 Mio. Wörter pro Sekunde aus Python und 7,4 Mio.
aus Rust; wiederholt sich derselbe Text, sind es 19,5 Mio. und 35,7 Mio.

[Wie die Geschwindigkeit gemessen wurde](benchmarks/README.md#speed)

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

- [API](docs/api.md) für Python, Kommandozeile, Rust und C, auch zur Installation ohne Netz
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
