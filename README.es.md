[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-CN.md) · **Español** · [日本語](README.ja.md) · [Deutsch](README.de.md)

# udlex

[![PyPI](https://img.shields.io/pypi/v/udlex)](https://pypi.org/project/udlex/) [![crates.io](https://img.shields.io/crates/v/udlex-rs)](https://crates.io/crates/udlex-rs) [![CI](https://github.com/gulldan/udlex/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/gulldan/udlex/actions/workflows/ci.yml?query=branch%3Amain) [![Licencia MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**udlex es un lematizador rápido para 224 idiomas.** Convierte cada palabra de un texto
ya separado en palabras en su forma de diccionario: `Los ratones corrían` pasa a ser
`el ratón correr`. Sirve para que una búsqueda encuentre todas las formas de una palabra
o para contarlas juntas en un corpus. Funciona en local, en la CPU, y siempre da el mismo
resultado para la misma entrada.

## Instalación

```sh
pip install udlex
udlex install spa
```

La segunda orden descarga el diccionario de español. Cada idioma es un paquete aparte y se
indica con su [código de tres letras](docs/languages.md). El diccionario de español permite
el uso comercial. **El de inglés es solo para uso no comercial.**

En un proyecto de [uv](https://docs.astral.sh/uv/), ejecuta `uv add udlex` y
`uv run udlex install spa`, y después la orden `uv add` que aparece en pantalla, para que
el diccionario quede registrado en `uv.lock`.

udlex necesita Python 3.11 o posterior y ningún otro paquete de Python. Hay paquetes
compilados para Linux (glibc 2.28 o posterior) y macOS en x86_64 y ARM64, y para Windows en
x86_64.

## Uso

```py
import udlex

lexicon = udlex.load("spa")
print(lexicon.lemmatize(["Los", "ratones", "corrían"]))
# ['el', 'ratón', 'correr']
```

Desde la línea de órdenes:

```sh
udlex lemma -q spa Los ratones corrían
```

- Separa antes el texto en palabras: udlex recibe una lista de palabras.
- Carga el diccionario una sola vez y compártelo entre hilos.
- Para un índice de búsqueda, pasa `context=False` tanto al indexar como al consultar, para
  que cada palabra reciba siempre el mismo lema.

## Idiomas y licencias

El código tiene licencia MIT. Cada diccionario tiene la licencia de sus fuentes.

| Licencia del diccionario | Idiomas |
| --- | --- |
| CC BY-SA: uso comercial permitido | 185, entre ellos alemán `deu`, español `spa`, francés `fra`, portugués `por`, ruso `rus`, chino `cmn`, japonés `jpn`, coreano `kor` y turco `tur` |
| CC BY-NC-SA: **solo uso no comercial** | 39, entre ellos inglés `eng`, italiano `ita`, polaco `pol`, neerlandés `nld`, checo `ces`, ucraniano `ukr`, árabe `arb` e hindi `hin` |

[Todos los idiomas](docs/languages.md), con su exactitud y tamaño de descarga ·
[Detalles de las licencias](DICTIONARY_LICENSES.md), incluidas las condiciones adicionales
de algunas fuentes

Si falta tu idioma o la licencia no te sirve, [crea un diccionario](docs/building-dictionaries.md)
a partir de tu propia lista de palabras.

## Exactitud

En los conjuntos de prueba oficiales de Universal Dependencies 2.19, udlex devuelve el lema
de referencia exacto para el **93,12 %** de las palabras, de media en 103 idiomas. Dejar
todas las palabras sin cambios daría un 58,41 %.

Porcentaje de palabras con el lema correcto; el mejor resultado, en negrita:

| Idioma | udlex | UDPipe 2 | Stanza | spaCy lg | simplemma |
| --- | ---: | ---: | ---: | ---: | ---: |
| Árabe `arb` | 95,28 | 95,25 | **95,50** | — | — |
| Catalán `cat` | 98,81 | **99,49** | 99,08 | 96,55 | 95,38 |
| Danés `dan` | 97,31 | **97,65** | 96,99 | 94,85 | 94,91 |
| Neerlandés `nld` | 95,99 | **96,48** | 95,50 | 91,34 | 91,11 |
| Inglés `eng` | 98,63 | **99,06** | 98,72 | 96,61 | 94,72 |
| Finés `fin` | **96,30** | 92,33 | 95,22 | 81,73 | 84,00 |
| Alemán `deu` | **99,00** | 98,09 | 98,50 | 83,06 | 97,08 |
| Griego `ell` | **98,38** | 96,16 | 96,58 | 88,93 | 92,81 |
| Hindi `hin` | **98,87** | **98,87** | 96,84 | — | 95,24 |
| Italiano `ita` | 98,25 | **98,92** | 98,35 | 97,47 | 95,20 |
| Japonés `jpn` | 98,16 | **98,53** | 98,32 | — | — |
| Coreano `kor` | 93,23 | **94,39** | 94,16 | 87,10 | — |
| Polaco `pol` | 98,32 | **98,41** | 97,33 | 93,74 | 94,76 |
| Rumano `ron` | **96,19** | 95,85 | 95,85 | 70,19 | 86,93 |
| Ruso `rus` | **97,66** | 97,58 | 96,69 | 85,86 | 93,25 |
| Esloveno `slv` | 98,26 | **98,73** | 97,88 | 95,93 | 95,31 |
| Español `spa` | 98,90 | 99,12 | **99,31** | 98,57 | 92,84 |
| Sueco `swe` | **98,36** | 97,89 | 98,01 | 91,74 | 94,21 |
| Turco `tur` | 93,62 | **94,73** | 93,64 | — | 91,16 |
| Ucraniano `ukr` | 97,68 | **97,76** | 96,67 | 89,68 | 91,84 |

Son los 15 idiomas que cubren los cinco sistemas y cinco grandes que faltan en algunos de
ellos. No aparecen el francés ni el portugués porque los demás sistemas se evaluaron ahí con
otro corpus. De estos 20 idiomas, UDPipe 2 es más exacto que udlex en 12 y Stanza en 8, casi
siempre por menos de un punto; ambos son neuronales.

Medias de todos los idiomas que cada sistema comparte con udlex:

| Sistema | Idiomas | Sistema, % | udlex, % | udlex mejor / peor, idiomas |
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

Compara las medias solo dentro de cada fila, porque cada una abarca idiomas distintos. La
ventaja sobre UDPipe 2 viene de unos pocos idiomas; la mediana de la diferencia es casi
cero. udlex, UDPipe, Stanza y Trankit aprendieron de los mismos corpus de los que salen las
pruebas. Los demás usan también listas de palabras y corpus con otras reglas para los
lemas, lo que puede bajar su resultado: por ejemplo, los modelos de spaCy para alemán, ruso
y ucraniano.

[Exactitud de cada idioma](docs/languages.md) ·
[Cómo se comparó la exactitud](benchmarks/README.md#accuracy)

## Velocidad

Palabras por segundo en un núcleo de un AMD Ryzen 9 7950X, desde Python y con el
diccionario o el modelo ya cargado. Cada fila abarca los idiomas que ambos sistemas tienen:

| Sistema | Idiomas | Sistema, palabras/s | udlex, palabras/s | udlex es más rápido | Memoria, MB: sistema / udlex |
| --- | ---: | ---: | ---: | ---: | ---: |
| LemmaGen3 | 17 | 4,1 M | 4,8 M | 1,1× | 22 / 33 |
| simplemma | 37 | 1,5 M | 4,7 M | 2,9× | 66 / 29 |
| spaCy sm | 20 | 27 mil | 4,8 M | 180× | 699 / 32 |
| spaCy lg | 20 | 25 mil | 4,8 M | 200× | 1516 / 32 |
| UDPipe 1 | 50 | 15 mil | 4,6 M | 260× | 125 / 29 |
| CoreNLP | 1 | 27 mil | 8,3 M | 310× | 251 / 34 |
| Stanza | 90 | 4,5 mil | 3,5 M | 840× | 1016 / 26 |
| spaCy trf | 8 | 278 | 5,2 M | 20 mil× | 1239 / 32 |
| Trankit | 53 | 74 | 4,4 M | 54 mil× | 2938 / 29 |

M es un millón. Todos menos LemmaGen3 y simplemma etiquetan además las categorías
gramaticales en ese tiempo. En una RTX 4090, spaCy trf alcanza 20 mil palabras por segundo,
Stanza 16 mil y Trankit 3,9 mil. No se midió la velocidad de UDPipe 2.

udlex 1.2.2 recibió listas de 256 palabras de un texto que no había visto antes. En la
mediana de 169 idiomas lee 5,2 M de palabras por segundo desde Python y 7,4 M desde Rust;
cuando se repite el mismo texto, 19,5 M y 35,7 M.

[Cómo se midió la velocidad](benchmarks/README.md#speed)

## Limitaciones

- **Solo palabras.** udlex no separa el texto en palabras ni en oraciones y no etiqueta
  categorías gramaticales.
- **Palabras ambiguas.** En una palabra como *vino*, `lemmatize` mira como máximo dos
  palabras a cada lado y aun así puede elegir mal el lema. Si conoces la categoría
  gramatical, pásala con `upos=`.
- **Palabras desconocidas.** La mayoría de los diccionarios deducen el lema a partir de las
  letras. Pasa `use_rules=False` a `load` para recibirlas sin cambios.
- **Exactitud desigual.** Va de menos del 40 % a casi el 100 %, y muchas estimaciones se
  basan en corpus pequeños. Consulta tu idioma en la [tabla](docs/languages.md).

## Rust, Go y C

| Lenguaje | Paquete | Instalación |
| --- | --- | --- |
| Python | [udlex](https://pypi.org/project/udlex/) | `pip install udlex` |
| Rust | [udlex-rs](https://crates.io/crates/udlex-rs) | `cargo add udlex-rs` |
| Go | [udlex-go](https://github.com/gulldan/udlex-go) | `go get github.com/gulldan/udlex-go` |
| C | [libudlex_capi](docs/api.md#c-api) | [archivo para Linux o macOS](https://github.com/gulldan/udlex/releases/latest) |

Los cuatro llevan el mismo número de versión y leen los mismos diccionarios.

## Documentación

En inglés:

- [API](docs/api.md) para Python, la línea de órdenes, Rust y C, con la instalación sin
  conexión
- [Corregir palabras sueltas](docs/user-dictionary.md)
- [Crear un diccionario](docs/building-dictionaries.md)
- [Historial de cambios](CHANGELOG.md)

## Confianza y ayuda

GitHub Actions compila las versiones a partir de este repositorio. PyPI muestra la
[procedencia](https://pypi.org/project/udlex/#files) de cada archivo, y las versiones de
GitHub no se pueden modificar una vez publicadas e incluyen sumas SHA-256.

[Preguntar o avisar de un error](https://github.com/gulldan/udlex/issues) ·
[Avisar de una vulnerabilidad](SECURITY.md) ·
[Colaborar](CONTRIBUTING.md) ·
[Citar udlex](CITATION.cff)
