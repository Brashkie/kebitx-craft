<div align="center">

# ⬛ KEBITX CRAFT

### Motor sandbox de vóxeles nativo · sin dependencias · renderizado 100% por CPU

*Native code. Maximum performance. No unnecessary dependencies.*

<sub>Parte del ecosistema <b>Kebitx</b> · ver también <a href="https://github.com/Brashkie/kebitx"><b>kebitx</b></a>, el motor semántico para add-ons de Bedrock</sub>

<br>

![Rust](https://img.shields.io/badge/Rust-2024-B7410E?style=for-the-badge&logo=rust&logoColor=white)
![Zig](https://img.shields.io/badge/Zig-0.14-F7A41D?style=for-the-badge&logo=zig&logoColor=white)
![C](https://img.shields.io/badge/C-C11-00599C?style=for-the-badge&logo=c&logoColor=white)
![Dependencies](https://img.shields.io/badge/dependencias-0-2EA043?style=for-the-badge)
![GPU](https://img.shields.io/badge/GPU-no%20necesaria-6E40C9?style=for-the-badge)
![Version](https://img.shields.io/badge/versión-0.7.1-1F6FEB?style=for-the-badge)
![License](https://img.shields.io/badge/licencia-GPL--3.0-A42E2B?style=for-the-badge)

<br>

<img src="docs/images/hero.png" alt="Paisaje de Kebitx Craft renderizado solo con la CPU" width="100%">

<sub>Captura real: 1280×720, 16 chunks de distancia, <b>sin GPU</b>, ~180 FPS en un i5-10400.</sub>

</div>

---

## ✨ Qué es Kebitx Craft

Kebitx Craft es un **motor de juego de vóxeles escrito desde cero**: mundo procedural infinito, cuevas, biomas, iluminación, agua que fluye, ciclo de día y noche, inventario, crafteo y guardado del mundo.

No es una versión "mejorada" de otro juego. Es una **arquitectura propia** pensada para exprimir el hardware y funcionar en cualquier ordenador, **incluso sin tarjeta gráfica**: cada píxel se calcula en la CPU, en todos los núcleos, con instrucciones SIMD.

<table>
<tr>
<td align="center" width="33%"><h3>0</h3>crates externos<br><sub>solo <code>std</code> + FFI propia al SO</sub></td>
<td align="center" width="33%"><h3>~440 FPS</h3>960×540 · 8 chunks<br><sub>sin GPU · 1% low ~210</sub></td>
<td align="center" width="33%"><h3>48 MB</h3>RAM del proceso<br><sub>quads de 16 bytes</sub></td>
</tr>
</table>

---

## 🖼️ Galería

<table>
<tr>
<td width="50%"><img src="docs/images/sunset.png" alt="Atardecer"><br><sub><b>Día y noche</b>: cielo en degradado, sol, luna y atardecer, sin remallar nada.</sub></td>
<td width="50%"><img src="docs/images/cave.png" alt="Cueva"><br><sub><b>Cuevas e iluminación</b>: la luz entra por la boca y se apaga hacia dentro; AO por vértice.</sub></td>
</tr>
<tr>
<td><img src="docs/images/desert.png" alt="Desierto"><br><sub><b>Biomas</b>: desierto con cactus, con bordes orgánicos y mezclados.</sub></td>
<td><img src="docs/images/tundra.png" alt="Tundra"><br><sub><b>Tundra</b>: nieve, árboles dispersos y mipmapping (sin parpadeo a distancia).</sub></td>
</tr>
<tr>
<td><img src="docs/images/water.png" alt="Agua dinámica"><br><sub><b>Agua dinámica y entidades</b>: cascada desde un pilar y objetos que flotan.</sub></td>
<td><img src="docs/images/crafting.png" alt="Inventario y crafteo"><br><sub><b>Inventario y crafteo</b>: interfaz y fuente bitmap dibujadas desde cero.</sub></td>
</tr>
</table>

---

## 🧭 Filosofía

| Principio | En la práctica |
|---|---|
| **Zero-Dependency** | Cero crates de crates.io. Ventana, entrada y memoria con FFI escrita a mano contra `user32`, `gdi32` y `kernel32`. Encoder PNG, compresión, formato de mundo y fuente de texto propios. |
| **Native-First** | Sin Vulkan, OpenGL, DirectX ni wgpu. El renderizador es un rasterizador por CPU con AVX2. |
| **Performance-First** | Nada entra sin medirse. Benchmark reproducible (`--bench`) con FPS medio, **1% low**, **0.1% low** y RAM. |
| **Los lenguajes compiten** | Rust, Zig, C y Assembly (**nunca C++**) se enfrentan en cada ruta crítica. Gana el más rápido con salida idéntica bit a bit, y **el perdedor se borra**. |

---

## ⚔️ Competición de lenguajes

Cada ruta crítica la ocupa el lenguaje que demostró ser el más rápido.

| Ruta crítica | Ganador | Ventaja sobre el rival |
|---|:-:|---|
| Ruido 2D (terreno y biomas) | ⚡ **Zig** | ×3,48 sobre Rust |
| Cuevas (ruido 3D) | ⚡ **Zig** | ×1,85 sobre Rust |
| Reducción a LOD | ⚡ **Zig** | **×10,6** sobre Rust |
| Propagación de luz | 🔧 **C** | ×1,36 sobre Rust, y luego ×2,1 más optimizando el propio C |
| Shader de píxeles (AVX2) | 🦀 **Rust** | ×1,54 sobre ASM escrito a mano |
| Greedy meshing | 🦀 **Rust** | empate con C → se queda el titular |

📄 Reglas, metodología y todas las mediciones en **[docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md)**.

---

## 🏗️ Arquitectura

```mermaid
flowchart LR
    subgraph Streaming["🧵 Hilos de streaming (asíncronos)"]
        direction TB
        GEN["Generación<br/>⚡ Zig: ruido 2D + cuevas"] --> LIGHT["Luz 3×3 columnas<br/>🔧 C: BFS"]
        LIGHT --> LOD["Reducción a LOD<br/>⚡ Zig"]
        LIGHT --> MESH["Greedy meshing + AO<br/>🦀 Rust"]
        LOD --> MESH
        DISK[("💾 .kbxc<br/>RLE propio")] <--> GEN
    end

    subgraph Frame["🖥️ Cada frame (todos los núcleos)"]
        direction TB
        VIS["Cave culling<br/>BFS de secciones"] --> GEO["Geometría<br/>culling · clip · binning"]
        GEO --> RAS["Rasterizado por franjas<br/>🦀 AVX2 · mipmaps · niebla"]
        RAS --> WIN["Ventana Win32<br/>FFI propia"]
    end

    MESH -- "quads de 16 bytes" --> VIS
```

| Crate | Responsabilidad |
|---|---|
| `kebitx-craft` | El juego (`kebitx-craft.exe`): bucle, jugador, entidades, inventario, crafteo, HUD, día y noche, guardado |
| `kbx_voxel` | Mundo: chunks, generación, luz, LOD, meshing, streaming, agua, persistencia |
| `kbx_render` | Rasterizador por CPU, shader de spans AVX2 y escalar, texturas y mipmaps |
| `kbx_native` | Ganadores no-Rust: **Zig** (ruido, LOD) y **C** (luz), compilados con el toolchain de Zig |
| `kbx_platform` | Ventana, entrada y memoria con FFI Win32 propia |
| `kbx_jobs` | Pool de hilos persistente |
| `kbx_math` | Vectores |
| `kbx_bench` | Perfilador de subsistemas |

<details>
<summary><b>🔍 Cómo funciona por dentro</b></summary>

<br>

**Mundo**
- Bloques de 1 byte, columnas de 16×128×16.
- Biomas por temperatura y humedad.
- Cuevas: túneles donde dos campos de ruido 3D se anulan, y cavernas que se ensanchan con la profundidad.

**Luz**
- Cielo y bloques, niveles 0–15.
- Como la luz llega como mucho a 15 bloques, se calcula **exacta** sobre una región de 3×3 columnas al mallar, sin estado global.

**Mallado**
- Greedy meshing con luz suave y AO por vértice.
- **LOD** a media resolución para chunks lejanos, sin huecos en las fronteras.
- Quads comprimidos a **16 bytes**.

**Streaming**
- Generación, carga, mallado y guardado en hilos dedicados, sin bloquear nunca el frame.
- Búferes reciclados en un pool.

**Render**
- **Cave culling** por conectividad de secciones, con orden de cerca a lejos.
- **Binning** por franjas de pantalla y **span exacto** por fila.
- **Shader AVX2** de 8 píxeles por iteración, con *gather* de texels.
- **Mipmapping** por píxel.

**Agua**
- Autómata celular con niveles 1–8.
- Cola sin duplicados y trabajo acotado por tick.

**Persistencia**
- Solo se guardan las columnas modificadas: el resto se regenera desde la semilla.
- Formato `.kbxc` con CRC-32 y RLE (unas **30×** de compresión).
- Escritura atómica y autoguardado.

</details>

---

## 📊 Rendimiento

Intel i5-10400 (6 núcleos / 12 hilos) · **sin usar la GPU** · `--bench 600`, volando sobre el terreno mientras se generan chunks nuevos.

| Configuración | FPS medio | 1% low | 0.1% low | RAM | Carga inicial |
|---|---:|---:|---:|---:|---:|
| 960×540 · 8 chunks | **~440** | ~210 | ~190 | 50 MB | 113 ms |
| 1280×720 · 16 chunks | **~180** | ~105 | ~100 | 92 MB | 368 ms |

<details>
<summary><b>📈 Evolución por versión</b></summary>

<br>

| Versión | 960×540 · 8 chunks | 1280×720 · 16 chunks | Cambio principal |
|---|---:|---:|---|
| 0.1 | 441 / 209 | 231 / 138 | Base, sin luz ni cuevas |
| 0.2 | 282 / 154 | 115 / 76 | Luz, AO, cuevas y biomas (más geometría) |
| 0.3 | 321 / 181 | 113 / 76 | AVX2, mipmaps, día y noche |
| 0.4 | 402 / 162 | 172 / 92 | LOD y quads de 16 bytes |
| 0.6 | 415 / 184 | 160 / 97 | Entidades, agua y crafteo |
| 0.7 | 442 / 208 | 185 / 111 | Ruido en Zig y luz en C |
| 0.7.1 | 432 / 211 | 179 / 105 | Carga ×1,2 más rápida (LOD en Zig, luz ×2,1); FPS igual dentro del ±5% |

<sub>Formato: FPS medio / 1% low. Detalle completo en el <a href="CHANGELOG.md">CHANGELOG</a>.</sub>

</details>

---

## 🚀 Empezar

**Requisitos (Windows)**
- [Rust](https://rustup.rs) estable ≥ 1.85.
- [Zig 0.14](https://ziglang.org/download/) en el `PATH`. Compila las partes en Zig y en C; no hace falta Visual C++ ni MinGW para eso.

```sh
cargo run --release                       # juega (el mundo se guarda en saves/world)
cargo run --release -- --world isla       # otro mundo
cargo run --release -- --creative         # modo creativo
cargo test --release                      # 18 tests, con huellas golden
cargo run --release -p kbx_bench          # perfil de subsistemas
cargo run --release -- --bench 600        # benchmark reproducible
```

### 🎮 Controles

| Tecla | Acción | Tecla | Acción |
|---|---|---|---|
| **W A S D** | Moverse | **E** | Inventario y crafteo |
| **Ratón** | Mirar | **↑ ↓ Enter** | Elegir receta / craftear |
| **Clic izq. / der.** | Romper / colocar | **C** | Creativo / supervivencia |
| **Espacio** | Saltar / nadar / subir | **F** | Volar |
| **Shift / Ctrl** | Bajar / correr | **T** (mantener) | Adelantar el tiempo ×60 |
| **1 – 9** | Barra rápida | **V / M** | AVX2 o escalar / mipmaps |
| **Esc** | Soltar ratón / cerrar | | |

<details>
<summary><b>⚙️ Opciones de línea de comandos</b></summary>

<br>

| Opción | Descripción |
|---|---|
| `--world NAME` | Mundo a cargar o crear en `saves/NAME` (por defecto `world`) |
| `--no-save` | No leer ni escribir nada en disco |
| `--creative` | Empezar en modo creativo |
| `--seed N` | Semilla para mundos nuevos (por defecto 1337) |
| `--res WxH` | Resolución interna (por defecto 960x540) |
| `--dist N` | Distancia de visión en chunks (por defecto 8) |
| `--lod N` | Chunks a partir de los cuales se usa LOD (0 = desactivado) |
| `--threads N` | Hilos de render |
| `--time T` | Hora inicial: 0 amanecer · 0.25 mediodía · 0.5 atardecer · 0.75 medianoche |
| `--no-simd` / `--no-mips` | Rasterizador escalar / sin mipmaps (para comparar) |
| `--bench N` | Benchmark reproducible de N frames (no guarda, salvo que se pase `--world`) |
| `--shot FILE.png` | Con `--bench`, captura del último frame |
| `--view X,Y,Z,YAW,PITCH` | Cámara fija |
| `--demo world\|ui` | Escena de muestra: agua y objetos, o pantalla de crafteo |

</details>

---

## 🗺️ Roadmap

- [x] **0.1**: Plataforma Win32 propia, job system, voxel engine, rasterizador CPU
- [x] **0.2**: Iluminación, AO, cuevas, biomas, cave culling, streaming asíncrono
- [x] **0.3**: Rasterizador AVX2, mipmapping, ciclo de día y noche
- [x] **0.4**: LOD, quads de 16 bytes, medición de RAM
- [x] **0.5**: Persistencia con formato y compresión propios
- [x] **0.6**: Entidades, inventario, crafteo, agua dinámica, natación
- [x] **0.7**: Competición de lenguajes: Zig y C en las rutas críticas
- [ ] **0.8**: Multijugador con protocolo cliente-servidor propio
- [ ] **0.9**: Linux (X11/Wayland directo), criaturas, agua translúcida, API de extensiones
- [ ] **1.0**: Primera versión estable

---

## ⚠️ Limitaciones conocidas

- **Agua:** es opaca y ocupa el bloque entero; el agua que fluía al guardar queda quieta al recargar, hasta que algo cambia cerca.
- **Entidades:** solo hay objetos; aún no hay criaturas.
- **Plataforma:** de momento solo Windows.

---

## 📜 Licencia

Copyright © 2026 **Brashkie**.

Kebitx Craft es software libre: puedes redistribuirlo y modificarlo bajo los términos de la **GNU General Public License**, versión 3 o (a tu elección) cualquier versión posterior. Consulta el archivo [LICENSE](LICENSE).

En la práctica: puedes usarlo, estudiarlo, modificarlo y compartirlo. Si distribuyes una versión modificada, también debe ser GPL y con su código fuente disponible.

---

<div align="center">

<sub>Kebitx Craft es un proyecto independiente. No está afiliado a Mojang Studios ni a Microsoft, ni usa ninguno de sus recursos (código, texturas, sonidos ni nombres). Todo el arte, incluidas las texturas y la fuente, se genera por código.</sub>

</div>
