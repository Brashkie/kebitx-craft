# Competición de lenguajes

> Rust no gana en todo. En Kebitx cada ruta crítica se escribe en los lenguajes candidatos, se mide, y **el perdedor se borra**.

Kebitx usa cuatro lenguajes (Rust, Zig, C y Assembly, **nunca C++**). Ninguno está ahí por decoración: cada uno ocupa las rutas críticas donde demostró ser el más rápido, con el mismo resultado bit a bit que su rival.

---

## Reglas

| # | Regla | Por qué |
|:-:|---|---|
| 1 | **Misma interfaz.** El retador implementa exactamente la función del titular. | Para poder intercambiarlos sin tocar nada más. |
| 2 | **Mismo resultado, bit a bit.** Se verifica con miles de entradas antes de medir. | Un resultado más rápido pero distinto no compite. |
| 3 | **Mismo algoritmo.** Si el retador trae una mejora de algoritmo, primero se porta al titular. | Se mide el lenguaje, no el algoritmo. |
| 4 | **Gana de forma clara y consistente: ≥ 5% en todas las ejecuciones.** | Una frontera FFI tiene un coste de mantenimiento. En empate se queda el titular. |
| 5 | **El perdedor se borra.** | Nunca hay dos implementaciones de lo mismo. |
| 6 | **Huellas *golden*.** Tests con la huella CRC del mundo generado y de las mallas. | Ninguna optimización posterior puede cambiar un solo bloque o quad sin que se note. |

**Detalles que importan para la igualdad bit a bit:**
- El orden de las operaciones en coma flotante es idéntico entre lenguajes.
- En C se usa `-ffp-contract=off`: por defecto clang fusiona `a*b + c` en una FMA, que redondea distinto.
- Rust y Zig no contraen operaciones por defecto.

---

## Resultados

Medidos en un Intel i5-10400 (6 núcleos / 12 hilos), los tres compiladores con la misma CPU objetivo (`native`).

### Ronda 1

| Ruta crítica | Rust | Retador | Veredicto |
|---|---:|---:|---|
| Ruido 3D para cuevas, por 1.000 muestras | 34,4 µs | **Zig 18,6 µs** | ✅ **Zig ×1,85** |
| Luz BFS de una región 3×3 | 757 µs | **C 555 µs** | ✅ **C ×1,36** |
| Shader de spans, por píxel | **0,66 ns** | ASM 1,01 ns | ✅ **Rust ×1,54** (ASM borrado) |

- **Zig:** `@Vector` ofrece SIMD portable, que en Rust estable no existe (`std::simd` es solo nightly).
- **C:** recorre la luz con punteros, sin comprobar límites, en el bucle más caliente. Rust con el mismo algoritmo (cola circular) **no** mejoró: 776 µs.
- **ASM:** el ASM escrito a mano guardaba 10 registros y copiaba 15 parámetros a la pila en cada llamada, y los spans tienen unos 20 píxeles de media. LLVM mantiene esos valores en registros.

### Ronda 2

| Ruta crítica | Rust | Retador | Veredicto |
|---|---:|---:|---|
| Ruido 2D fBm (terreno y biomas), por 1.000 | 77,1 µs | **Zig 22,1 µs** | ✅ **Zig ×3,48** |
| Greedy meshing con AO, LOD 0 | 1.888–2.108 µs | C 1.862–1.995 µs | ⚖️ **Empate → se queda Rust** |
| Greedy meshing con AO, LOD 1 | 1.283–1.297 µs | C 1.295–1.365 µs | ⚖️ **Empate → se queda Rust** |

En el mallado, C y Rust generan código casi idéntico (los dos usan LLVM) y el ganador cambiaba de una ejecución a otra.

### Ronda 3: optimizar a los ganadores

Antes de tocar la luz se midió cada fase dentro del C con `rdtsc`. Las dos primeras hipótesis (el escaneo de semillas y el orden de memoria) resultaron **falsas**; por eso se mide en lugar de suponer.

| Cambio | Antes | Después | Mejora |
|---|---:|---:|---:|
| **C · luz:** cima de cada columna y relleno vectorizable de capas enteras; la luz solar solo desciende desde la cima (en tierra, 1 paso) en lugar de recorrer ~160.000 celdas de cielo | | | |
| **C · luz:** semillas solo entre la celda iluminada más baja y el límite de cada columna | | | |
| **C · luz:** comprobación vectorizada de si hay algún emisor; sin lámparas, se salta el escaneo | | | |
| **C · luz:** fuera un `memset` de 295 KB (invariante documentado) | 503 µs | **237 µs** | **×2,1** |
| **Zig · cuevas:** la decisión entera en Zig; el segundo campo de túnel solo se evalúa en grupos de 8 alturas que lo necesitan | 517 µs/col | **371 µs** | **×1,39** |
| **Competición nueva, reducción a LOD:** Rust (optimizado antes de competir) contra Zig (`@Vector` de 24 celdas, pares e impares con `@shuffle`) | Rust 563 µs | **Zig 53 µs** | ✅ **Zig ×10,6** |

**Seguridad entre lenguajes:** el kernel de LOD en Zig recibe de Rust los ids de bloque. Una comprobación **en tiempo de compilación** recorre las 256 ids y rompe el build si las reglas de opacidad o de agua cambian en Rust sin actualizar el Zig.

---

## Dónde vive hoy cada lenguaje

| Lenguaje | Rutas críticas | Archivo |
|---|---|---|
| 🦀 **Rust** | Todo el motor y el juego, greedy meshing, shader de spans AVX2 (intrínsecos) | `crates/*` |
| ⚡ **Zig** | Ruido 2D fBm, cuevas (ruido 3D), reducción a LOD | `crates/kbx_native/zig/` |
| 🔧 **C** | Propagación de luz (cielo y bloques) | `crates/kbx_native/c/light.c` |
| ⚙️ **ASM** | Ninguna por ahora. Volverá donde un compilador no pueda generar el código óptimo | — |

## Próxima ronda

El **greedy meshing con AO** (Rust, unos 1.450 µs por columna) es el mayor coste del streaming:
1. **Cambio de algoritmo en el titular:** calcular la luz de cada vértice una sola vez y compartirla entre caras.
2. **Retador SIMD en Zig.**

## Reproducir

```sh
cargo run --release -p kbx_bench    # perfil de cada subsistema
cargo test --release                # incluye las huellas golden
```
