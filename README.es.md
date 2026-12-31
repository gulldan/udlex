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

Las mismas palabras de prueba con otros lematizadores:

| Sistema | Idiomas | Sistema, % | udlex, % |
| --- | ---: | ---: | ---: |
| Stanza | 65 | 95,32 | 96,40 |
| UDPipe 2 | 77 | 94,48 | 96,03 |
| spaCy lg | 17 | 90,63 | 97,59 |
| simplemma | 33 | 90,75 | 97,25 |

Compara los números solo dentro de cada fila, porque cada una abarca idiomas distintos. La
ventaja sobre UDPipe 2 viene de unos pocos idiomas; la mediana de la diferencia es casi
cero. En coreano, Stanza y UDPipe 2 aciertan alrededor de un punto más.
[Los diez sistemas y el método](docs/benchmarks.md)

## Velocidad

Tiempo por palabra desde Python con los diccionarios ya cargados, medido con udlex 1.1.1:

| Comparado con | Idiomas | udlex, primera pasada / repetida | Otro sistema, primera pasada / repetida |
| --- | ---: | ---: | ---: |
| simplemma | 37 | 0,42 / 0,10 µs | 0,75 / 0,16 µs |
| LemmaGen3 | 17 | 0,47 / 0,11 µs | 0,22 / 0,20 µs |

[Rendimiento, memoria y sistemas neuronales](docs/benchmarks.md)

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

- [Primeros pasos](docs/quickstart.md), con la instalación sin conexión
- [API](docs/api.md) para Python, la línea de órdenes, Rust y C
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
