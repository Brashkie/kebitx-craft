<div align="center">

# ⬛ KEBITX CRAFT

### Motor sandbox de vóxeles nativo · sin dependencias · renderizado 100% por CPU

*Native code. Maximum performance. No unnecessary dependencies.*

<sub>Parte del ecosistema <b>Kebitx</b> · ver también <a href="https://github.com/Brashkie/kebitx"><b>kebitx</b></a>, el motor semántico para add-ons de Bedrock</sub>

<br>

[![CI](https://github.com/Brashkie/kebitx-craft/actions/workflows/ci.yml/badge.svg)](https://github.com/Brashkie/kebitx-craft/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Brashkie/kebitx-craft?label=release&color=1F6FEB)](https://github.com/Brashkie/kebitx-craft/releases/latest)

![Rust](https://img.shields.io/badge/Rust-2024-B7410E?style=for-the-badge&logo=rust&logoColor=white)
![Zig](https://img.shields.io/badge/Zig-0.14-F7A41D?style=for-the-badge&logo=zig&logoColor=white)
![C](https://img.shields.io/badge/C-C11-00599C?style=for-the-badge&logo=c&logoColor=white)
![ASM](https://img.shields.io/badge/ASM-x86--64-6E4C13?style=for-the-badge&logo=assemblyscript&logoColor=white)
![Fortran](https://img.shields.io/badge/Fortran-2018-734F96?style=for-the-badge&logo=fortran&logoColor=white)
![Dependencies](https://img.shields.io/badge/dependencias-0-2EA043?style=for-the-badge)
![GPU](https://img.shields.io/badge/GPU-no%20necesaria-6E40C9?style=for-the-badge)
![Version](https://img.shields.io/badge/versión-1.19.0-1F6FEB?style=for-the-badge)
![License](https://img.shields.io/badge/licencia-GPL--3.0-A42E2B?style=for-the-badge)

<br>

<img src="docs/images/hero.png" alt="Paisaje de Kebitx Craft renderizado solo con la CPU" width="100%">

<sub>Captura real: 1280×720, 16 chunks de distancia, <b>sin GPU</b>, ~190 FPS en un i5-10400.</sub>

</div>

---

## ✨ Qué es Kebitx Craft

Kebitx Craft es un **motor de juego de vóxeles escrito desde cero**: mundo procedural infinito, cuevas, biomas, luz de color, agua translúcida que fluye, nubes, ciclo de día y noche, **criaturas propias**, **sonido sintetizado**, inventario, crafteo, menú de ajustes, guardado del mundo y **multijugador con chat** sobre un servidor dedicado.

No es una versión "mejorada" de otro juego. Es una **arquitectura propia** pensada para exprimir el hardware y funcionar en cualquier ordenador, **incluso sin tarjeta gráfica**: cada píxel se calcula en la CPU, en todos los núcleos, con instrucciones SIMD.

<table>
<tr>
<td align="center" width="33%"><h3>0</h3>crates externos<br><sub>solo <code>std</code> + FFI propia al SO</sub></td>
<td align="center" width="33%"><h3>~395 FPS</h3>960×540 · 8 chunks<br><sub>sin GPU · 1% low ~180</sub></td>
<td align="center" width="33%"><h3>79 MB</h3>RAM del proceso<br><sub>quads de 16 bytes</sub></td>
</tr>
</table>

---

## 🎨 Identidad visual propia

Desde la v0.9, Kebitx Craft tiene un estilo visual propio, pensado para no parecerse a ningún otro juego de bloques y calculado entero en la CPU:

- **Luz de color:** el sol es cálido, las sombras toman el azul del cielo y las lámparas dan una luz ámbar. Al atardecer todo vira a naranja; de noche, a azul luna.
- **Sombreado por dirección del sol:** las caras se iluminan según dónde está el sol en cada momento, no con un sombreado fijo por eje.
- **Agua translúcida**, con la superficie a la altura de su nivel: se dibuja en una segunda pasada con mezcla alfa, sin escribir profundidad, así que se ve el fondo y lo que hay detrás.
- **Nubes pintadas:** una capa de nubes suaves a 118 bloques de altura que se mueve con el viento y toma el color del cielo: blancas a mediodía y rosadas al atardecer.
- **Gradación de color y viñeta:** curva de tono con luces cálidas y sombras frías, como en un etalonaje de cine (tecla **G** para compararlo).
- **Texturas rediseñadas:** piedra en capas, pradera con flores, arena con ondas, agua con cáusticas, ladrillo de terracota, lámparas de cristal ámbar. Todas generadas por código y repetibles sin costuras.

Todo esto cuesta **~0,25 ms por frame**: las nubes usan aritmética entera de punto fijo y se saltan el cielo despejado, y la gradación procesa los canales rojo y azul en una sola multiplicación. Un test comprueba que el resultado es idéntico a la fórmula canal por canal.

---

## 🌅 Modo Vivid

<img src="docs/images/vivid_dusk.png" alt="Atardecer en modo Vivid: sombras largas, bruma y resplandor del sol" width="100%">

Iluminación moderna, **opcional y todavía sin GPU**. Se activa en el menú (**VIVID VISUALS**), con la tecla **L** o con `--vivid`.

<table>
<tr>
<td width="50%"><img src="docs/images/vivid_sea.png" alt="Mar con reflejos"><br><sub><b>Agua</b>: olas, reflejos del cielo y de la costa, color según la profundidad y brillos del sol.</sub></td>
<td width="50%"><img src="docs/images/vivid_night.png" alt="Lámparas de noche"><br><sub><b>Luces que se mueven</b>: la lámpara de tu mano y las lucernas alumbran lo que tienen cerca.</sub></td>
</tr>
</table>

- **Sombras** del sol y de la luna que giran con la hora, con bordes suaves. También las proyectan las criaturas, los jugadores (tú incluido), los objetos y los bloques que caen.
- **Luces que respetan las paredes:** la luz de una lámpara en movimiento dobla por las puertas y se queda en su habitación.
- **El agua refleja todo el mundo**, también lo que no está en pantalla: se dibuja el mundo visto desde debajo del agua, a un cuarto de los píxeles.
- **Resplandor** en las lámparas y el sol, **rayos** entre las montañas, bruma con el color del cielo y curva de tono de cine.
- **Cómo va tan rápido:** primero se guarda qué hay en cada píxel, y luego se ilumina **una sola vez**, de 8 en 8 píxeles, en C con AVX2. El mapa de sombras se conserva entre frames.

| i5-10400, sin GPU | Clásico | Vivid |
|---|---:|---:|
| Volando · 1280×720 · 16 chunks | ~185 FPS | **~134 FPS** |
| Volando · 960×540 · 8 chunks | ~380 FPS | **~250 FPS** |
| Mar abierto · 1280×720 · 16 chunks | ~312 FPS | **~126 FPS** |

Necesita un procesador con AVX2 (casi todos desde 2013) y unos 15 MB más de RAM.

---

## 🌳 Bosques de verdad

<img src="docs/images/forest.png" alt="Abedules, un roble viejo y arbustos en modo Vivid" width="100%">

Cada árbol **crece con su propia forma**: altura, inclinación, ramas y copa salen de la semilla del mundo y de su sitio.

- **Diez plantas:** robles, robles viejos de copas enormes, abedules, pinos, árboles de copa plana en los llanos secos, sauces, árboles secos, arbustos, cactus y rocas con musgo.
- **Cada bioma, lo suyo:** pinos nevados en la tundra, manchas de abedules y de hojas de otoño en los bosques.
- Las copas cruzan de un chunk a otro sin cortes, y en la hierba, la arena y la nieve ya no se ve la cuadrícula de la textura.
- Tres maderas y cinco tipos de hojas, que también puedes usar para construir.

---

## 🏞️ Un mundo que cambia solo

<img src="docs/images/rain.png" alt="Lluvia en modo Vivid, con el cielo cubierto" width="100%">

- **Clima:** la lluvia llega, cubre el cielo, acerca la niebla y se va. En la tundra y en las cumbres **nieva**; en el desierto no cae nada. Las gotas se paran en los tejados y bajo techo se oyen lejos.
- **Arena con física:** sin apoyo cae, se hunde despacio en el agua y se amontona donde aterriza. ¡Cuidado al cavar debajo!
- **Agua** que fluye, baja de altura al alejarse, cae en cascada y se seca sin su fuente. Si sales a medias, sigue fluyendo al volver.
- **Hierba** que se extiende a la tierra de al lado y muere si la tapas, y **hojas** que se secan cuando talas el árbol.
- En el multijugador lo simula el servidor, igual para todos.

---

## 🌿 Vida y sonido

<img src="docs/images/creatures.png" alt="Musguitos, galápagos, liebres de nieve, un ciervo helecho, zorros del ocaso, guijarros vivos, escarabajos y dos búhos" width="100%">

**Trece criaturas originales**, todas pacíficas, y las que traigan los add-ons ([ejemplo](modding/addons/critters.yaml)). Cada una vive en su terreno y tiene su carácter:

| | Criatura | Dónde | Cómo es |
|:-:|---|---|---|
| 🌿 | **Musguito** (*mossling*) | Hierba, de día | Curioso: si te acercas, te mira. Si le pegas, huye piando. |
| 🏜️ | **Saltaduna** (*dunehopper*) | Arena, de día | Tímida: avanza a saltos y escapa antes de que llegues. |
| ❄️ | **Cuernoescarcha** (*frosthorn*) | Nieve, de día | Grande, lanudo y lento: vuelve con su manada y no huye si le pegas. |
| 🏮 | **Lucerna** (*glimmer*) | Hierba y árboles, de noche | Vuela y brilla con luz propia; acude a las lámparas y se va al amanecer. |
| 🦌 | **Ciervo helecho** (*fernstag*) | Hierba, de día | Va en manada y sale corriendo si le pegas. |
| 🪨 | **Guijarro** (*pebblet*) | Piedra y rocas, de día | Una piedrecita curiosa con musgo en la cabeza. |
| 🐦 | **Alondra** (*skylark*) | Hierba y árboles, de día | Vuela en bandada y canta. |
| 🐟 | **Aletín** (*finling*) | Agua, de día | Nada en banco y no sale del agua. |
| 🐢 | **Galápago** (*shellback*) | Arena, de día | Lento y tranquilo. |
| 🦊 | **Zorro del ocaso** (*duskfox*) | Hierba y nieve, de noche | Curioso y rápido; ladra a lo lejos. |
| 🦉 | **Alasilente** (*hushwing*) | Sobre los bosques, de noche | Un búho de disco pálido y ojos ámbar; ulula dos veces. |
| 🐇 | **Copo** (*snowpuff*) | Nieve, de día | Una liebre blanca de orejas largas: escapa a saltos. |
| 🪲 | **Escarabajo zarza** (*bramblebeetle*) | Musgo y hierba, de día | Diminuto y curioso, con un caparazón que pasa del verde al violeta. |

No hay dos iguales: cada una tiene su tamaño, y una de cada seis es una cría.

<img src="docs/images/night.png" alt="Lucernas brillando sobre la pradera de noche" width="100%">

- Las de tierra suben escalones, no se meten en el agua ni se tiran por precipicios.
- Usan la misma física de colisiones que el jugador y se dibujan con cajas animadas, como los avatares.
- **En el multijugador las simula el servidor** para todos: cada jugador recibe las que tiene cerca 10 veces por segundo, suavizadas entre actualizaciones. Los golpes se validan por alcance en el servidor.

**El sonido se sintetiza entero por código al arrancar**: no hay ni un solo archivo de audio en el proyecto.
- Cada material (piedra, tierra, arena, madera, cristal, hojas y nieve) tiene su sonido al romper, al colocar y al pisarlo. Hay además chapoteo, recoger objetos, clic, aviso de chat y la voz de cada criatura.
- Se combinan ruido filtrado, envolventes y osciladores, con 3 variantes por sonido para que no se repitan.
- Un mezclador en su propio hilo mantiene ~29 ms de audio **estéreo** en cola: `winmm.dll` con FFI propia en Windows, y en Linux, el protocolo de PulseAudio (que también habla PipeWire) por su socket o, si no hay servidor de sonido, ALSA directamente con el kernel. Sin `libpulse` ni `libasound`. Cada sonido del mundo baja con la distancia y suena hacia el lado de donde viene.
- `--sound-test sonidos.wav` escribe todos los sonidos a un WAV para escucharlos sin jugar.

<img src="docs/images/menu.png" alt="Menú de pausa: pestaña del jugador con la vista previa del avatar" width="100%">

**Menú de pausa (Esc)** con ratón o teclado, en tres pestañas:
- **Juego:** distancia de visión, cámara, sensibilidad e inversión del ratón, volumen y contador de FPS.
- **Vídeo:** modo Vivid, campo de visión, nubes y gradación de color.
- **Jugador:** piel, pelo, chaqueta, bufanda y pantalón, con la vista previa de tu avatar, y un botón para un aspecto al azar.
- Interruptores y barras que se arrastran con el ratón; debajo, una línea dice qué hace cada ajuste.
- Los cambios se aplican al momento y se guardan en `kebitx-craft.cfg`.
- En un mundo local el juego se detiene; en línea sigue, porque el servidor no espera.
- Si la ventana pierde el foco, el menú se abre solo.

---

## 🧩 Mods

Hay **dos niveles**, y los dos acaban en código máquina:

| | 📄 Add-ons en YAML o TOML | ⚙️ Mods nativos |
|---|---|---|
| Para | Cualquiera, con un editor de texto | Quien quiere control total del hardware |
| Se escribe en | Reglas: "cuando pase esto, haz aquello" | C, Zig, Rust o ensamblador |
| Seguridad | Solo hace lo que el motor permite y no puede colgar el juego | Cada uno en **su propio proceso**, sin permiso para escribir archivos ni abrir programas |

### 📄 Add-ons en YAML o TOML

```yaml
blocks:
  moonstone:
    light: 11
    texture: {pattern: tiles, colors: ["#a8c8f0", "#5878b0"]}
on:
  - event: broken
    if: block == stone && y < 40
    do: {give: moonstone}
```

Un compilador propio los convierte en **x86-64** al abrir el mundo, en menos de 0,2 ms: van **×11 más rápido que interpretados** y a ×1,5 de C optimizado. En otras CPUs (ARM64) los ejecuta un intérprete que hace exactamente lo mismo: una prueba compara los dos en 4.000 programas aleatorios.
- Añaden reglas, comandos del chat, recetas, **bloques nuevos** con su textura (que pueden brillar, ser transparentes o caer), **criaturas nuevas** con su propio cuerpo y **construcciones** que aparecen en el mundo.
- **En un servidor funcionan para todos:** cada jugador recibe los bloques y las recetas al entrar, sin instalar nada.
- Sus variables **se guardan con el mundo**.
- Los errores se avisan con su línea y columna, y los `.json` de antes siguen sirviendo.

📄 Guía completa y siete ejemplos en **[modding/addons/README.md](modding/addons/README.md)**.

### ⚙️ Mods nativos

Un mod es una biblioteca nativa con una interfaz C, así que se escribe en **cualquiera de los cuatro lenguajes del motor**. Hay un ejemplo de cada uno: una esfera con `/sphere` en C, un pregonero en Zig, un pastor de musguitos en Rust y un minero con suerte en ensamblador.

```c
static void hello(const KbxApi *api) { api->log(api->ctx, "hola desde un mod"); }
```

Pueden leer y cambiar el mundo, reaccionar a lo que hace el jugador, añadir comandos al chat, dar objetos, cambiar la hora y el clima, y hacer aparecer criaturas. Se copian en la carpeta `mods`, y funcionan en mundos locales y en el servidor dedicado.

**Si un mod falla, solo cae él.** Corre en otro proceso, así que no puede tocar la memoria del juego; si se cierra o tarda más de 4 segundos, el juego lo avisa y sigue. Antes de cargarlo, ese proceso renuncia a sus permisos. Una llamada cuesta ~15 µs.

📄 Guía, ejemplos e instrucciones en **[modding/README.md](modding/README.md)**.

---

## 🧍 Tu avatar

<img src="docs/images/avatar.png" alt="El avatar de frente: chaqueta con cremallera, bufanda, cinturón y botas" width="100%">

Un explorador propio: chaqueta con cremallera y bolsillos, bufanda, mochila, cinturón, botas y su propio pelo.
- **Lo vistes tú** en el menú (**Jugador**): 6 tonos de piel, 7 de pelo, 8 chaquetas, 8 bufandas y 4 pantalones. Los demás te ven así en línea.
- **Se mueve:** brazos y piernas al andar, la bufanda ondea, respira cuando está quieto y la cabeza sigue tu mirada.
- **Te puedes ver:** **F5** pone la cámara detrás de ti o de frente, y se acerca sola si hay una pared en medio.
- Cuesta lo mismo que antes: sus texturas van detrás de las de los bloques, sin gastar ninguno de sus 256 números.

---

## 🌐 Multijugador

<img src="docs/images/multiplayer.png" alt="Tres jugadores en línea, cada uno con su aspecto y su nombre encima" width="100%">

```sh
# En el PC que hace de servidor (puerto 25599 por defecto)
cargo run --release -- --server --world mi_mundo

# Cada jugador
cargo run --release -- --connect 192.168.1.50 --name Brashkie
```

- **Protocolo binario propio sobre TCP:** solo `std::net`, mensajes con longitud prefijada, *handshake* con versión de protocolo, y decodificación que rechaza cualquier entrada mal formada sin caerse (probado con entradas hostiles).
- **Servidor dedicado y autoritativo, sin ventana:**
  - Valida cada edición (alcance, bloque permitido, objetivo). Si una no es válida, corrige al cliente.
  - Simula el agua para todos.
  - Carga el mundo alrededor de **todos** los jugadores a la vez y lo guarda (autoguardado y comandos de consola `list`, `say`, `kick`, `ban`, `unban`, `bans`, `weather`, `save` y `stop`).
- **Preparado para abrirse a Internet** ([guía del servidor](docs/SERVER.md)):
  - límite de jugadores (`--max-players`, 32 por defecto) y de 4 conexiones por dirección;
  - 10 segundos para saludar, o fuera;
  - un presupuesto de bytes leídos, de ediciones (20 por segundo) y de golpes (10 por segundo);
  - las posiciones que no son números desconectan, y nadie se mueve más rápido que volando: el servidor le sigue a esa velocidad, así que teletransportarse no sirve para editar lejos ni para obligarle a generar mundo;
  - baneos por dirección, guardados en `bans.txt`.
  - Cada caso está probado con sockets reales en `crates/kbx_net/tests/security.rs`.
- **Solo viaja lo necesario:** el terreno es determinista a partir de la semilla, así que el servidor envía **únicamente las columnas modificadas**, comprimidas con el formato `.kbxc` (~1–3 KB cada una). Todo lo demás lo genera cada cliente.
- **Jugadores visibles:** cada uno con el aspecto que eligió en el menú. Movimiento interpolado, nombre flotante, la cabeza mira donde mira el jugador, y hora del día y clima sincronizados.
- **Chat:** **Enter** para escribir. Acepta tildes, `ñ`, `¡` y `¿`, con la fuente bitmap propia. El servidor limpia cada línea (sin caracteres de control, máximo 120) y frena el spam (5 líneas seguidas y luego 1 por segundo). Hay comandos locales: `/help`, `/seed`, `/pos`, `/time`, `/weather` y `/mods`.
- **Probado de punta a punta:** un test arranca un servidor real y tres clientes sobre TCP local y comprueba entradas y salidas, nombres duplicados, ediciones compartidas, correcciones, posiciones, chat, el límite de spam y la entrega de columnas modificadas a quien entra tarde.

---

## 🖼️ Galería

<table>
<tr>
<td width="50%"><img src="docs/images/sunset.png" alt="Atardecer"><br><sub><b>Atardecer</b>: luz naranja, nubes rosadas y bruma; la hora cambia sin remallar nada.</sub></td>
<td width="50%"><img src="docs/images/cave.png" alt="Cueva"><br><sub><b>Cuevas e iluminación</b>: la luz entra por la boca y se apaga hacia dentro; AO por vértice.</sub></td>
</tr>
<tr>
<td><img src="docs/images/desert.png" alt="Desierto"><br><sub><b>Biomas</b>: desierto con cactus, con bordes orgánicos y mezclados.</sub></td>
<td><img src="docs/images/tundra.png" alt="Tundra"><br><sub><b>Tundra</b>: nieve, pinos cónicos y mipmapping (sin parpadeo a distancia).</sub></td>
</tr>
<tr>
<td><img src="docs/images/water.png" alt="Agua dinámica"><br><sub><b>Agua translúcida y dinámica</b>: cascada desde un pilar que se ve a través del agua, y objetos que flotan.</sub></td>
<td><img src="docs/images/crafting.png" alt="Inventario y crafteo"><br><sub><b>Inventario y crafteo</b>: interfaz y fuente bitmap dibujadas desde cero.</sub></td>
</tr>
</table>

---

## 🧭 Filosofía

| Principio | En la práctica |
|---|---|
| **Zero-Dependency** | Cero crates de crates.io. En Windows, ventana, entrada y memoria con FFI escrita a mano contra `user32`, `gdi32` y `kernel32`; en Linux, el protocolo X11 hablado directamente por el socket, sin `libX11`. Encoder PNG, compresión, formato de mundo y fuente de texto propios. |
| **Native-First** | Sin Vulkan, OpenGL, DirectX ni wgpu. El renderizador es un rasterizador por CPU con AVX2. |
| **Performance-First** | Nada entra sin medirse. Benchmark reproducible (`--bench`) con FPS medio, **1% low**, **0.1% low** y RAM. |
| **Los lenguajes compiten** | Rust, Zig, C, Assembly y Fortran (**nunca C++**) se enfrentan en cada ruta crítica. Gana el más rápido con salida idéntica bit a bit, y **el perdedor se borra**. |

---

## ⚔️ Competición de lenguajes

Cada ruta crítica la ocupa el lenguaje que demostró ser el más rápido.

| Ruta crítica | Ganador | Ventaja sobre el rival |
|---|:-:|---|
| Rayos de sol (Vivid) | 🔧 **C** | ×1,11 sobre Fortran, ×2,5 sobre Rust |
| Ruido 2D (terreno y biomas) | ⚡ **Zig** | **×5,4** sobre la versión anterior gracias a una fórmula nueva; con ella, C a un 5%, Fortran ×1,9, Rust ×3,5 (ronda 25) |
| Cuevas (ruido 3D) | ⚡ **Zig** | unas ×28 sobre la versión de la 1.12, tras dos fórmulas nuevas; ASM a un 21%, C a un 39%, Rust ×2, Fortran ×2,7 (ronda 28) |
| Reducción a LOD | ⚙️ **ASM** (SSE4.1) | ×5,7 sobre la anterior en Zig gracias a una fórmula nueva; con ella, Zig a un 11%, C a un 23%, Rust a un 34%, Fortran ×14 (ronda 27) |
| **Propagación de luz** | 🟪 **Fortran** | **×20** sobre la versión anterior en C gracias a una fórmula nueva; con ella, Zig y C a un 1%, ASM a un 5%, Rust ×1,6 (ronda 23) |
| Huecos de cada sección | ⚡ **Zig** | ×6 sobre la versión anterior en Rust; con la fórmula nueva, Fortran a un 20%, Rust a un 25% (ronda 24) |
| Iluminación por píxel (Vivid) | 🔧 **C** AVX2 | ×1,4 sobre Zig, ×2,8 sobre Rust en las releases |
| Mapa de sombras (Vivid) | 🦀 **Rust** AVX2 | C un 6–7% por detrás, Zig un 37–55% |
| Agua translúcida | 🦀 **Rust** AVX2 | C un 10–30% por detrás, Zig un 60–120% |
| Rasterizador (AVX2) | 🦀 **Rust** | C a menos del 5% estable, Zig −50%; ×1,4 sobre el anterior gracias a un nuevo descarte |
| **CRC-32** (guardado y red) | ⚙️ **ASM** (`pclmulqdq`) | **×50** sobre Rust, ×11,6 sobre C |
| Gradación de color | 🔧 **C** | ×1,55 sobre Rust; el ASM con *gathers* empató con Rust |
| Luz que se para en las paredes (Vivid) | ⚙️ **ASM** AVX2 | ×1,22 sobre Fortran, ×1,25 sobre Zig y C, ×2,2 sobre Rust (ronda 20) |
| Lluvia y nieve | 🔧 **C** | Zig a un 2–10%, Rust a un 20–25%, Fortran ×2–3 (ronda 21) |
| Píxeles de 8 a 30 bits (Linux) | ⚙️ **ASM** AVX2 | Hasta ×1,3 sobre C, ×2 sobre Zig y Fortran, ×3–7 sobre Rust (ronda 22) |
| Nubes | 🔧 **C** | ×1,11 sobre Rust; Fortran y ASM también por detrás (ronda 19) |
| Mezclador de audio | 🦀 **Rust** | C y Zig a menos del 5% |
| Resplandor de Vivid | 🔧 **C** | ASM a un 7%, Rust a un 3% (ronda 18) |
| Geometría del render | 🔧 **C** | ×2,3 sobre el Rust anterior, ×1,2 sobre Rust SSE, ×1,09 sobre Zig |
| Luz por vértice y AO | 🟪 **Fortran** | ×5 sobre la anterior en Zig gracias a una fórmula nueva; con ella, empate con Rust, ASM a un 6%, Zig a un 14%, C a un 26% (ronda 26) |
| Recorrido de visibilidad | ⚙️ **ASM** (AVX + BMI) | ×1,17 sobre el mejor Rust, ×1,25 sobre C, ×1,35 sobre Zig |
| Proyección de secciones | 🦀 **Rust** AVX2 | ×1,08 sobre ASM, ×1,13 sobre C, ×2,5 sobre Zig |
| Escalador de ventana (Linux) | ⚙️ **ASM** (`vpermd`) | ×1,17 sobre C y Rust AVX2, ×4,6 sobre Rust escalar |
| Compresión RLE | 🦀 **Rust** | empate con C, Zig y ASM AVX2; ×4,3 sobre la versión anterior |
| Greedy meshing | 🦀 **Rust** | empate con C; luego binary meshing ×2,4 en el propio Rust |

📄 Reglas, metodología y todas las mediciones en **[docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md)**.

---

## 🏗️ Arquitectura

```mermaid
flowchart LR
    subgraph Streaming["🧵 Hilos de streaming (asíncronos)"]
        direction TB
        GEN["Generación<br/>⚡ Zig: ruido 2D + cuevas"] --> LIGHT["Luz 3×3 columnas<br/>🟪 Fortran: un bit por nivel"]
        LIGHT --> LOD["Reducción a LOD<br/>⚙️ ASM"]
        LIGHT --> MESH["Binary greedy meshing 🦀 Rust<br/>+ luz y AO 🟪 Fortran"]
        LOD --> MESH
        DISK[("💾 .kbxc<br/>RLE propio · CRC ⚙️ ASM")] <--> GEN
    end

    subgraph Frame["🖥️ Cada frame (todos los núcleos)"]
        direction TB
        VIS["Cave culling<br/>⚙️ ASM: BFS de secciones"] --> GEO["Geometría 🔧 C<br/>culling · clip · binning"]
        GEO --> RAS["Rasterizado por franjas<br/>🦀 AVX2 · luz de color · mipmaps · niebla"]
        RAS --> POST["Agua translúcida · nubes<br/>gradación 🔧 C y viñeta"]
        POST --> WIN["Ventana<br/>Win32 (FFI) · X11 (socket)"]
    end

    MESH -- "quads de 16 bytes" --> VIS
```

| Crate | Responsabilidad |
|---|---|
| `kebitx-craft` | El juego (`kebitx-craft.exe`): bucle, jugador, criaturas, entidades, inventario, crafteo, HUD, chat, menú y ajustes, día y noche, sonidos, guardado, juego en línea y servidor dedicado |
| `kbx_voxel` | Mundo: chunks, generación, luz, LOD, meshing, streaming, agua, persistencia |
| `kbx_render` | Rasterizador por CPU, shader de spans AVX2 y escalar, texturas y mipmaps |
| `kbx_native` | Ganadores no-Rust: **Zig** (ruido, cuevas, huecos de las secciones), **Fortran** (propagación de la luz, luz por vértice), **C** (geometría, luz, gradación, modo Vivid, lluvia, permisos en Linux) y **ASM** (visibilidad, CRC-32, luz de las lámparas, reducción a LOD, píxeles de pantalla), compilados con el toolchain de Zig y gfortran |
| `kbx_life` | Simulación compartida por el juego y el servidor: física de cajas, criaturas y clima |
| `kbx_net` | Multijugador: protocolo binario propio, conexión TCP no bloqueante, servidor autoritativo, cliente y chat |
| `kbx_audio` | Sonido: sintetizador propio, mezclador en su propio hilo, FFI a `winmm`, protocolo PulseAudio propio y ALSA por el kernel |
| `kbx_platform` | Ventana, entrada y memoria: FFI Win32 propia en Windows; protocolo X11 propio por socket en Linux; procesos aislados para los mods |
| `kbx_jobs` | Pool de hilos persistente |
| `kbx_math` | Vectores |
| `kbx_bench` | Perfilador de subsistemas |

<details>
<summary><b>🔍 Cómo funciona por dentro</b></summary>

<br>

**Mundo**
- Bloques de 1 byte, columnas de 16×128×16.
- Biomas por temperatura y humedad.
- El ruido se calcula por columnas enteras: cada esquina de la rejilla se sortea una sola vez.
- Árboles repartidos en parcelas de 6×6, los mismos se mire desde el chunk que se mire.
- Cuevas: túneles donde dos campos de ruido 3D se anulan, y cavernas que se ensanchan con la profundidad.

**Luz**
- Cielo y bloques, niveles 0–15.
- En vez de propagar celda a celda, se calcula nivel a nivel con **un bit por celda**: 48 celdas en cada operación, sin colas.
- Como la luz llega como mucho a 15 bloques, se calcula **exacta** sobre una región de 3×3 columnas al mallar, sin estado global.

**Mallado**
- **Binary greedy meshing:** la visibilidad de las caras de cada fila de 16 celdas se calcula con operaciones de bits sobre máscaras por clase (aire, agua, cristal, hojas). Una prueba en tiempo de compilación sobre los 65.536 pares de bloques garantiza que equivale a la regla normal.
- **LOD** a media resolución para chunks lejanos, sin huecos en las fronteras. Solo se reducen las celdas que se mallan: la columna y un borde.
- **Luz por vértice:** las 9 celdas alrededor de una cara se leen una vez para sus 4 esquinas, y el brillo sale de una tabla de 244 bytes; el nivel de AO resulta ser siempre el número de celdas que entran en la media.
- Quads comprimidos a **16 bytes**.

**Streaming**
- Generación, carga, mallado y guardado en hilos dedicados, sin bloquear nunca el frame.
- Búferes reciclados en un pool.

**Render**
- **Cave culling** por conectividad de secciones, con orden de cerca a lejos.
- **Binning** por franjas de pantalla y **span exacto** por fila.
- **Shader AVX2** de 8 píxeles por iteración, con *gather* de texels.
- **Mipmapping** por píxel.
- **Luz de color:** cada vértice lleva su luz de cielo y de bloque por separado, y el color final se mezcla por píxel con los colores del sol, del cielo y de las lámparas de esa hora.
- **Descarte por profundidad gruesa:** tres de cada cuatro triángulos quedan tapados; un mínimo por bloque de 8×8 píxeles los elimina sin prepararlos.
- **Secciones tapadas:** lo que el terreno ocultaba en el frame anterior se aplaza; cada franja comprueba al final que sigue oculto, con la profundidad de ese mismo frame, y ni se transforma.
- Por franja: opacos → agua con mezcla alfa, también en AVX2 → nubes sobre los píxeles de cielo → gradación de color.

**Agua**
- Autómata celular con niveles 1–8, y cada nivel con su altura.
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
| 960×540 · 8 chunks | **~395** | ~180 | ~165 | 79 MB | 36 ms |
| 1280×720 · 16 chunks | **~190** | ~115 | ~105 | 109 MB | 100 ms |

<sub>Los ajustes del menú (<code>kebitx-craft.cfg</code>) se ignoran en modo benchmark para que sea reproducible. Con <code>--no-clouds</code> se gana un ~5%. Si quieres más FPS a 16 chunks, <code>--lod 6</code> da ~210.</sub>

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
| 0.8 | 445 / 210 | 180 / 115 | Binary meshing ×2,4 y multijugador |
| 0.9 | 395 / 211 | 165 / 110 | Identidad visual: luz de color, agua translúcida, nubes, gradación |
| 1.0 | 387 / 200 | 165 / 112 | Criaturas, sonido sintetizado, menú de ajustes (sin coste medible) |
| 1.1 | 386 / 200 | 163 / 110 | Ronda 5 (CRC en ASM ×50, gradación en C), criaturas en línea, estéreo |
| 1.2 | = 1.1 | = 1.1 | Ronda 6 (RLE ×4,3 en Rust), CI y releases automáticas |
| 1.3 | = 1.2 | = 1.2 | Linux, ronda 7 (luz por vértice en Zig), ronda 8 (escalador en ASM) |
| 1.4 | +3,5–4,5% | +2,7% | Ronda 9 (geometría en C), API de mods |
| 1.5 | **+14%** | **+24%** | Ronda 10 (descarte por profundidad gruesa), sonido en Linux |
| 1.6 | +3% (suelo: **+7%**) | +7% (suelo: **+17%**) | Rondas 11 y 12 (secciones tapadas, visibilidad en ASM), tres criaturas |
| 1.7 | = 1.6 (mar: **+45%**) | +3% (mar: **+47%**) | Ronda 13 (agua en AVX2), add-ons en JSON |
| 1.8 | = 1.7 | = 1.7 | Modo Vivid opcional, rondas 14 y 15, física de bloques |
| 1.9 | = 1.8 | = 1.8 | Bloques y add-ons en YAML/TOML, también en el servidor; rondas 16 y 17 (Fortran) |
| 1.10 | = 1.9 | +1,7% | Criaturas desde un add-on; rondas 18 y 19 (nubes en C) |
| 1.11 | = 1.10 | = 1.10 (mar con Vivid: **+10%**) | Clima, mods aislados, Vivid completo; rondas 20 a 22 (ASM, C y ASM) |
| 1.12 | +2% | +2% (noche con luces en Vivid: **+8%**) | Cargar el mundo **×2,4**; rondas 23 (Fortran) y 24 (Zig) |
| 1.13 | −15% | −9% (24 chunks: −1%) | Bosques mucho más densos (hasta +52% de triángulos); cargar el mundo **×2**; ronda 25 (Zig) |
| 1.14 | = 1.13 | = 1.13 | Cargar el mundo un **22–30%** más rápido; rondas 26 (Fortran), 27 (ASM) y 28 (Zig) |
| 1.15 | = 1.14 | = 1.14 | Avatar propio que cada jugador viste a su gusto, cámara en tercera persona, menú nuevo |
| 1.16 | = 1.15 | = 1.15 | Cargar el mundo un **5–7%** más rápido (mallar, −23%); rondas 29 (Rust) y 30 (Fortran, fórmula nueva) |
| 1.17 | = 1.16 | = 1.16 | Ronda 31 con los cinco lenguajes: bloques a bits ×1,3 (C reescrito) |
| 1.18 | = 1.17 | = 1.17 | Servidor preparado para Internet (límites, baneos, `NaN` y teletransportes), tres criaturas nuevas |
| 1.19 | = 1.18 | = 1.18 | Linux ARM64: versiones portables de cada núcleo nativo y add-ons con intérprete |

<sub>Formato: FPS medio / 1% low. Detalle completo en el <a href="CHANGELOG.md">CHANGELOG</a>.</sub>

</details>

---

## 🚀 Empezar

**Descargar:** la última versión está en [Releases → Latest](https://github.com/Brashkie/kebitx-craft/releases/latest), con su suma SHA-256. No hay que instalar nada.
- **Windows:** `.zip` con `kebitx-craft.exe`.
- **Linux (x86-64):** `.tar.gz` con `kebitx-craft`. Necesita una sesión X11 (local o remota), o Wayland con XWayland. El servidor dedicado (`--server`) funciona sin pantalla.
- **Linux ARM64** (Raspberry Pi 3 o posterior, servidores ARM): `.tar.gz` con `kebitx-craft`, igual que el de x86-64.

**Compilar desde el código:**

**Requisitos (Windows o Linux, x86-64 o ARM64)**
- [Rust](https://rustup.rs) estable ≥ 1.85.
- [Zig 0.14](https://ziglang.org/download/) en el `PATH`. Compila las partes en Zig y en C; no hace falta Visual C++ ni MinGW para eso.
- `gfortran` 9 o posterior, para la parte en Fortran. En Linux es el paquete `gfortran`; en Windows viene con [MSYS2](https://www.msys2.org): `pacman -S mingw-w64-ucrt-x86_64-gcc-fortran`. Se busca en el `PATH` y en las carpetas habituales, o donde diga `KBX_GFORTRAN`. Para jugar no hace falta: las [releases](https://github.com/Brashkie/kebitx-craft/releases/latest) ya vienen compiladas.

> **Linux ARM64** (Raspberry Pi, servidores ARM): se compila igual, con los mismos requisitos, y el CI lo prueba en una máquina ARM real. De momento, en ARM se dibuja con el rasterizador escalar y sin el modo Vivid, y los add-ons van con un intérprete en vez de compilarse. El resto (mundo, luz, criaturas, add-ons, mods nativos y multijugador) es el mismo, y las huellas *golden* del CI comprueban que sale igual bit a bit.

```sh
cargo run --release                       # juega (el mundo se guarda en saves/world)
cargo run --release -- --world isla       # otro mundo
cargo run --release -- --creative         # modo creativo
cargo run --release -- --server           # servidor dedicado (puerto 25599)
cargo run --release -- --connect HOST --name NOMBRE   # unirse a un servidor
cargo test --release                      # 104 tests: huellas golden, render exacto, audio y multijugador por TCP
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
| **Enter** | Chat (Enter envía, Esc cancela) | **G** | Gradación de color sí / no |
| **Esc** | Menú de pausa y ajustes / cerrar inventario | **L** | Modo Vivid sí / no |
| **F5** | Cámara: ojos, detrás, de frente | **F3** | Contador de FPS |

<details>
<summary><b>⚙️ Opciones de línea de comandos</b></summary>

<br>

| Opción | Descripción |
|---|---|
| `--world NAME` | Mundo a cargar o crear en `saves/NAME` (por defecto `world`; en servidor, `server`) |
| `--server` | Servidor dedicado, sin ventana (consola: `list`, `say <texto>`, `kick <nombre>`, `ban <nombre>`, `unban <dirección>`, `bans`, `weather rain\|clear`, `save`, `stop`) |
| `--max-players N` | Jugadores a la vez en el servidor (por defecto 32) |
| `--max-view N` | Distancia (chunks, 3–32) que el servidor mantiene cargada por jugador (por defecto 16) |
| `--port N` | Puerto del servidor (por defecto 25599) |
| `--connect HOST[:PUERTO]` | Unirse a un servidor |
| `--name NOMBRE` | Nombre en línea (1–16 letras, dígitos, `_` o `-`) |
| `--no-save` | No leer ni escribir nada en disco |
| `--creative` | Empezar en modo creativo |
| `--seed N` | Semilla para mundos nuevos (por defecto 1337) |
| `--res WxH` | Resolución interna (por defecto 960x540) |
| `--dist N` | Distancia de visión en chunks (por defecto 8) |
| `--lod N` | Chunks a partir de los cuales se usa LOD (0 = desactivado) |
| `--threads N` | Hilos de render |
| `--time T` | Hora inicial: 0 amanecer · 0.25 mediodía · 0.5 atardecer · 0.75 medianoche |
| `--rain` | Empieza lloviendo |
| `--no-simd` / `--no-mips` | Rasterizador escalar / sin mipmaps (para comparar) |
| `--no-clouds` / `--no-grading` | Sin nubes / sin gradación de color (para PCs lentos o para comparar) |
| `--vivid` | Activa el modo Vivid |
| `--camera first\|behind\|front` | Dónde está la cámara (como F5) |
| `--mute` | Sin sonido |
| `--no-mods` | No cargar los mods de `mods` ni los add-ons de `addons` |
| `--check-addon FILE.yaml` | Compila un add-on, muestra sus errores y sale |
| `--sound-test FILE.wav` | Escribe todos los sonidos sintetizados en un WAV y sale |
| `--bench N` | Benchmark reproducible de N frames (no guarda, salvo que se pase `--world`) |
| `--shot FILE.png` | Con `--bench`, captura del último frame |
| `--view X,Y,Z,YAW,PITCH` | Cámara fija |
| `--demo world\|ui\|chat\|menu\|creatures` | Escena de muestra: agua y objetos, crafteo, chat, menú o las criaturas |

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
- [x] **0.8**: Multijugador: protocolo propio, servidor dedicado autoritativo, avatares
- [x] **0.9**: Identidad visual propia (luz de color, agua translúcida, nubes, gradación, texturas nuevas, pinos) y chat
- [x] **1.0**: Primera versión estable: criaturas originales, sonido sintetizado propio, menú de pausa y ajustes
- [x] **1.1**: Ronda 5 de la competición (CRC-32 en ASM, gradación en C), criaturas en el multijugador simuladas por el servidor, sonido estéreo con panorama
- [x] **1.2**: Ronda 6 (compresión RLE), CI en Windows y Linux, releases automáticas por tag
- [x] **1.3**: Linux con X11 directo por socket, sin `libX11`; ronda 7 (luz por vértice en Zig) y ronda 8 (escalador en ASM)
- [x] **1.4**: API de mods en C, Zig, Rust y ASM; ronda 9 (geometría del render en C, ×2,3)
- [x] **1.5**: Sonido en Linux sin `libpulse`; ronda 10 (descarte por profundidad gruesa, hasta +24% de FPS)
- [x] **1.6**: Saltadunas, cuernoescarchas y lucernas; ronda 11 (secciones tapadas) y ronda 12 (visibilidad en ASM), hasta +17% de FPS
- [x] **1.7**: Add-ons en JSON compilados a x86-64; ronda 13 (agua en AVX2), hasta +47% de FPS en el mar
- [x] **1.8**: Modo Vivid (sombras, luces dinámicas, reflejos, resplandor); rondas 14 y 15; arena con física, hierba y hojas vivas
- [x] **1.9**: Add-ons en YAML y TOML con bloques nuevos; mods y add-ons en el servidor dedicado; Fortran entra en la competición
- [x] **1.10**: Criaturas desde un add-on; rondas 18 y 19 con ASM y Fortran
- [x] **1.11**: Clima; mods aislados en su proceso; sombras de criaturas, luces que respetan paredes y reflejos de todo el mundo; ALSA y X11 completo en Linux; rondas 20 a 22
- [x] **1.12**: Fortran entra en el motor (luz ×20); cargar el mundo ×2,4 más rápido; luces de Vivid más baratas; rondas 23 y 24; limpieza
- [x] **1.13**: Árboles todos distintos, seis criaturas nuevas, construcciones en los add-ons; cargar el mundo ×2 más rápido; ronda 25
- [x] **1.14**: Rondas antiguas con todos los lenguajes: luz por vértice en Fortran, LOD en ASM, cuevas en Zig con fórmula nueva; cargar el mundo hasta un 30% más rápido
- [x] **1.15**: Avatar nuevo con colores a elegir, también en línea; cámara en tercera persona; menú con pestañas, vista previa y ajustes nuevos
- [x] **1.16**: La luz de cada región, más barata: copia ×1,8 y propagación solo donde se lee (rondas 29 y 30)
- [x] **1.17**: Ronda 31, bloques a bits con Zig y Fortran: C reescrito ×1,3
- [x] **1.18**: Servidores públicos más seguros (límites, baneos, guía); búho, liebre de nieve y escarabajo
- [x] **1.19**: Linux ARM64, probado en una máquina ARM real y con binario en cada release
- [ ] **Más plataformas:**
  - [x] Linux ARM64: compila y se prueba en el CI, con versiones portables de cada núcleo nativo que dan los mismos bits que las de x86;
  - [x] en ARM64: add-ons, con un intérprete que hace lo mismo que el código máquina;
  - [ ] en ARM64: generador de código ARM64 para los add-ons, rasterizador NEON, Vivid, y una ronda de la competición en ARM;
  - [ ] Windows ARM y macOS (Apple Silicon), con su ventana nativa sin dependencias;
  - [ ] Wayland sin XWayland.
- [ ] **Cuentas y cifrado** en el multijugador
- [ ] **Rondas pendientes:** el rasterizado contra ASM y Fortran

---

## ⚠️ Limitaciones conocidas

- **Vivid:** el agua refleja entera una sola altura a la vez, la que más se ve. Las demás (un estanque en un cerro, agua que fluye) solo reflejan lo que está en pantalla.
- **Agua:** la superficie baja en escalones de un octavo de bloque, no en pendiente.
- **Clima:** la nieve cae, pero no se acumula.
- **Mods nativos:** en Windows, un mod aislado todavía puede leer archivos y usar la red. En Linux puede leer archivos, pero no usar la red. Instala solo los de gente en la que confíes.
- **Linux:** en las pantallas antiguas de paleta, solo las de 256 colores. Las conexiones X11 remotas van sin cifrar, como siempre en X11: usa `ssh -X`.
- **Bosques:** son más bonitos, pero también cuestan más: entre un 9% y un 15% de FPS en modo clásico frente a la 1.12.
- **Multijugador:**
  - El cliente y el servidor deben ser de la misma versión cuando cambia el protocolo (la 1.18, protocolo 11, no se conecta con las anteriores).
  - Sin cuentas ni cifrado: cualquiera puede usar un nombre libre, y el tráfico viaja en claro. El servidor aguanta abusos (ver la [guía](docs/SERVER.md)), pero no sabe quién es quién: no uses contraseñas de verdad en el chat.
  - El inventario y los objetos caídos son de cada jugador.
  - El chat no tiene moderación más allá del límite de spam.

---

## 📜 Licencia

Copyright © 2026 **Brashkie**.

Kebitx Craft es software libre: puedes redistribuirlo y modificarlo bajo los términos de la **GNU General Public License**, versión 3 o (a tu elección) cualquier versión posterior. Consulta el archivo [LICENSE](LICENSE).

En la práctica: puedes usarlo, estudiarlo, modificarlo y compartirlo. Si distribuyes una versión modificada, también debe ser GPL y con su código fuente disponible.

---

<div align="center">

<sub>Kebitx Craft es un proyecto independiente. No está afiliado a Mojang Studios ni a Microsoft, ni usa ninguno de sus recursos (código, texturas, sonidos ni nombres). Todo el arte, incluidas las texturas y la fuente, se genera por código.</sub>

</div>
