# Changelog

Todos los cambios relevantes de Kebitx Craft. Formato basado en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/); el proyecto usa [versionado semántico](https://semver.org/lang/es/).

Las cifras de rendimiento son de un Intel i5-10400 (6 núcleos / 12 hilos), **sin GPU**, con `--bench 600`. Formato: FPS medio / 1% low.

---

## [0.7.1] - 2026-12-08

Ronda 3 de la competición de lenguajes: optimizar a los ganadores no-Rust y una competición nueva.

### Rendimiento
- **C · luz ×2,1** (503 → 237 µs por región), con salida idéntica:
  - **Luz solar:** cima de cada columna, relleno vectorizable de capas enteras y descenso solo desde la cima, en lugar de recorrer las ~160.000 celdas de cielo.
  - **Semillas:** se buscan solo entre la celda iluminada más baja y el límite de cada columna.
  - **Emisores:** comprobación vectorizada de si hay alguno; sin lámparas, se salta el escaneo.
  - **Memoria:** fuera un `memset` de 295 KB por llamada (invariante documentado).
- **Zig · cuevas ×1,39** (517 → 371 µs por columna): la decisión entera pasa a Zig, y el segundo campo de túnel solo se evalúa en los grupos de 8 alturas que lo necesitan.
- **Carga inicial del mundo:** 131 → 113 ms (8 chunks) y 455 → 368 ms (16 chunks). Mallar una columna lejana: 1.063 → 529 µs.
- FPS sin cambio, dentro del ±5%: 432 / 211 (960×540, 8 chunks) y 179 / 105 (1280×720, 16 chunks).

### Añadido
- **Competición nueva, reducción a LOD:** Zig (`@Vector` de 24 celdas, pares e impares con `@shuffle`) gana a Rust por **×10,6** (563 → 53 µs).
- **Test golden de mallas:** huella CRC de los quads (luz, AO, greedy y LOD) para que ninguna optimización cambie el resultado.
- **Comprobación en tiempo de compilación:** si cambian en Rust las reglas de opacidad o de agua, el build falla en lugar de dejar desfasado el kernel de Zig.
- `zig/kbx.zig` como raíz de la librería Zig.

### Eliminado
- Reducción a LOD en Rust (perdió contra Zig). Antes de competir se optimizó con acceso directo y sin saltos: 614 → 563 µs.
- API `perlin3_ys`, sustituida por el kernel de cuevas fusionado.

### Cambiado
- **Licencia GPL-3.0-or-later:** texto oficial de gnu.org en `LICENSE`, declarado en los metadatos de todos los crates.
- **Nuevo nombre: Kebitx Craft.** El juego pasa a ser el paquete y ejecutable `kebitx-craft`, para no chocar con la CLI `kebitx` del motor de add-ons del mismo ecosistema.

### Corregido
- **Build portable** (sin `target-cpu=native`): `zig cc` no acepta `-march=x86-64`; ahora usa `-mcpu=baseline`.
- **`cargo run --release` sin `-p`** fallaba al haber dos ejecutables en el workspace (el juego y `kbx_bench`). `default-members` lo resuelve.

---

## [0.7.0] - 2026-12-08

Los lenguajes compiten: cada ruta crítica se escribe en varios lenguajes con la misma interfaz y salida idéntica bit a bit, y **el perdedor se borra**.

### Añadido
- Crate **`kbx_native`**: partes en Zig y C, compiladas con el toolchain de Zig desde un `build.rs` que solo usa `std` (cero crates).
- **Zig:** ruido 2D fBm (×3,48 sobre Rust) y ruido 3D de cuevas (×1,85), con `@Vector` de 8 carriles.
- **C:** propagación de luz BFS (×1,36 sobre Rust).
- Crate **`kbx_bench`**: perfilador de subsistemas, línea base para las competiciones.
- **Test golden del mundo:** huella CRC de columnas generadas.
- `-ffp-contract=off` en C, para que clang no fusione `a*b + c` en FMA y redondee distinto que Rust.

### Eliminado
- Ruido 2D y 3D en Rust (perdieron contra Zig).
- Luz en Rust (perdió contra C).
- Shader de spans en ASM (perdió contra Rust ×1,54).
- Mesher en C (empate con Rust; se queda el titular).

### Rendimiento
- Generar una columna: 829 → 526 µs. Luz: 757 → 503 µs.
- 442 / 208 (960×540, 8 chunks) y 185 / 111 (1280×720, 16 chunks).

### Cambiado
- **Zig 0.14** pasa a ser requisito de compilación.

---

## [0.6.0] - 2026-12-08

### Añadido
- **Entidades:** objetos que caen al romper bloques, con física, flotabilidad y atracción hacia el jugador, y que se recogen solos.
- **Inventario** de 36 huecos (barra rápida de 9) con pilas de 64.
- **Crafteo** con 6 recetas propias (tecla E): tablones, piedra, cristal, ladrillos, lámpara y tronco.
- **Modo creativo** (tecla C).
- **Agua dinámica:** fuentes y 7 niveles de flujo. Cae, se extiende con soporte debajo y se retira sin fuente. Cola sin duplicados.
- **Natación.**
- **Fuente bitmap 5×7 propia** y HUD (barra rápida, cantidades, mensajes, pantalla de inventario).
- `--demo world|ui`: escenas de muestra para comprobaciones visuales.

---

## [0.5.0] - 2026-12-08

### Añadido
- **Persistencia:** solo se guardan las columnas modificadas; el resto se regenera desde la semilla.
- **Formato `.kbxc`** (magic, versión, coordenadas, tamaño, CRC-32) con **compresión RLE + varints propia**: unas 30× (32 KB → ~1,1 KB por columna).
- **Escritura atómica:** archivo temporal y renombrado.
- **Guardado asíncrono** en los hilos de streaming. Al cerrar se terminan los guardados pendientes.
- **`level.dat`** en texto (semilla, hora, jugador, inventario). Autoguardado cada 60 s y al salir.
- `--world NAME`, `--no-save`, `--creative`.

---

## [0.4.0] - 2026-12-08

### Añadido
- **LOD:** los chunks lejanos se mallan a media resolución (celdas de 2×2×2). Regla de fronteras para que no aparezcan huecos.
- **Quads comprimidos** de 92 a **16 bytes**.
- **Medición de RAM** del proceso con FFI propia (`K32GetProcessMemoryInfo`).

### Rendimiento
- 321 → 402 FPS (960×540, 8 chunks) y 113 → 172 FPS (1280×720, 16 chunks).
- Mallas con 16 chunks: unos 90 MB → 7,4 MB.

---

## [0.3.0] - 2026-12-08

### Añadido
- **Shader de spans AVX2:** 8 píxeles por iteración, con *gather* de texels y escrituras con máscara. Detección en tiempo de ejecución y ruta escalar idéntica bit a bit, con un test que lo comprueba.
- **Mipmapping por píxel** (cadena 16→1, recortes filtrados por mayoría).
- **Ciclo de día y noche** de 10 minutos, con luz del cielo y de bloques por separado (sin remallar), cielo en degradado, atardecer, sol y luna.
- **Transiciones de bioma** orgánicas y mezcladas.

### Rendimiento
- 282 → 321 FPS; con un solo hilo de render, 57 → 91 FPS.

---

## [0.2.0] - 2026-12-08

### Añadido
- **Iluminación de vóxeles:** cielo y bloques (lámparas), niveles 0–15, exacta sobre una región de 3×3 columnas.
- **Luz suave y ambient occlusion** por vértice.
- **Cuevas** (túneles y cavernas) y **biomas** (llanura, bosque, desierto, tundra).
- **Cave culling** por conectividad de secciones.
- **Streaming asíncrono** en hilos dedicados: 1% low 75 → 154.
- **Rasterizado:** binning por franjas y span exacto por fila.

---

## [0.1.0] - 2026-12-08

### Añadido
- Workspace en Rust con **cero dependencias externas**.
- **Ventana Win32** con FFI propia (`user32`, `gdi32`, `kernel32`).
- **Job system** con pool de hilos persistente.
- **Voxel engine:** columnas de 16×128×16, ruido propio, terreno y árboles, greedy meshing, streaming y raycast DDA.
- **Rasterizador por CPU** multihilo: z-buffer, texturas con corrección de perspectiva, alpha test y niebla.
- **Texturas procedurales** propias.
- **Jugador:** física, colisiones, salto, vuelo, romper y colocar bloques.
- **Benchmark reproducible** (`--bench`) con 1% y 0.1% low, y **encoder PNG propio** (`--shot`).

### Rendimiento
- 441 FPS (960×540, 8 chunks) y 231 FPS (1280×720, 16 chunks), sin GPU.
