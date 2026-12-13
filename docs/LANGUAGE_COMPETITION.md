# Competición de lenguajes

> Rust no gana en todo. En Kebitx cada ruta crítica se escribe en los lenguajes candidatos, se mide, y **el perdedor se borra**.

Kebitx usa cinco lenguajes (Rust, Zig, C, Assembly y, desde la 1.9, Fortran; **nunca C++**). Ninguno está ahí por decoración: cada uno ocupa las rutas críticas donde demostró ser el más rápido, con el mismo resultado bit a bit que su rival.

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

### Ronda 4: el greedy meshing

Según la regla 3, primero se mejora el algoritmo del titular.

| Cambio | Antes | Después | Mejora |
|---|---:|---:|---:|
| **Rust · binary greedy meshing:** máscaras de bits por clase en cada fila de 16 celdas y visibilidad de la fila entera con operaciones de bits; luz y AO solo para caras visibles; capas sin caras se saltan | 1.735 µs/col | **~720 µs** | **×2,4** |

Una **prueba en tiempo de compilación** recorre los 65.536 pares (bloque, vecino) y garantiza que la regla de bits es exactamente `face_visible`.

**Retador SIMD en Zig: no se presenta.** El coste restante es la luz por vértice de cada cara visible: trabajo irregular por cara, sin la estructura de datos uniforme en la que Zig ganó (ruido, LOD). Volverá a competir si una medición lo justifica.

### Ronda 5: las rutas nuevas de la 0.9 y la 1.0 (v1.1)

Las pasadas de imagen de la 0.9 y el audio de la 1.0 se escribieron en Rust; en esta ronda se enfrentaron a retadores en C, Zig y ASM. Cada candidato se verificó **bit a bit** contra Rust antes de medir: anchos impares para recorrer todas las colas, coordenadas negativas que dan la vuelta, saturación del audio y CRC en todas las longitudes alrededor de 16 y 64 bytes. Tres ejecuciones; i5-10400, un hilo.

| Ruta crítica | Rust | C | Zig | ASM | Veredicto |
|---|---:|---:|---:|---:|---|
| Gradación de color, fotograma 960×540 | 1.626–1.707 µs | **1.042–1.066 µs** | — | 1.686–1.719 µs (AVX2 `vpgatherdd`) | ✅ **C ×1,55** · Rust y ASM borrados |
| Nubes, fotograma 960×540 | 3.879–3.966 µs | 3.805–3.817 µs | 3.814–3.877 µs | — | ⚖️ **C y Zig < 5% → se queda Rust** |
| Mezclador, 12 voces × 256 muestras | 278–496 ns | — | 320–361 ns | 298–339 ns | ⚖️ **Sin ganador estable → se queda Rust** |
| **CRC-32** de una columna de 32 KB | 64,6 µs | 15,1 µs (*slicing-by-8*) | — | **1,30 µs** (`vpclmulqdq`) | ✅ **ASM ×50 sobre Rust, ×11,6 sobre C** · C borrado |

**Por qué perdió el ASM de la gradación.** En teoría, `vpgatherdd` lee las tablas de 8 píxeles a la vez. Pero el i5-10400 (Comet Lake) está afectado por *Downfall* (GDS), y el microcódigo que lo corrige hace mucho más lentos los *gathers*. Así que el ASM empató con Rust y perdió con C, cuyo bucle escalar compilado por clang es el más rápido en esta CPU. El sombreado AVX2 de spans, que también usa *gathers*, sigue siendo ×4 más rápido que el escalar, así que se queda.

**Por qué ganó el ASM del CRC.** Ningún compilador convierte un bucle de tabla CRC en un plegado con multiplicación sin acarreo (`pclmulqdq`, método de Intel de 2009): procesa 64 bytes por iteración en cuatro carriles independientes. Es exactamente el caso para el que se reserva el ensamblador. Antes, cada columna guardada, cargada o enviada por red gastaba 65 µs solo en su suma de verificación; ahora gasta 1,3 µs.
- **Bytes sobrantes:** los últimos (menos de 16) y las entradas de menos de 64 bytes siguen por la tabla en Rust.
- **Reserva:** esa misma tabla es la reserva para CPUs sin PCLMULQDQ.
- **Una sola fuente ASM para Windows y Linux:** un prólogo adapta System V a los registros de Win64, y en Win64 se guardan `xmm6`–`xmm8`.

**El mezclador** cuesta ~0,3 µs por búfer de 5,8 ms (0,005% de un núcleo), y el orden de los tres candidatos cambiaba entre ejecuciones. Por la regla 4, se queda el titular.

### Ronda 6: compresión RLE de `.kbxc` (v1.2)

La compresión es, junto con el CRC (ya en ASM), el coste de guardar, cargar y enviar columnas por red. Por la regla 3, la mejora de algoritmo llegó primero al titular: buscar el final de cada racha comparando 8 bytes a la vez (XOR con el byte repetido y `trailing_zeros`) en lugar de uno. Después compitió la función `compress` completa, con salida idéntica bit a bit sobre 24 columnas reales y 207 casos límite. Tres ejecuciones, µs por columna de 32 KB:

| Candidato | µs por columna |
|---|---:|
| Rust antes, byte a byte | 19,0–26,5 |
| **🦀 Rust, 8 bytes por paso (titular)** | **4,44–6,40** |
| 🔧 C, AVX2 (`immintrin.h`) | 4,61–4,68 |
| ⚙️ ASM, AVX2 (`vpcmpeqb` + `vpmovmskb` + `tzcnt`) | 4,69–4,82 |
| ⚡ Zig, `@Vector(32, u8)` | 4,71–5,48 |

**Veredicto: empate → se queda Rust** (C, Zig y ASM borrados). La mejora de algoritmo hizo a Rust **×4,3** más rápido.

**Por qué leer 32 bytes de golpe no gana:** una columna real tiene ~612 rachas de 53 bytes de media, y **el 53% mide menos de 8 bytes**. Casi todas terminan dentro de la primera palabra de 8, así que el ancho del vector no importa. El coste está en el salto mal predicho al final de cada racha y en escribir el varint, y eso es igual en los cuatro lenguajes.

**Primera medición injusta, corregida:** el envoltorio de los retadores rellenaba con ceros un búfer de 64 KB en cada llamada, y Rust no pagaba ese coste. Daba 5,9 µs a los retadores; sin ese relleno bajaron a ~4,7 µs.

### Ronda 7: lectura de texels y luz por vértice (v1.3)

**Lectura de texels en el shader de spans.** Tras lo visto con *Downfall* en la ronda 5, se probó a sustituir `vpgatherdd` por 8 lecturas escalares (Rust contra Rust, mismos píxeles): 3,58–4,35 ns/px con *gather* y 3,69–3,74 sin él. ⚖️ **Empate → se queda el *gather***. En este shader la lectura de texels no es el cuello de botella.

**Luz por vértice y AO de cada cara visible (`vertex_light`).** Verificado bit a bit en las 6.260 caras visibles de 6 regiones reales. Las tablas se pasan desde Rust para que todos usen los mismos valores.

| Candidato | ns por cara |
|---|---:|
| 🦀 Rust | 118,6–121,7 |
| 🔧 C | 103,3–103,9 |
| ⚡ **Zig** | **99,2–102,0** |

✅ **Zig ×1,2** (Rust y C borrados; el más rápido de los dos retadores en las tres ejecuciones). Mallar una columna completa baja solo un ~4% (704 → 675 µs): la luz por vértice es una parte pequeña del total.

### Ronda 8: escalador de filas para Linux (v1.3)

X11 no escala imágenes: cada frame se amplía en la CPU a la ventana. Ruta nueva, con competición desde el primer día. `dst[i] = src[(i · paso) >> 16]`; µs por 540 filas.

| Candidato | 960 → 1280 | 960 → 1920 |
|---|---:|---:|
| ⚙️ **ASM** (`vpermd`) | **84–87** | **122–124** |
| 🦀 Rust AVX2 (`vpermd`) | 99–177 | 143–146 |
| 🔧 C AVX2 (`vpermd`) | 100–103 | 144–146 |
| 🦀 Rust escalar | 386–396 | 591–597 |
| ⚡ Zig (posiciones vectoriales, lecturas escalares) | 698–704 | 1.047–1.049 |

✅ **ASM ×1,17 sobre C y Rust AVX2, ×4,6 sobre Rust escalar.** Al ampliar, 8 píxeles de salida salen siempre de 8 píxeles vecinos como mucho: una carga y un `vpermd` sustituyen 8 lecturas, sin *gather*. Zig no tiene una permutación con índices calculados en ejecución (`@shuffle` exige una máscara conocida al compilar). El bucle escalar de Rust queda como reserva para reducir la imagen y para CPUs sin AVX2.

### Ronda 9: geometría del render (v1.4)

Convertir los quads comprimidos de 16 bytes en triángulos de pantalla: transformar, descartar, proyectar y calcular el nivel de mipmap. La idea común a los tres retadores: un quad tiene **4 esquinas, justo lo que cabe en un registro SSE**, así que las 4 se calculan a la vez. Los raros quads que cruzan el plano cercano los recorta Rust, en su sitio dentro del orden.

Terreno real (121 columnas, con LOD), 24 cámaras. Los cuatro dan los mismos 248.874 triángulos, bit a bit y en el mismo orden. Un hilo, tres ejecuciones:

| Candidato | µs | Frente al titular |
|---|---:|---:|
| 🦀 Rust escalar (titular) | 16.609–16.938 | — |
| 🦀 Rust, intrínsecos SSE (regla 3) | 8.701–8.716 | ×1,9 |
| ⚡ Zig, `@Vector(4, f32)` | 7.912–7.982 | ×2,1 |
| 🔧 **C, vectores de clang** | **7.240–7.268** | **×2,3** |

✅ **C** (Zig y Rust SSE borrados; el escalar queda para el recorte y para los quads sueltos de entidades).

**En el juego**, alternando los binarios portables de la 1.3 y la 1.4: la geometría baja de 0,33 a 0,22 ms a 960×540 (**+3,5–4,5% de FPS**) y de 1,41 a 1,21 ms a 1280×720 con 16 chunks (+2,7%). Es menos de lo que sugiere el ×2,3 porque la fase incluye también repartir los triángulos por franjas de pantalla y escribirlos en memoria.

### Ronda 10: el raster por franjas (v1.5)

Lo más caro de cada frame. Fue la ronda con más vueltas, y la lección es que **la mejora estaba en el algoritmo, no en el lenguaje**.

**Primer intento: preparar las constantes una sola vez.** Un kernel que dibuja una franja entera en lugar de fila a fila. Mismos píxeles y profundidades, bit a bit; µs por vista, 16 vistas, un hilo:

| Candidato | 960×540 | 1280×720 |
|---|---:|---:|
| 🦀 Rust (titular) | 6.445–6.499 | 9.375–9.773 |
| 🦀 Rust por franjas | 6.393–6.467 | 9.426–9.563 |
| 🔧 C por franjas | 6.090–6.151 | 8.972–9.278 |
| ⚡ Zig por franjas | 9.683–9.888 | 14.144–14.913 |

Apenas nada: la hipótesis era falsa. Contar el trabajo lo explicó: por vista hay ~22.000 triángulos y **solo el 27% deja algún píxel**. El resto queda detrás del terreno ya dibujado.

**Segundo intento: descartar antes.** Un mapa de profundidad grueso guarda, para cada bloque de 8×8 píxeles, la profundidad más lejana. Un triángulo que queda detrás de todos sus bloques se salta sin prepararlo. El mínimo se recalcula solo cuando hace falta: como las profundidades solo crecen, un valor antiguo sigue siendo válido.

| Candidato | 960×540 | 1280×720 |
|---|---:|---:|
| 🦀 Rust (titular) | 6.280–6.292 | 9.170–9.593 |
| 🦀 **Rust, con descarte** | 4.626–4.751 | 7.013–7.789 |
| 🔧 C, con descarte | 4.428–4.690 | 6.698–7.070 |

⚖️ **Se queda Rust.** C va entre un 1% y un 10% por delante según la ejecución, sin alcanzar el 5% de forma estable (regla 4). Zig no pasó al segundo intento: sin lecturas ni escrituras con máscara, perdía por un 50% en la parte común. Se borraron C, Zig y el shader AVX2 anterior.

**En el juego**, alternando la 1.4 y la 1.5: **+14% de FPS** a 960×540 (370 → 421) y **+24%** a 1280×720 con 16 chunks (155 → 192).

### Ronda 11: secciones tapadas (v1.6)

La ronda 10 dejó una pista: tres de cada cuatro triángulos se transforman para nada. Lo ideal es descartar la sección entera antes de tocar sus quads.

**Primer intento: dos pasadas.** Dibujar lo cercano, y comprobar lo lejano contra esa profundidad. Imagen idéntica, pero **más lento**: 192 → 175–186 FPS a 1280×720. Ahorraba 0,15 ms de geometría y pagaba 0,3–0,6 ms en sincronizar los hilos otra vez y releer la imagen.

**Segundo intento: aplazar.** Lo que estaba tapado en el frame anterior casi seguro lo sigue estando. Se deja para el final, y cada franja comprueba, con su propia profundidad ya terminada, que sigue tapado. Si algo asoma, solo se repiten las franjas donde asoma. Sin sincronización extra, y con la misma imagen.

La pieza que compite es proyectar las cajas de las secciones a la pantalla: 8 esquinas, un registro AVX. µs por vista (16 vistas, ~490 cajas de media), un hilo:

| Candidato | Primera versión | Con el truco de ASM |
|---|---:|---:|
| 🦀 Rust escalar | 14,2–14,5 | 14,2–14,6 |
| 🦀 **Rust AVX2** | 8,5–8,8 | **4,1–4,2** |
| ⚙️ ASM AVX2 | **4,4–4,5** | 4,4–4,5 |
| 🔧 C AVX2 | 6,3–6,5 | 4,6–4,7 |
| ⚡ Zig | 14,5–14,9 | 10,3–10,5 |

✅ **Rust AVX2.** En la primera versión ASM ganaba por un 44%, pero no por el lenguaje: reducía a la vez los mínimos de `x` y de `y`. Con la regla 3 aplicada (mismo algoritmo para todos), Rust queda un 8% por delante de ASM. Se borraron C, Zig y ASM.

### Ronda 12: el recorrido de visibilidad (v1.6)

Un recorrido en anchura por las secciones, desde la cámara y a través del espacio abierto, decide qué se dibuja. Iba en un solo hilo y costaba 160 µs por frame: consultas al mapa de columnas y 8 esquinas por caja.

Primero, el algoritmo (regla 3), para todos:
- Una rejilla plana que **se conserva entre frames**, en lugar de buscar cada columna.
- La distancia a los 5 planos de la cámara, separada por ejes en tablas: dos sumas por sección.
- Un bucle interior **sin saltos impredecibles**: el vecino se escribe siempre al final de la cola, y la cola solo crece si cuenta.

Terreno real, 16 vistas, mismas secciones y en el mismo orden. Compilado como las releases (`x86-64-v2`), µs por vista, un hilo:

| Candidato | Con saltos | Sin saltos |
|---|---:|---:|
| ⚙️ **ASM** (AVX + BMI) | — | **16,1–16,8** |
| 🦀 Rust | 22,0–22,6 | 19,0–19,6 |
| 🔧 C | 21,0–21,7 | 20,1–20,9 |
| ⚡ Zig | 21,8–22,5 | 22,2–23,0 |

✅ **ASM ×1,17 sobre el mejor Rust, ×1,25 sobre C y ×1,35 sobre Zig.** Antes de aceptarlo se probó en Rust y en C lo único que ASM hacía distinto, manejar cada nodo como un entero de 64 bits; la ventaja se mantuvo. Queda una versión escalar en Rust para CPUs sin AVX o BMI, y un test que las compara.

**En el juego**, alternando la 1.5 y la 1.6: **+17% de FPS** a ras de suelo con 16 chunks (214 → 249) y +7% volando (195 → 209).

### Ronda 13: agua translúcida (v1.7)

El agua era la última parte del dibujo que iba píxel a píxel. Mirando al mar costaba cerca de la mitad del raster.

Los tres candidatos dibujan 8 píxeles a la vez y usan el mapa de profundidad grueso de la ronda 10 para saltarse el agua tapada. Mar abierto real, 16 vistas, imagen idéntica bit a bit. Suma de todos los hilos, µs por vista:

| Candidato | 960×540 | 1280×720 | 960×540, portable | 1280×720, portable |
|---|---:|---:|---:|---:|
| 🦀 **Rust AVX2** | **925–954** | **1.593–1.599** | **898–911** | **1.559–1.574** |
| 🔧 C AVX2 | 1.196–1.214 | 2.068–2.094 | 991–1.006 | 1.715–1.766 |
| ⚡ Zig | 1.483–1.493 | 2.549–2.564 | 1.971–1.988 | 3.400–3.427 |

✅ **Rust AVX2**, entre un 10% y un 30% por delante de C. Comparte el código con el rasterizador opaco de la ronda 10: es la misma función con la mezcla activada. Se borraron C y Zig. No se escribió una versión en ASM: en la ronda 1, el shader en ASM perdió por un 54% por el mismo motivo que aquí, demasiados valores vivos para 16 registros.

**En el juego**, mirando al mar: **+47% de FPS** a 1280×720 con 16 chunks (216 → 318) y +45% a 960×540 (392 → 567).

### Ronda 14: el mapa de sombras (v1.8)

El terreno visto desde el sol. La vista es paralela, así que cada quad es un paralelogramo y su altura cambia de forma lineal: solo hay que recorrer filas y quedarse con lo más alto. 104.185 quads reales, tres posiciones del sol, mapas idénticos bit a bit. Un hilo, ms por mapa:

| Candidato | `native` | `x86-64-v2` |
|---|---:|---:|
| 🦀 **Rust AVX2** | **10,1–10,3** | **10,2–10,3** |
| 🔧 C AVX2 | 10,9–11,1 | 10,9–11,1 |
| ⚡ Zig | 14,1–14,2 | 15,7–15,8 |

✅ **Rust**, un 6–7% por delante de C en todas las ejecuciones. Lo que más ahorra es no repetirlo: el mapa se conserva y solo se redibuja cuando el sol, el mundo o la cámara se han movido lo suficiente (3–4 ms, repartidos entre todos los hilos).

### Ronda 15: la iluminación por píxel (v1.8)

El corazón del modo Vivid: cada píxel visible recibe sol con sombra suave (9 muestras), cielo, lámparas, bruma y curva de tono. Un frame real de 1280×720, un hilo, ms. Los tres dan la misma imagen, bit a bit:

| Candidato | Primera versión, `v2` | Sin `gather`, `native` | Sin `gather`, `v2` |
|---|---:|---:|---:|
| 🔧 **C** | 14,9–15,4 | 9,5–9,8 | **9,4–9,7** |
| 🦀 Rust | 31,2–31,4 | 9,3–9,7 | 26,5–27,2 |
| ⚡ Zig | **13,8–14,0** | 10,2–10,6 | 13,4–13,7 |

La primera versión dejó una sorpresa: con las opciones de las releases ganaba **Zig**, que no tiene lecturas dispersas (`vgatherdps`) y lee los valores uno a uno. En este procesador, la instrucción "rápida" es la lenta. Con la regla 3 en la mano, los tres pasaron a leer los texels de sombra de 4 en 4 y transponerlos.

✅ **C**, ×1,6 sobre su primera versión. Empata con Rust en `native`, pero en las releases Rust va casi al triple de tiempo: sus operadores sobre vectores no se integran en una función con AVX2 activado aparte. El agua y el resplandor de Vivid también están en C; aún no han pasado por una ronda propia.

*Intento fallido:* quitar también el `gather` de las texturas en el rasterizador clásico. Allí pocas lecturas pasan la prueba de profundidad y no cambió nada, así que se quedó como estaba.

### Ronda 16: Fortran contra el ruido del terreno (v1.9)

Fortran llega como quinto lenguaje. Empieza por lo que se supone que mejor hace, el cálculo numérico, contra el titular Zig: el ruido fBm que da forma al terreno y a las nubes. Los tres dan el mismo resultado, bit a bit, también con `-0.0`. 16.384 puntos y 5 octavas, un hilo, µs:

| Candidato | `native` | `x86-64-v2` (releases) |
|---|---:|---:|
| ⚡ **Zig** (titular) | 348–352 | **508–555** |
| 🔧 C | **314–326** | 566–804 |
| 🟪 Fortran, primera versión | 1.793–1.804 | 1.839–1.969 |
| 🟪 Fortran, con tablas y sin trampas | 452–553 | 604–633 |

✅ **Se queda Zig.** C gana un 10% en `native`, pero pierde un 11% en las releases, que es lo que usa la gente.

Fortran mejoró ×4 durante la ronda. Primero, las cadenas de `merge` se volvían saltos: tablas de gradientes como en el resto. Después, GCC no se atrevía a vectorizar comparaciones por si la CPU lanzaba excepciones de coma flotante, cosa que el juego no usa: con `-fno-trapping-math` lo hizo, sin cambiar ni un bit. Aun así se quedó entre un 18% y un 30% por detrás de Zig.

### Ronda 17: Fortran contra el resplandor de Vivid (v1.9)

Segunda oportunidad para Fortran, ahora en aritmética de arrays sin enteros: el resplandor de Vivid sobre la rejilla de 160×90 bloques de 8×8 píxeles. Mismos valores bit a bit. Un hilo, µs:

| Candidato | Desenfoque | Rayos de sol |
|---|---:|---:|
| 🦀 Rust (titular) | 198–204 | 1.620–1.729 |
| 🟪 Fortran | 193–194 | 905–923 |
| 🔧 **C** | 187–190 | **805–820** |

- **Rayos de sol → C**, ×1,11 sobre Fortran y ×2,5 sobre Rust, en `native` y en las releases. Ahora van además repartidos entre los hilos, una fila de bloques cada uno.
- **Desenfoque → empate:** los tres a menos del 5%, así que se queda Rust.

*Intentos de la regla 3:* quitar los saltos del bucle de los rayos empeoró a C y a Fortran, porque el cielo forma zonas continuas y el predictor de saltos acertaba casi siempre. Darle a Rust lo mismo que a C (conversión a entero simple y sin comprobar límites) no lo acercó: tardó aún más, unos 2 ms.

**Fortran no ganó ninguna ronda**, así que no entra en el motor y no hace falta `gfortran` para compilar Kebitx. Se volverá a probar en las rutas nuevas.

### Ronda 18: el resplandor de Vivid, píxel a píxel (v1.10)

Sumar el resplandor (la luz que se extiende y los rayos de sol) a cada píxel, interpolando entre bloques de 8×8. Escrito en C en la 1.8 sin ronda propia, y recorre toda la pantalla en cada frame. Frame de 1280×720, un hilo, µs, imagen idéntica bit a bit:

| Candidato | Primera versión | Saltando sin resplandor | Con máximo vectorial |
|---|---:|---:|---:|
| 🔧 **C** (titular) | 989–1.181 | 524–585 | **421–448** |
| 🦀 Rust AVX2 | — | 533–571 | 432–463 |
| ⚙️ ASM AVX2 | — | 921–1.009 | 461–479 |
| ⚡ Zig | — | 687–1.024 | 692–995 |
| 🟪 Fortran | — | 802–882 | 799–890 |

**Primero el algoritmo, para todos:** en el 80% de un frame el resplandor es tan débil que no cambia ningún píxel (sumaría menos de un cuarto de paso), así que esos grupos de 8 se saltan. Eso duplicó la velocidad de C. ASM empezó lento porque leía los 9 valores uno a uno: con un máximo vectorial alcanzó a C. Ese truco se pasó después a C y a Rust, que volvieron a ir por delante.

✅ **Se queda C:** ASM, aun con las constantes en registros, va un 7% por detrás en todas las ejecuciones. Rust a un 3%.

### Ronda 19: las nubes (v1.10)

Las nubes ya compitieron en la ronda 5, sin ASM ni Fortran. Aritmética entera de punto fijo, píxel a píxel, saltando lo que no es cielo. Frame de 960×540 con un tercio de cielo, un hilo, µs, imagen idéntica:

| Candidato | `native` | `x86-64-v2` |
|---|---:|---:|
| 🦀 Rust (titular) | 1.492–1.655 | 1.519–1.561 |
| 🔧 **C** | **1.330–1.457** | **1.358–1.384** |
| 🟪 Fortran | 1.430–1.473 | 1.429–1.486 |
| ⚙️ ASM escalar | 1.415–1.489 | 1.488–1.596 |

✅ **C**, entre un 10% y un 12% por delante de Rust en todas las ejecuciones (en la ronda 5 no llegaba al 5%; los compiladores han cambiado). Rust se borró. ASM no puede usar SIMD aquí, porque cada píxel decide si es cielo y si hay nube, y escrito a mano no mejoró lo que hace el compilador de C. Fortran quedó cerca, pero por detrás de C.

**Fortran sigue sin ganar ninguna ronda.** ASM tampoco ganó en esta versión: sus rutas siguen siendo el recorrido de visibilidad, el CRC-32 y el escalador.

### Ronda 20: la luz que se para en las paredes (v1.11)

Hasta dónde llega la luz de una lámpara que se mueve, en un cubo de 32³ celdas a su alrededor, en cada frame.

**Primero, la fórmula.** Lo evidente es trazar un rayo de la luz a cada celda: unos 5.000 µs por lámpara. En su lugar se avanza **capa a capa** desde la luz. El rayo de una celda cruza la capa anterior entre cuatro celdas, así que su luz es la mezcla de esas cuatro, y esa mezcla se separa en dos de una dimensión. Son dos mezclas por celda y ningún rayo: **unos 12 µs**, y en la prueba del muro con una puerta coincide con los rayos en las 11.934 celdas.

| Binario portable (`x86-64-v2`) | Barrido de un eje | Unir los tres ejes |
|---|---:|---:|
| **ASM AVX2** | **4,1 µs** | **4,5 µs** |
| Fortran | 5,0 µs | 17,1 µs |
| Zig | 5,1 µs | 6,8 µs |
| C | 5,2 µs | 6,5 µs |
| Rust | 9,0 µs | 20,8 µs |

- ✅ **Gana ASM en las dos partes.** Con `native` también: 4,0 µs frente a 4,4 del siguiente, y 4,3 frente a 5,2.
- Para unir los ejes hay que girar 32 tablas de 32×32 bytes. ASM y C lo hacen con cuatro rondas de intercalado dentro de cada mitad del registro; Zig, con cinco barajadas perfectas completas.
- Es lo más cerca que ha estado Fortran de ganar: segundo en el barrido.

### Ronda 21: lluvia y nieve (v1.11)

4.096 gotas por frame. Su posición es una **fórmula del tiempo** en una caja que se repite alrededor de la cámara: no se guarda ni se mueve nada entre frames.

| `x86-64-v2` | Lluvia | Nieve | Solo colocar las gotas |
|---|---:|---:|---:|
| **C** | **128 µs** | **42 µs** | 10,6 µs |
| Zig | 131 µs | 46 µs | 10,5 µs |
| Rust | 160 µs | 50 µs | 12,4 µs |
| Fortran | 247 µs | 144 µs | 96 µs |

- ✅ **Gana C**, por un 2–10% sobre Zig.
- Colocar las gotas es barato; lo caro es pintar sus líneas. Con punto fijo 16.16 (una suma por fila en vez de convertir y redondear) y mezcla sin saltos, C pasó de 152 a 128 µs. La mejora se llevó también a Zig y Rust antes de decidir.
- ASM no compitió aquí: la parte vectorial es un 8% del tiempo.

### Ronda 22: píxeles para cualquier pantalla (v1.11)

En Linux, una pantalla puede guardar el color en 8, 16, 24 o 32 bits y en cualquier orden. Es un bucle por píxel, y mi primera versión estaba escrita directamente en Rust, sin competir. Se tiró.

| 1280×720, `x86-64-v2` | 16 bits | 10 bits por canal | 24 bits | 256 colores |
|---|---:|---:|---:|---:|
| **ASM AVX2** | **254 µs** | **275 µs** | **3.310 µs** | **2.820 µs** |
| C | 272 µs | 358 µs | 5.860 µs | 5.830 µs |
| Zig | 585 µs | 545 µs | 5.320 µs | 4.460 µs |
| Fortran | 840 µs | 516 µs | 9.070 µs | 6.810 µs |
| Rust | 1.730 µs | 770 µs | 5.730 µs | 6.600 µs |

- ✅ **Gana ASM.** Con `native`, C le empata en 16 bits y queda a un 3% en 10 bits, pero pierde por un 30% o más en los otros dos.
- El tramado sale casi gratis: un patrón fijo de 4×4 se suma a 32 canales de una vez con una instrucción (`vpaddusb`) antes de recortar.

### Ronda 23: la propagación de la luz (v1.12)

La luz del cielo y de las lámparas en una región de 48×128×48 celdas, cada vez que se malla una columna. Era el **82%** del coste de mallar.

**Primero, la fórmula.** La versión en C que ganó la ronda 1 propagaba la luz celda a celda con una cola. La nueva se apoya en que solo hay 16 niveles: en vez de un número, cada celda guarda un bit que dice "llega al nivel L". Una celda llega a L si el sol le baja con L, si es una lámpara de L o más, o si una vecina llega a L + 1 + lo que absorbe la celda (0, 1 o 2). Así, cada nivel sale de los tres anteriores con operaciones lógicas sobre filas de 48 celdas: **un pase por nivel y ninguna cola**. Al final, sumar los bits con XOR da el número en binario.

| Por región | `native` | `x86-64-v2` |
|---|---:|---:|
| **Fortran** | **72–77 µs** | **72,9 µs** |
| Zig | 74,5 µs | 73,4 µs |
| C | 74,7 µs | 73,5 µs |
| ASM AVX2 | 77,9 µs | 77,3 µs |
| Rust | 85,7 µs | 117 µs |
| *La cola en C que había, entera* | *1.605 µs* | *2.180 µs* |

- 🟪 **Gana Fortran, por muy poco:** Zig y C están dentro del 1%, es decir, un empate técnico. No había titular (la fórmula es nueva), así que se queda el más rápido.
- Es el tipo de cálculo para el que se hizo Fortran: expresiones sobre arreglos completos, sin punteros que puedan solaparse.
- Las dos etapas que la rodean (bloques a bits y bits a bytes) están en C, en un archivo que se compila con y sin AVX2. Rust empató en la primera. ASM ganó la segunda por 1 µs de 115, pero habría obligado a mantener otra implementación para los procesadores sin AVX2.
- **De paso:** el binario portable partía en dos cada lectura AVX2 en C y Zig (una opción pensada para procesadores de 2011). Sin eso, los dos recuperaron un 25%. La comparación de arriba ya es con la opción corregida.

### Ronda 24: los huecos de cada sección (v1.12)

Qué caras de una sección de 16³ están unidas por espacio abierto; de ahí sale qué cuevas se pueden ver.

La versión en Rust recorría las 4.096 celdas una a una. La nueva trabaja con filas de 16 bits: el acarreo de una suma llena de golpe el resto de un tramo abierto, y solo se parte de celdas que tocan una cara, porque un hueco interior no une nada.

| Por columna, `x86-64-v2` | |
|---|---:|
| **Zig** | **8,7 µs** |
| Fortran | 10,5 µs |
| Rust | 10,9 µs |
| C | 11,9 µs |
| *La versión en Rust que había* | *54 µs* |

- ✅ **Gana Zig**, un 20% por delante de Fortran.

### Ronda 25: el ruido del terreno y las cuevas (v1.13)

Generar una columna era lo más caro de cargar un mundo.

**Primero, la fórmula.** El ruido vale al azar en las esquinas de una rejilla y se interpola entre ellas. La versión anterior volvía a sortear las esquinas en cada bloque, aunque 16 bloques seguidos comparten casi todas. La nueva sortea cada esquina **una vez por columna** y luego solo interpola filas enteras.

| Por columna, `x86-64-v2` | 7 campos de ruido 2D | Cuevas (3D) |
|---|---:|---:|
| **Zig** | **6,2 µs** | 31,6 µs |
| C | 6,5 µs | **30,4 µs** |
| Fortran | 11,8 µs | 132 µs |
| Rust | 21,9 µs | 42,1 µs |
| *La versión en Zig que había* | *33,8 µs* | *587 µs* |

- ✅ **Zig se queda.** Gana el ruido 2D por un 5%; en las cuevas C va un 4% por delante, menos del 5% que se pide para quitarle el sitio al titular.
- ASM no participó en esta ronda.
- El ruido 2D da los mismos bits, y en 231.424 celdas de cueva no cambió ninguna.
- Con esto y los árboles nuevos, generar una columna pasa de 634 a 99 µs.

### Ronda 26: la luz por vértice, ahora con Fortran y ASM (v1.14)

La luz y el AO de las 4 esquinas de cada cara visible. En la ronda 7 solo compitieron Zig, Rust y C.

**Primero, la fórmula.** Cada esquina leía 3 bloques y hasta 4 luces y hacía una división y una interpolación en coma flotante: 12 lecturas por cara, cuando sus 4 esquinas solo tocan 9 celdas. Ahora las 9 se leen una vez. Y al escribirlo apareció otra cosa: **el nivel de AO es siempre el número de celdas que entran en la media** (si las dos laterales tapan, los dos son 0; si no, los dos son 3 menos las que tapan). El brillo es entonces una tabla de `n * 61 + luz sumada`: 244 bytes, ni una operación en coma flotante y los mismos bytes que antes.

| Por cara | `x86-64-v2` | `native` |
|---|---:|---:|
| **Fortran** | **20,9 ns** | **21,2 ns** |
| Rust, en línea en el mallador | 21,2 ns | 21,2 ns |
| ASM SSE4.1 (las 8 esquinas a la vez) | 22,2 ns | 22,1 ns |
| Zig | 23,8 ns | 24,0 ns |
| C | 26,3 ns | 26,5 ns |
| *El Zig de la ronda 7* | *104,7 ns* | *104,2 ns* |

- 🟪 **Gana Fortran, empatado con Rust:** un 1,5% por delante en las releases y empate en `native`. Los dos le sacan más del 5% al titular (Zig); entre ellos se queda el más rápido, como en la ronda 23. Y eso que Rust iba en línea dentro del bucle, mientras que Fortran pasa por FFI en cada cara.
- Fortran recibe una estructura de punteros y no llama a nada de su biblioteca de ejecución. Con los arreglos pasados como 11 argumentos iba un 6% más lento.
- Las cinco versiones coinciden byte a byte con la anterior en las 10.916 caras de prueba.
- **De paso, en el mallador:** visitar solo los bits de las caras visibles, en lugar de las 256 celdas de cada capa, le quitó la mitad del coste. Mallar una columna a resolución completa pasa de 340 a 119 µs sin contar la luz.

### Ronda 27: la reducción a LOD, ahora con C, Fortran y ASM (v1.14)

En la ronda 3 solo compitieron Zig y Rust.

**Primero, la fórmula.** Se reducía la región entera de 3×3 columnas (24×24×64 celdas), pero el mallador solo lee la columna central y un borde de una celda: 10×10×64, 5,8 veces menos. Las 10 celdas de una fila caben en un registro de 16.

| Por columna | `x86-64-v2` | `native` |
|---|---:|---:|
| **ASM SSE4.1** | **25,1 µs** | **24,3 µs** |
| Zig | 28,3 µs | 26,7 µs |
| C | 30,9 µs | 30,5 µs |
| Rust | 33,8 µs | 33,6 µs |
| Fortran | 343 µs | 343 µs |
| *El Zig de la ronda 3, entero* | *149 µs* | *88 µs* |

- ⚙️ **Gana ASM**, un 11% por delante de Zig en las releases y un 9% en `native`. Solo usa SSE4.1, así que no hace falta una segunda versión para los procesadores sin AVX2.
- Fortran no vectorizó ni con secciones de arreglo de paso 2 (450 µs) ni celda a celda (343 µs).
- La versión de Linux (System V) se probó en Windows llamándola con esa convención desde Rust: misma salida.

### Ronda 28: las cuevas, ahora con ASM (v1.14)

En la ronda 25 faltó ASM.

**Primero, la fórmula.** Cada una de las 17 capas de ruido copiaba, en cada fila, 12 gradientes para cada una de las 16 celdas. Pero 16 bloques son menos que una celda de ruido (34 o 56), así que una fila toca como mucho dos celdas: cada carril elige entre dos esquinas con una máscara. Generar una columna baja de 89 a 80 µs.

| Por columna, AVX2 | |
|---|---:|
| **Zig (titular)** | **32,9 µs** |
| ASM | 39,9 µs |
| C | 45,6 µs |
| Rust | 65,6 µs |
| Fortran | 89 µs |

- ✅ **Zig se queda**, un 21% por delante de ASM. Las cinco dan los mismos bits en 45 casos (9 columnas, 5 alturas).

### Ronda 29: copiar las 9 columnas de una región (v1.16)

Antes de mallar una columna, el hilo principal copia sus 3×3 columnas a un búfer de 48×128×48 bloques (295 KB). Estaba escrito en Rust desde el principio y nunca había competido.

**Primero, la fórmula.** La copia iba columna a columna: 16 bytes por paso, calculando los dos índices cada vez. Ahora recorre el destino en orden, una banda de 16 filas tras otra: cada fila son tres trozos de 16 bytes, uno de cada columna de la banda, con sus tres orígenes ya calculados. Pasa de 29 a 16 µs, en el mismo Rust.

También se probó a copiar solo hasta el techo del terreno, que está entre la capa 41 y la 83 de 128. Ahorra otro 5%, pero obliga a pasar entre hilos qué capas de cada búfer quedaron sucias. No compensa.

| Por región, 48 vecindarios reales | `x86-64-v2` | `native` |
|---|---:|---:|
| **Rust por bandas (titular)** | **15,9–16,7 µs** | **15,8–16,0 µs** |
| ASM SSE4.1 | 16,1–16,8 µs | 15,6–16,2 µs |
| C | 17,3–17,9 µs | 16,7 µs |
| Zig | 17,2–17,7 µs | 16,6–17,1 µs |
| Fortran (secciones de arreglo en 3D) | 24,3–25,8 µs | 24,0–24,6 µs |
| *La copia de antes, columna a columna* | *28,7–29,1 µs* | *29,7–30,1 µs* |

- ✅ **Rust se queda**, empatado con ASM (menos de un 2%). La copia está limitada por la memoria: escribir 295 KB cuesta lo mismo en cualquier lenguaje.
- Fortran copiando fila a fila tardaba 150 µs: no vectorizaba a través de los punteros. Asignando secciones de arreglo, una columna entera de golpe, bajó a 24 µs.
- Las cinco versiones dan los mismos bytes que la copia anterior, sobre búferes sucios de la región anterior.

### Ronda 30: la propagación de la luz, solo donde se lee (v1.16)

La ronda 23 enfrentó a los cinco lenguajes con la fórmula de los bits por nivel. Esta vez la mejora vuelve a estar en la fórmula.

**Primero, la fórmula.** La luz se calculaba en las 48 filas (z) de la región, pero el mallador solo lee las filas 14 a 33: la columna del centro, su borde y la ventana del LOD. Un bit del nivel L solo llega a L − 1 filas de distancia, así que cada nivel se calcula solo en las filas que aún pueden alcanzar a esas 20: las 48 en el nivel 15, y solo 20 en el nivel 1. Además:
- los vecinos del nivel 1 ya no se calculan, porque nadie los usa;
- la suma de los niveles y el paso a bytes se hacen solo en las 20 filas.

| Solo la propagación, por región | `x86-64-v2` | `native` | *Ronda 23, `x86-64-v2`* |
|---|---:|---:|---:|
| **Fortran (titular)** | **59,9–60,5 µs** | **60,5–61,1 µs** | *77,5–78,0 µs* |
| C | 62,7–63,7 µs | 62,2–67,2 µs | *82,1–85,8 µs* |
| Zig | 62,8–64,1 µs | 62,2–67,4 µs | *82,2–82,9 µs* |
| ASM AVX2 | 75,3–76,6 µs | 75,0–80,7 µs | *85,5–87,2 µs* |
| Rust | 84–92 µs | 80,8–84,8 µs | *94,8–95,2 µs* |

- 🟪 **Fortran se queda**, entre un 4% y un 7% por delante de C y Zig. Su bucle recorre exactamente las filas de cada nivel.
- C, Zig y Rust van de 4 en 4 filas, y ASM de 8 en 8. Por eso a ASM le toca más trabajo de sobra y gana menos con la fórmula.
- Las cinco versiones dan la luz de la inundación con cola en las 20 filas, en 32 regiones: 6 reales y 26 con bloques y lámparas al azar. En el motor, la huella *golden* de las mallas no cambia ni un bit.
- **Bits a bytes (C):** al convertir solo las 20 filas, baja a menos de la mitad.

### Ronda 31: bloques a bits, ahora con Zig y Fortran (v1.17)

Antes de propagar la luz, cada bloque de la región se convierte en un bit en cuatro planos: luz sin pérdida, hojas, agua y transparente. Un quinto conjunto dice si hay lámparas. En la ronda 23 compitieron C, Rust y ASM; faltaban Zig y Fortran.

**Primero, la fórmula.** Se probaron dos:
- **A, la de siempre:** cada conjunto es una tabla de bits que se consulta con dos `pshufb`, 32 bloques a la vez.
- **B, nueva:** una búsqueda escalar da un byte de clase por bloque, y cada conjunto sale de un desplazamiento y un `movemask`.

B pierde en todos los lenguajes en que se escribió: la búsqueda byte a byte cuesta más que las diez consultas vectoriales juntas.

| Por región, 6 vecindarios reales | `x86-64-v2` | `native` |
|---|---:|---:|
| **C, reescrito (titular)** | **20,1–20,2 µs** | **19,3–19,7 µs** |
| Zig A (`pshufb` por intrínseco de LLVM) | 19,6–20,1 µs | 20,1–20,2 µs |
| ASM A | 19,8–21,7 µs | 19,8 µs |
| Rust A | 19,7–22,0 µs | 20,5–20,6 µs |
| Rust B | 43,8–44,3 µs | 69–93 µs |
| C B | 44,3–45,1 µs | 69–93 µs |
| Fortran B (sin `pshufb`, escalar) | 282–290 µs | 218 µs |
| *El C de antes* | *25,8–29,9 µs* | *25,6 µs* |
| *El C de antes, sin AVX2* | *59,2–60,4 µs* | *54,8 µs* |

- ✅ **C se queda**, reescrito. El C de antes perdía un 25% contra Zig, ASM y Rust, pero el motivo era la forma del bucle, no el lenguaje: juntaba la máscara de cada paso con desplazamientos variables. Ahora guarda las máscaras aparte y las une al final, igual que los demás, y queda empatado con ellos (por debajo del 5%).
- La versión sin AVX2 mejora en la misma proporción: de 59 a 46 µs.
- Fortran no tiene `pshufb`. Escrito como bucle escalar, el compilador no lo vectoriza.
- Todas las versiones dan los mismos bits y el mismo aviso de lámparas en 19 regiones: 6 reales, 12 con todos los bloques al azar y una vacía.

### Fuera de concurso: el código que genera el propio juego (v1.7)

Los add-ons en JSON no pasan por ningún compilador externo: Kebitx escribe directamente las instrucciones x86-64. 99.999 vueltas de un bucle con condiciones, divisiones y sumas:

| | µs |
|---|---:|
| C, `zig cc -O2` | 312 |
| **Add-on JSON compilado** | **476** |
| C, `zig cc -O0` | 761 |
| Un intérprete de las mismas reglas | 6.922 |

Es ×14,5 más rápido que interpretar, y ×1,5 más lento que C optimizado: el generador es sencillo y guarda las variables en memoria, no en registros. Para lo que hace un add-on sobra; quien necesite más tiene los mods nativos.

---

## Dónde vive hoy cada lenguaje

| Lenguaje | Rutas críticas | Archivo |
|---|---|---|
| 🦀 **Rust** | Todo el motor y el juego, greedy meshing, rasterizador AVX2 por franjas (opaco y agua), mapa de sombras y cajas de secciones (intrínsecos), mezclador de audio | `crates/*` |
| 🟪 **Fortran** | Propagación de la luz (cielo y lámparas), luz por vértice y AO | `crates/kbx_native/fortran/flood.F90`, `fortran/vlight.F90` |
| ⚡ **Zig** | Ruido 2D fBm, cuevas (ruido 3D), huecos de las secciones | `crates/kbx_native/zig/` |
| 🔧 **C** | Geometría del render, nubes, iluminación, agua, resplandor y rayos de sol de Vivid, lluvia y nieve, filtro de permisos de los mods en Linux; filas de bits para la luz, gradación de color | `crates/kbx_native/c/geom.c`, `c/bits.c`, `c/post.c`, `c/vivid.c`, `c/fall.c`, `c/confine.c` |
| ⚙️ **ASM** | El código que generan los add-ons en JSON, recorrido de visibilidad, CRC-32 por plegado con `pclmulqdq` (persistencia y red), luz de las lámparas que se mueven, reducción a LOD, escalador y formatos de píxel (Linux) | `crates/kbx_native/asm/walk.S`, `asm/crc32.S`, `asm/scale.S`, `asm/lightvol.S`, `asm/lod.S`, `asm/pack.S` |

## Próxima ronda

- **La luz de la región** (120 µs por columna tras las rondas 29 y 30, antes ~160): sigue siendo lo más caro de cargar un mundo. Copia, 16 µs (Rust); bloques a bits, 20 µs (C, ronda 31); propagación, 60 µs (Fortran).
- **Rasterizado:** tres cuartas partes de un frame en modo clásico, y los bosques de la 1.13 lo cargan más. En la ronda 10 solo compitieron Rust, C y Zig: faltan ASM y Fortran.
- **Rutas que nunca vieron Fortran o ASM:** el mapa de sombras y el agua (rondas 13 y 14), el mezclador de audio, la geometría del render (ronda 9) y la compresión RLE (ronda 6).

## Reproducir

```sh
cargo run --release -p kbx_bench    # perfil de cada subsistema
cargo test --release                # incluye las huellas golden
```
