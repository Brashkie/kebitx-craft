# Changelog

Todos los cambios relevantes de Kebitx Craft. Formato basado en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/); el proyecto usa [versionado semántico](https://semver.org/lang/es/).

Las cifras de rendimiento son de un Intel i5-10400 (6 núcleos / 12 hilos), **sin GPU**, con `--bench 600`. Formato: FPS medio / 1% low.

---

## [1.19.0] - 2026-12-14

**Kebitx Craft en Linux ARM64:** Raspberry Pi y servidores ARM. Probado en el CI en una máquina ARM real, con las mismas huellas *golden* que en x86, y con su binario en cada release.

### Añadido
- **Linux ARM64:** todo el motor compila para `aarch64-unknown-linux-gnu`, y el CI añade un job en una máquina ARM real (`ubuntu-24.04-arm`). Compila sin avisos, pasa todas las pruebas y dibuja frames en un servidor X virtual. Las pruebas incluyen las huellas *golden* del mundo y de las mallas, el servidor atacado, el multijugador y los add-ons.
- **Descarga para ARM64:** cada release trae `kebitx-craft-vX.Y.Z-linux-arm64.tar.gz`, para cualquier CPU ARMv8 (Raspberry Pi 3 o posterior).
- **Versiones portables (`_port`) de los núcleos nativos** que el juego necesita en cualquier CPU:
  - el ruido del terreno y las cuevas (Zig, `@Vector`);
  - bloques a bits y bits a bytes (C escalar);
  - la propagación de la luz (Fortran);
  - la lluvia y la nieve (C con vectores genéricos);
  - la reducción a LOD (Zig, el subcampeón de la ronda 27).

  En x86-64 también se compilan, y **las pruebas comprueban que dan exactamente los mismos bits** que las versiones AVX2 y SSE4.1: ruido, cuevas, LOD, lluvia y luz (esta, contra la inundación con cola).
- **Add-ons en cualquier CPU:** un intérprete ejecuta el mismo programa que el compilador convierte en x86-64, paso a paso: mismo orden de evaluación, misma aritmética, mismas llamadas y mismo combustible.
  - Sustituye al intérprete de referencia que había en las pruebas desde la 1.7, y va más rápido que él: ×11,4 del código máquina, antes ×14,5.
  - La prueba diferencial lo compara con el código máquina en 4.000 programas aleatorios.
  - `KBX_ADDON_ENGINE=interpreter` lo usa también en x86-64. El CI repite así todas las pruebas de add-ons, y pasan las 104.
  - En x86-64 sin SSE4.1, los add-ons ya no se rechazan: van con el intérprete.
- **Mods aislados en Linux ARM64:** el filtro seccomp elige la arquitectura, y las llamadas antiguas que ARM64 no tiene (`open`, `fork`, `unlink`…) se bloquean solo en x86-64. Sus versiones `…at` se bloquean en las dos.

### Limitaciones en ARM64, por ahora
- Se dibuja con el rasterizador escalar: el de AVX2, el modo Vivid y la luz de las lámparas que se mueven son de x86-64.
- Los add-ons van con el intérprete, no compilados: un evento normal sobra, pero un bucle muy largo tarda unas 11 veces más.
- El ejemplo de mod en ensamblador es x86-64: su prueba se salta en ARM.
- CRC-32, escalado, formatos de píxel y recorrido de visibilidad usan sus versiones en Rust, que ya existían para las CPUs sin AVX2.

### Cambiado
- `kbx_native`: un solo `Build` (AVX2, SSE4.1 o portable) decide qué versión corre; lo que solo existe para x86-64 tiene fuera de x86 un sustituto que nunca se llama.
- Al compilar para otra arquitectura, `target-cpu=native` ya no se pasa a Zig ni a C: se refería a la CPU de este PC, no a la de destino.
- **104 tests.**

---

## [1.18.0] - 2026-12-13

**Servidores públicos más seguros, y tres criaturas nuevas.**

### Añadido
- **Tres criaturas originales**, ahora son trece:
  - **Alasilente** (*hushwing*): un búho nocturno que vuela sobre los bosques. Tiene disco facial pálido, ojos ámbar y una voz nueva sintetizada, que ulula dos veces.
  - **Copo** (*snowpuff*): una liebre blanca de la nieve que huye a saltos.
  - **Escarabajo zarza** (*bramblebeetle*): diminuto y curioso, con un caparazón que pasa del verde al violeta.
- **Los add-ons** pueden usar la voz `hushwing` en sus criaturas y en `sound`; los mods nativos, `KBX_SOUND_HOOT`.
- **Moderación en el servidor:** comandos de consola `kick`, `ban`, `unban` y `bans`. Los baneos van por dirección IP y se guardan en `bans.txt`.
- **Opciones del servidor:** `--max-players` (32 por defecto) y `--max-view` (16 chunks por jugador).
- **Guía para montar un servidor** ([docs/SERVER.md](docs/SERVER.md)): cómo arrancarlo, cómo moderarlo, de qué se protege y de qué no.

### Seguridad
- **Arreglado:** una posición `NaN` hacía que la comprobación de alcance diera siempre falso, así que un cliente modificado podía editar cualquier bloque cargado. Ahora, un número que no es finito desconecta.
- **Teletransportes:** el servidor nunca mueve a un jugador más rápido que volando con sprint (40 bloques/s). Así no se puede editar lejos ni obligar al servidor a generar mundo en otra parte.
- **Conexiones:** como mucho 4 por dirección, un tope de jugadores, y 10 segundos para saludar.
- **Presupuestos por segundo:** 256 KB leídos por tick y conexión, 20 ediciones por segundo (ráfagas de 40) y 10 golpes por segundo.
- Cinco pruebas nuevas atacan un servidor real por TCP: `NaN`, teletransporte, ediciones en masa, conexiones de más y baneos. **101 tests.**

### Cambiado
- **Protocolo 11:** hay criaturas nuevas, así que la 1.18 no se conecta con versiones anteriores.
- El rendimiento y las mallas no cambian.

---

## [1.17.0] - 2026-12-12

**Ronda 31: bloques a bits, con los cinco lenguajes.**

### Rendimiento
- **Bloques a bits (C):** el paso previo a la propagación de la luz. Esta vez compitieron también Zig y Fortran, y se probó una fórmula nueva: una búsqueda de un byte de clase por bloque. La fórmula nueva perdió, a menos de la mitad de velocidad.
  - El C de antes perdía un 25% contra Zig, ASM y Rust, por la forma de su bucle. Reescrito, empata con ellos y se queda.
  - Baja de 26 a 20 µs por región con AVX2, y de 59 a 46 µs sin AVX2.
- La luz de una región baja de 120 a unos 115 µs. Mallar una columna gana un 2–3%: no se nota en la carga del mundo, que ya mejoró en la 1.16.
- Las mallas salen idénticas bit a bit (la huella *golden* no cambia), y los FPS no cambian.

### Arreglado
- **CI de Linux:** la prueba de humo pulsaba ↑ y Return para guardar y salir, como en el menú anterior. Con las pestañas de la 1.15, ↑ deja seleccionado RESUME, y hace falta → para llegar a SAVE AND QUIT. El juego no tenía ningún fallo.

---

## [1.16.0] - 2026-12-12

**La luz de cada región, más barata.** Dos rutas antiguas vuelven a competir, cada una con una fórmula mejor antes de la carrera. Las mallas salen idénticas bit a bit (la huella *golden* no cambia).

### Rendimiento
Binarios portables de la 1.15 y la 1.16 alternados, mediana de 5 ejecuciones:

| Cargar el mundo | 1.15 | 1.16 | |
|---|---:|---:|---:|
| 960×540 · 8 chunks | 36 ms | 36 ms | = |
| 1280×720 · 16 chunks | 107 ms | **99 ms** | **−7%** |
| 24 chunks | 228 ms | **217 ms** | **−5%** |
| 32 chunks | 471 ms | **441 ms** | **−6%** |

| Por columna (`kbx_bench`) | 1.15 | 1.16 | |
|---|---:|---:|---:|
| Luz de la región de 3×3 columnas, con la copia | ~160 µs | **120 µs** | −25% |
| Mallar, con la luz | 297 µs | **228 µs** | −23% |
| Mallar lejos (media resolución), con la luz | 316 µs | **250 µs** | −21% |

A 8 chunks la carga ya la marcan otras cosas, y no cambia.

- **Ronda 29, copiar las 9 columnas de una región (Rust, en el hilo principal):** recorre el destino en orden, una banda de 16 filas tras otra. Baja de 29 a 16 µs por región. Rust empata con ASM y se queda; C, Zig y Fortran quedan detrás.
- **Ronda 30, la propagación de la luz (Fortran):** el mallador solo lee 20 de las 48 filas de la región. Cada nivel de luz se calcula ahora solo en las filas que aún pueden llegar a ellas. La propagación baja de 78 a 60 µs y el paso a bytes a menos de la mitad. Fortran se queda, entre un 4% y un 7% por delante de C y Zig.
- Los FPS no cambian.

### Medido para la próxima ronda
- La luz de una región cuesta ahora unos 104 µs más la copia: bloques a bits, 26 µs (C), que no se puede recortar porque el nivel 15 necesita las 48 filas; propagación, 60 µs (Fortran); bits a bytes, unos 9 µs (C).

---

## [1.15.0] - 2026-12-12

**Un avatar propio, y un menú nuevo.**

### Añadido
- **Avatar nuevo:** un explorador con chaqueta de cremallera y bolsillos, bufanda, mochila, cinturón, botas, manos y pelo propio. Antes los brazos se confundían con el cuerpo y todos los jugadores eran iguales.
  - **Se elige en el menú:** 6 tonos de piel, 7 de pelo, 8 chaquetas, 8 bufandas y 4 pantalones, o uno al azar. La primera vez, cada jugador recibe uno al azar.
  - **Se mueve:** la bufanda ondea al andar, respira cuando está quieto y la cabeza mira arriba y abajo con el jugador, también en línea.
- **Cámara en tercera persona (F5):** detrás del jugador o de frente; se acerca sola cuando hay algo sólido en medio. También con `--camera`.
- **Menú con pestañas** (Juego, Vídeo, Jugador): interruptores, barras que se arrastran con el ratón, una línea que explica cada ajuste y la vista previa del avatar.
- **Ajustes nuevos:** campo de visión (50–100°), cámara, invertir el ratón y contador de FPS (también con F3).

### Cambiado
- **Multijugador:** el protocolo pasa a la versión 10, porque cada jugador manda su aspecto. La 1.15 no se conecta con versiones anteriores.
- En modo benchmark, el aspecto sale del nombre (`--name`), para que las capturas sean reproducibles.
- Los FPS no cambian, ni en primera persona ni en tercera.

### Medido para la próxima ronda
- La luz de una región se reparte así: copiar las 9 columnas, 25 µs (Rust); bloques a bits, 26 µs (C); propagación, 87 µs (Fortran); bits a bytes, 20 µs (C).

---

## [1.14.0] - 2026-12-12

**Las rondas antiguas, otra vez y con los cinco lenguajes.** Tres rutas que se habían decidido sin Fortran o sin ASM vuelven a competir, cada una con una fórmula mejor antes de la carrera. El mundo carga hasta un 30% más rápido, y genera y malla exactamente igual que antes.

### Rendimiento
Binarios portables de la 1.13 y la 1.14 alternados, 1280×720, mediana de 5 ejecuciones:

| Cargar el mundo | 1.13 | 1.14 | |
|---|---:|---:|---:|
| 960×540 · 8 chunks | 56 ms | **40 ms** | **−29%** |
| 16 chunks | 156 ms | **122 ms** | **−22%** |
| 24 chunks | 357 ms | **251 ms** | **−30%** |
| 32 chunks | 592 ms | **462 ms** | **−22%** |

| Por columna | 1.13 | 1.14 | |
|---|---:|---:|---:|
| Mallar, con la luz | 485 µs | **297 µs** | ×1,6 |
| Mallar lejos (media resolución), con la luz | 410 µs | **316 µs** | ×1,3 |
| Reducción a LOD | 131 µs | **24 µs** | **×5,5** |
| Generar | 109 µs | **72 µs** | ×1,5 |

Los FPS no cambian.

- **Mallado:** se visitan solo las caras visibles, no las 256 celdas de cada capa (la mitad del coste se iba ahí).
- **Luz por vértice:** las 9 celdas alrededor de una cara se leen una sola vez para sus 4 esquinas, y el brillo sale de una tabla; el nivel de AO es siempre el número de celdas que entran en la media, así que basta una tabla de 244 bytes. Cero operaciones en coma flotante.
- **Reducción a LOD:** se calculaban las 36.864 celdas de la región de 3×3 columnas; el mallador solo lee 6.400 (la columna y un borde).
- **Árboles:** cada bola de hojas, pino y roca recorre solo lo que cae en la columna, y no se calcula el clima de las plantas vecinas que no pueden llegar a ella (de su tamaño máximo, deducido de su código).
- **Cuevas:** cada fila de 16 bloques cae en una o dos celdas de ruido, así que cada carril elige entre dos esquinas con una máscara en vez de copiarlas una a una.

### Competición de lenguajes
- **Ronda 26, luz por vértice → Fortran:** ×5 sobre el Zig de la ronda 7. Rust empata (a un 1–2%), ASM queda a un 6%, Zig a un 14% y C a un 26%.
- **Ronda 27, reducción a LOD → ASM:** ×5,7 sobre el Zig de la ronda 3. Zig queda a un 11%, C a un 23%, Rust a un 34% y Fortran ×14.
- **Ronda 28, cuevas → Zig se queda:** ASM a un 21%, C a un 39%, Rust ×2 y Fortran ×2,7.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Corregido
- **Un nombre de bloque es un solo bloque.** Si un mismo proceso registraba dos veces un bloque de add-on con el mismo nombre en números distintos, el viejo seguía ahí y la búsqueda por nombre podía devolverlo. En el juego no pasaba (la paleta de cada mundo no repite nombres), pero sí en las pruebas: una prueba de los add-ons fallaba en el CI. Además, las pruebas que registran bloques ya no corren a la vez.

### Cambiado
- El terreno y las mallas son idénticos a los de la 1.13, comprobado bit a bit. La 1.14 se conecta con servidores de la 1.13 y al revés.

---

## [1.13.0] - 2026-12-12

**Ya no hay dos árboles iguales.** Seis criaturas nuevas, construcciones en los add-ons, y el mundo carga el doble de rápido otra vez.

### Añadido
- **Árboles que crecen:** diez plantas (roble, roble viejo, abedul, pino, copa plana, sauce, árbol seco, arbusto, cactus y roca con musgo), cada una con su altura, sus ramas y su inclinación. Las copas cruzan de un chunk a otro.
- **Siete bloques:** hojas de abedul, de otoño, agujas de pino y agujas nevadas, troncos de abedul y de pino, y piedra con musgo, con sus recetas.
- **Seis criaturas:** ciervo helecho, guijarro, alondra (en bandada), aletín (nada en banco), galápago y zorro del ocaso (nocturno). Dos voces nuevas.
- **Cada criatura tiene su tamaño**, y una de cada seis es una cría.
- **Add-ons:**
  - `structures`: construcciones dibujadas con texto, que aparecen solas en el terreno nuevo o con la acción `build`.
  - Acción `weather`, lectura `raining`, función `biome(x, z)`, y eventos `dawn`, `dusk`, `rain` y `clear`.
  - Criaturas que nadan (`behaviour: swimming`).
  - Ejemplo nuevo: [`ruins.yaml`](modding/addons/ruins.yaml), con pozos y torres en ruinas, y `/hut`.
- **Mods nativos:** `biome`, `get_rain` y `set_rain`.

### Mejorado
- La textura de la hierba, la arena, la nieve y otros bloques empieza en un punto distinto en cada cara: desaparece la cuadrícula a lo lejos.

### Rendimiento
Binarios portables de la 1.12 y la 1.13 alternados, mediana de 3 ejecuciones (FPS medio):

| | 1.12 | 1.13 | |
|---|---:|---:|---:|
| **Cargar el mundo a 24 chunks** | 642 ms | **328 ms** | **×2** |
| **Cargar el mundo a 16 chunks** | 287 ms | **145 ms** | **×2** |
| Generar una columna | 634 µs | **99 µs** | **×6,4** |
| Volando · 960×540 · 8 chunks | 469 | 396 | −15% |
| Volando · 1280×720 · 16 chunks | 209 | 189 | −9% |
| Lo mismo, con Vivid | 142 | 134 | −6% |
| Volando · 1280×720 · 24 chunks | 143 | 141 | −1% |

- **Los FPS bajan porque hay más que dibujar:** en ese recorrido, hasta un 52% más de triángulos visibles. Con `--lod 6` (media resolución desde más cerca), 16 chunks vuelven a ~210 FPS.
- **El terreno se calcula de otra forma:** cada esquina de la rejilla de ruido se sortea una vez por columna, no una vez por bloque. El resultado es el mismo.
- La sombra de las esquinas ya no se calcula donde no hay luz: un 19% menos de quads.
- El shader de Vivid lee la memoria valor a valor en lugar de con *gathers*, que son lentos en muchos Intel: el mar gana un 2%.

### Competición de lenguajes
- **Ronda 25, ruido y cuevas → Zig se queda:** ×5,4 y ×18,6 sobre lo que había, con C muy cerca.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Cambiado
- **Multijugador:** el terreno es distinto, así que el cliente y el servidor deben ser los dos de la 1.13.
- **Mundos de antes:** se conservan tus construcciones y todo chunk que hayas tocado. El resto se genera con los árboles nuevos, así que puede haber cortes en los bordes.
- **Tests (95 en total):** bosques variados y sin cortes, ruido, peces y zorros, construcciones y clima de los add-ons.

---

## [1.12.0] - 2026-12-12

**Fortran entra en el motor**, el mundo carga más del doble de rápido y las luces de Vivid cuestan menos.

### Rendimiento
Binarios portables de la 1.11 y la 1.12 alternados, 1280×720 y 16 chunks, mediana de 5 ejecuciones (FPS medio):

| | 1.11 | 1.12 | |
|---|---:|---:|---:|
| **Cargar el mundo a 24 chunks** | 1.510 ms | **633 ms** | **×2,4** |
| Iluminar y mallar una columna | 2.851 µs | **466 µs** | **×6** |
| Lo mismo, lejana (media resolución) | 2.773 µs | **352 µs** | **×7,9** |
| **Vivid, de noche entre lucernas** | 179 | **193** | **+8%** |
| Vivid, volando | 145 | 149 | +3% |
| Vivid, criaturas de día | 199 | 204 | +2% |
| Volando | 221 | 225 | +2% |
| A ras de suelo, mar, y mar con Vivid | 238 / 353 / 130 | 238 / 353 / 131 | = |

- **La luz se calcula de otra forma.** Antes se propagaba celda a celda con una cola. Ahora cada nivel es un bit por celda, y 48 celdas se resuelven en una sola operación: un pase por nivel, sin cola, con el mismo resultado bit a bit.
- **Luces de Vivid:**
  - La esfera de cada luz se proyecta a un rectángulo exacto de la pantalla. Fuera de él ni se calcula ni se prueba en cada píxel; antes costaban igual las que tenías a la espalda.
  - Donde nada tapa la luz, que es casi siempre, no se interpola. En las caras planas se lee la mitad de celdas.
- **Lluvia:** ahora cuesta un 1%.
- La imagen espejo del agua ya no se prepara si no hay agua a la vista.
- Las partes en C y Zig de las versiones publicadas leían la memoria AVX2 en dos mitades, por una precaución para procesadores de 2011. Ya no: hasta un 25% más rápidas en esas rutas.
- Los trabajos pequeños no despiertan a todos los hilos.

### Competición de lenguajes
- **Ronda 23, propagación de la luz → Fortran gana su primera ruta:** ×20 sobre la versión en C que había. Con la fórmula nueva para todos, Zig y C quedan a un 1%, ASM a un 5% y Rust tarda ×1,6.
- **Ronda 24, huecos de las secciones → Zig gana:** ×6 sobre la versión en Rust que había. Con la fórmula nueva, Fortran queda a un 20%, Rust a un 25% y C a un 36%.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Limpieza
- El mallador y el cálculo de huecos **reutilizan** las filas de bits de la luz en lugar de volver a clasificar cada bloque.
- El musguito y los jugadores se arman con el mismo código que las demás criaturas.
- Un solo generador de números aleatorios en lugar de seis copias.
- Los rayos y la bruma del shader de Vivid se calculan en un solo sitio.
- Fuera el código que nadie llamaba, la cola de luz en C y la búsqueda de huecos en Rust.
- **Tests (91 en total):** la luz frente a su definición celda a celda, con y sin AVX2; los huecos frente a una búsqueda a mano; la proyección de las esferas de luz.

### Cambiado
- **Para compilar** hace falta también `gfortran` 9 o posterior. Las releases ya vienen compiladas.
- El multijugador es compatible con la 1.11.

---

## [1.11.0] - 2026-12-11

Clima, mods aislados, y adiós a casi toda la lista de limitaciones conocidas.

### Añadido
- **Clima:** ratos de lluvia entre días despejados. El cielo se cubre, el sol y las sombras se apagan, la niebla se acerca y se oye llover (sonido sintetizado).
  - Nieva en la tundra y en las cumbres, y no cae nada en el desierto.
  - Las gotas no atraviesan tejados, árboles ni agua, y se ven detrás de lo que tienen delante.
  - Se guarda con el mundo y en línea lo decide el servidor. `/weather` lo dice y, en creativo, `/weather rain|clear` lo cambia. En la consola del servidor: `weather rain|clear`.
- **Mods nativos en su propio proceso.** Siguen funcionando sin recompilar.
  - No pueden tocar la memoria del juego. Si uno se cierra, se cuelga más de 4 segundos o no respeta el protocolo, se descarta con un aviso y el juego sigue.
  - Antes de cargar el mod, su proceso renuncia a escribir archivos y abrir programas. En Windows, con integridad baja y un *job* de un solo proceso; en Linux, con un filtro `seccomp`, que también le quita la red.
  - Para que sea rápido, el proceso del mod guarda una copia de las columnas que mira durante cada llamada y envía los cambios juntos: 80.000 bloques puestos y leídos en 17 ms. Una llamada cuesta ~15 µs.
- **Vivid:**
  - Las criaturas, los jugadores, los objetos, los bloques que caen y **tu propio cuerpo** proyectan sombra.
  - **Las luces que se mueven no atraviesan las paredes.**
  - **El agua refleja el mundo entero**, no solo lo que está en pantalla.
- **Agua con alturas:** cada nivel tiene la suya, en octavos de bloque.
- **Linux:**
  - Sonido por **ALSA** sin biblioteca, si no hay PulseAudio ni PipeWire, con conversión a 48 y 96 kHz y a 32 bits si la tarjeta lo pide.
  - Las **teclas muertas componen** (´ + a = á), y también funcionan **AltGr** y la segunda distribución del teclado.
  - Pantallas de 8, 16, 24 y 30 bits, con **tramado** para que el cielo no haga bandas, y pantallas de **otra máquina** por TCP (`DISPLAY=servidor:0`, `ssh -X`).
- `--rain`: empieza lloviendo.
- **Tests (88 en total):** mods hostiles que se caen, se cuelgan, escriben archivos y lanzan programas; la luz tras un muro, la sombra de un cuerpo y el reflejo de una torre que no está en pantalla; el barrido de luz frente a su fórmula celda a celda; alturas del agua; agua que sigue al recargar; variables guardadas; tejados y desiertos bajo la lluvia; teclas muertas y formatos de píxel.
- **CI en Linux:** además de lo anterior, el juego se prueba con lluvia, en una pantalla de 16 bits por TCP, en una de 256 colores y, si el equipo tiene la tarjeta de prueba del kernel, con ALSA sin servidor de sonido.

### Corregido
- El agua que fluía al guardar se quedaba quieta al recargar. Ahora sigue, también entre dos columnas.
- El agua del borde del mundo cargado podía secarse, porque lo que aún no estaba cargado le parecía aire.
- Las **variables de los add-ons** se perdían al salir. Ahora se guardan con el mundo (`addons.txt`), también en el servidor. Las de un add-on que quites se conservan por si vuelve.
- En Linux, `@`, `#` o `[` no se podían escribir en el chat con teclados que usan AltGr.

### Competición de lenguajes
Las tres piezas nuevas compitieron en los cinco lenguajes **antes** de entrar en el juego, y Rust no ganó ninguna.
- **Ronda 20, luz con paredes → ASM gana:** ×1,22 sobre Fortran, ×1,25 sobre Zig y C, ×2,2 sobre Rust. La fórmula nueva es unas 400 veces más rápida que trazar un rayo por celda.
- **Ronda 21, lluvia y nieve → C gana:** Zig a un 2–10%, Rust a un 20–25%, Fortran ×2–3. Pasar a punto fijo la aceleró otro 20%.
- **Ronda 22, píxeles de pantalla → ASM gana:** hasta ×1,3 sobre C y ×3–7 sobre Rust.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Rendimiento
1280×720, 16 chunks, binarios portables de la 1.10 y la 1.11 alternados (mediana de 5 ejecuciones de cada uno, FPS medio):

| Escena | 1.10 | 1.11 | |
|---|---:|---:|---:|
| Volando | 196 | 194 | −1% |
| A ras de suelo | 211 | 211 | = |
| Mar | 310 | 312 | = |
| Vivid, volando | 129 | 126 | −2% |
| Vivid, a ras de suelo | 158 | 156 | −1% |
| **Vivid, mar** | 107 | **118** | **+10%** |
| Vivid, criaturas de día | 184 | 178 | −4% |
| Vivid, dos lucernas junto a la cámara, de noche | 178 | 164 | −8% |

- El mar gana aunque ahora refleja el mundo entero: la imagen espejo ahorra buscar el reflejo píxel a píxel. Su 1% low pasa de 38 a 80 FPS.
- Las luces cuestan porque comprueban las paredes en cada píxel que alcanzan.
- **Lluvia:** −2,5% en modo clásico y −1% en Vivid. Las gotas se reparten entre todos los hilos.
- A 960×540 y 8 chunks, 24 ejecuciones de cada una: 388 → 397 FPS, con los mismos tirones.

### Cambiado
- **Multijugador:** protocolo versión 8. Cliente y servidor deben ser ambos de la 1.11.

---

## [1.10.0] - 2026-12-11

Criaturas nuevas desde un add-on, y ASM y Fortran compitiendo en dos rutas más.

### Añadido
- **Criaturas desde un add-on:** un cuerpo hecho de piezas (cajas con textura de patrón o píxel a píxel, y cara), cómo se mueve cada pieza (patas, alas, cabeza, cola), su forma de ser (curiosa, tímida, en manada o voladora), dónde vive, si sale de día o de noche, su voz y si brilla.
  - Aparecen solas donde viven, como las del juego. `spawn` en un add-on y `spawn_creature` en un mod nativo las crean por su nombre.
  - **En un servidor**, cada jugador recibe al entrar las especies nuevas con sus cuerpos y texturas, sin instalar nada.
  - Si brillan, iluminan lo que tienen cerca en modo Vivid.
- Las criaturas del juego son ahora las cuatro primeras de un **registro de especies**: el juego y los add-ons usan el mismo código, sin casos aparte.
- Ejemplo nuevo: [`critters.yaml`](modding/addons/critters.yaml), con el pompón (curioso, de día) y el murciélago de brasa (vuela de noche y brilla), y el comando `/puffs`.
- **Tests (75 en total):** una especie que solo son datos vive donde dice; el ejemplo se compila, se dibuja con sus piezas y aparece con `/puffs`; el servidor reparte las especies; las nubes siguen su fórmula píxel a píxel.

### Rendimiento
- **Resplandor de Vivid ×2,3 más rápido:** saltar los grupos de 8 píxeles donde es tan débil que no cambiaría ni un bit (el 80% de un frame típico).
- **Nubes en C**, ×1,11 frente a Rust.
- En el frame entero se nota poco porque los dos pasos van repartidos entre los hilos. 1280×720, 16 chunks, binarios portables alternados (4 ejecuciones de cada uno): suelo 245 → 249 FPS, suelo con Vivid 178 → 179, cielo con Vivid 155 → 159.

### Competición de lenguajes
- **Ronda 18, resplandor de Vivid → C se queda:** ASM a un 7%, Rust a un 3%, Fortran ×1,8 más lento, Zig ×1,6–2.
- **Ronda 19, nubes → C gana:** ×1,11 sobre Rust (borrado); Fortran a un 4–8% de C y ASM escalar a un 3–11%.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Cambiado
- **Multijugador:** protocolo versión 7. Cliente y servidor deben ser ambos de la 1.10.

---

## [1.9.0] - 2026-12-11

Add-ons en YAML y TOML, bloques nuevos con su textura, y mods y add-ons en el servidor.

### Añadido
- **YAML y TOML** para los add-ons, con lectores propios sin dependencias. Los dos dan el mismo código máquina, y los `.json` de antes siguen funcionando porque todo JSON es YAML.
- **Bloques nuevos desde un add-on:** sólidos, luminosos (luz 1–15), transparentes o con gravedad, con textura por patrón o píxel a píxel, sonido y lo que sueltan al romperse.
  - Cada mundo guarda qué número tiene cada bloque (`blocks.txt`): añadir o quitar add-ons no mezcla nada. Un bloque cuyo add-on falta se ve con cuadros violetas, sin perderse.
  - El tipo de bloque lo decide el rango de su número, así que las tablas del motor siguen siendo constantes y comprobadas al compilar. Un bloque de add-on cuesta lo mismo que uno del juego.
- **Mods y add-ons en el servidor dedicado:** las reglas, los comandos y los bloques funcionan para todos. Cada jugador recibe al entrar los bloques nuevos con sus texturas y las recetas, sin instalar nada.
- **Mods nativos:** `set_block` y `give` aceptan los bloques de los add-ons.
- `/give BLOQUE [N]` en modo creativo.
- Ejemplo nuevo: [`gems.yaml`](modding/addons/gems.yaml), con un bloque de cada tipo.
- **Tests (73 en total):** YAML y TOML dicen lo mismo, y con mensajes de error en su sitio; un JSON, un YAML y un TOML equivalentes dan el mismo código máquina; 1.600 archivos rotos al azar no hacen fallar el lector; un servidor real reparte los bloques de los add-ons y ejecuta sus comandos para un jugador.

### Arreglado
- En el modo clásico, los bloques que brillan tomaban el color ámbar de las lámparas: una piedra azul salía marrón. Ahora se ven con su propio color.

### Rendimiento
Binarios portables de la 1.8 y la 1.9, alternados (4 ejecuciones de cada uno, con la máquina en reposo). Mediana de los FPS:

| | 1.8 | 1.9 | 1.8 Vivid | 1.9 Vivid |
|---|---:|---:|---:|---:|
| A ras de suelo · 1280×720 · 16 chunks | 241 | 241 | 172 | 173 |
| A ras de suelo · 960×540 · 8 chunks | 465 | 476 | 302 | 308 |
| Mar abierto · 1280×720 · 16 chunks | 309 | 311 | 114 | 114 |
| Mar abierto · 960×540 · 8 chunks | 548 | 576 | 210 | 214 |
| Volando · 1280×720 · 16 chunks | 211 | 208 | 137 | 135 |

Volando, la 1.9 va un 1,5% por detrás. Se descartaron, midiéndolos, el nuevo color propio de lo que brilla (se rehízo sin un salto por píxel) y la tabla de texturas más grande. El mundo cargado es el mismo salvo una columna que, en esa prueba, termina de mallarse un poco más tarde.

### Cambiado
- Un solo generador aleatorio (`kbx_math::Rng`) y un solo "girar por el camino corto" (`angle_to`), en lugar de las copias que había en cinco sitios.
- Los rayos de sol de Vivid, en C y repartidos entre los hilos.
- **Multijugador:** protocolo versión 6. Cliente y servidor deben ser ambos de la 1.9.

### Competición de lenguajes
- **Fortran** entra como quinto lenguaje. Sigue la misma regla que los demás: se queda solo donde gane.
- **Ronda 16, ruido del terreno → Zig se queda:** Fortran a 18–30%, C gana un 10% con `native` pero pierde un 11% en las releases.
- **Ronda 17, resplandor de Vivid:** en los rayos de sol gana **C** (×1,11 sobre Fortran, ×2,5 sobre Rust); en el desenfoque empatan y se queda Rust.
- Fortran no ganó ninguna ronda, así que no hace falta para compilar el juego. Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

---

## [1.8.0] - 2026-12-11

Visuales vívidos, opcionales y sin GPU, y un mundo que cambia solo.

### Añadido
- **Modo Vivid** (menú, tecla **L** o `--vivid`; apagado por defecto). Todo en la CPU:
  - **Sombras del sol y de la luna**, con un mapa de sombras de 1536×1536 y bordes suaves.
  - **Luces que se mueven:** la lámpara en tu mano, las que hay en el suelo y cada lucerna iluminan lo que tienen cerca.
  - **Agua** con olas, reflejos del cielo y del paisaje, color según la profundidad y brillos del sol.
  - **Resplandor** en lo muy luminoso, **rayos de sol** entre el terreno, bruma con el color del cielo y curva de tono de cine.
- **Arena con física:** sin apoyo cae con aceleración, se hunde despacio en el agua y se amontona donde aterriza.
- **La hierba** se extiende a la tierra de al lado y muere si la tapan. **Las hojas** se secan cuando talas el tronco.
- En el multijugador todo esto lo simula el servidor.
- **CI:** la prueba en Linux dibuja también en modo Vivid.
- **Tests (64 en total):** la sombra cae donde debe, el agua es más azul, las luces alumbran solo cerca, la imagen no depende del número de hilos, la arena se apila igual a cualquier velocidad de frames, y un servidor real hace caer la arena que pone un cliente.

### Arreglado
- Las nubes tenían una costura recta donde se repetía la textura.
- La prueba en Linux del CI contaba como add-on el `README.md` de los ejemplos, y por eso salía en rojo en la 1.7. El juego funcionaba bien.

### Rendimiento
Binario portable. El modo clásico va igual que en la 1.7.

| Con Vivid | Clásico | Vivid |
|---|---:|---:|
| A ras de suelo · 1280×720 · 16 chunks | 252 FPS | **178 FPS** |
| A ras de suelo · 960×540 · 8 chunks | 473 FPS | **311 FPS** |
| Volando · 1280×720 · 16 chunks | 207 FPS | **143 FPS** |
| Mar abierto · 1280×720 · 16 chunks | 317 FPS | **117 FPS** |

Vivid usa unos 15 MB más de RAM, solo mientras está activo.

### Competición de lenguajes
- **Ronda 14, mapa de sombras → Rust:** C un 6–7% por detrás, Zig un 37–55%.
- **Ronda 15, iluminación por píxel → C:** Zig descubrió sin querer que las lecturas dispersas (`gather`) eran el freno; con esa lección, C bajó de 15 a 9,5 ms.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Cambiado
- **Multijugador:** protocolo versión 5. Cliente y servidor deben ser ambos de la 1.8.

---

## [1.7.0] - 2026-12-11

Add-ons en JSON que se compilan a código máquina, y hasta un 47% más de FPS con agua.

### Añadido
- **Add-ons en JSON** ([guía](modding/addons/README.md)): reglas, comandos del chat y recetas nuevas sin saber programar ni instalar nada. Se copian en la carpeta `addons`.
  - Un compilador propio, sin dependencias, los convierte en **código x86-64** al abrir el mundo: los ejemplos tardan menos de 0,2 ms cada uno.
  - El código llama a las mismas funciones que los mods nativos (`KbxApi`).
  - Los errores se avisan con archivo, línea y columna.
  - Cada evento tiene un presupuesto de trabajo: un add-on no puede colgar el juego.
- **Cuatro add-ons de ejemplo:** torres, lucernas de noche, búsqueda del tesoro y recetas de invierno.
- `--check-addon ARCHIVO.json` compila un add-on y muestra sus errores sin abrir el juego.
- La lista de recetas se desplaza cuando no caben todas.
- **CI:** la prueba en Linux carga los add-ons de ejemplo en el juego.
- **Tests (58 en total):** 4.000 programas al azar, compilados e interpretados, hacen exactamente lo mismo; los add-ons de ejemplo se usan en un mundo real; y el test del rasterizador incluye ahora un lago.

### Rendimiento
- **Add-ons:** en un bucle de 99.999 vueltas con condiciones y cuentas, el código compilado tarda 476 µs. Un intérprete de las mismas reglas tarda 6.922 µs (×14,5), y el mismo bucle en C con `-O2`, 312 µs.
- **Agua:** binarios portables de la 1.6 y la 1.7, alternados (4 ejecuciones de cada uno):

| | 1.6 | 1.7 | |
|---|---:|---:|---:|
| Mar abierto · 1280×720 · 16 chunks | 216 FPS | 318 FPS | **+47%** |
| Mar abierto · 960×540 · 8 chunks | 392 FPS | 567 FPS | **+45%** |
| Tierra · 1280×720 · 16 chunks | 206 FPS | 213 FPS | +3% |
| Tierra · 960×540 · 8 chunks | 434 FPS | 437 FPS | igual |

### Competición de lenguajes
- **Ronda 13, agua translúcida → Rust AVX2:** C iba entre un 10% y un 30% por detrás, y Zig entre un 60% y un 120%. Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

---

## [1.6.0] - 2026-12-11

Tres criaturas nuevas, y hasta un 17% más de FPS a ras de suelo.

### Añadido
- **Saltaduna** (arena): tímida, avanza a saltos y huye antes de que llegues.
- **Cuernoescarcha** (nieve): grande, lanudo y lento; vuelve con su manada y no huye si le pegas.
- **Lucerna** (de noche): vuela y brilla con luz propia, da vueltas alrededor de las lámparas y se eleva hasta perderse al amanecer.
- Cada una tiene modelo, texturas y voz propios, generados por código, y en el multijugador las simula el servidor.
- **Mods:** función `spawn_creature` (al final de `KbxApi`, así que los mods de la versión 1 siguen valiendo) y los sonidos de las criaturas nuevas.
- **Tests (53 en total):** el comportamiento de cada criatura, el recorrido en ASM contra el escalar, las cajas proyectadas, y la visibilidad tras editar y descargar el mundo.

### Rendimiento
Binarios portables de la 1.5 y la 1.6, alternados (4 ejecuciones de cada uno):

| | 1.5 | 1.6 | |
|---|---:|---:|---:|
| A ras de suelo · 1280×720 · 16 chunks | 214 FPS | 249 FPS | **+17%** |
| A ras de suelo · 960×540 · 8 chunks | 457 FPS | 489 FPS | **+7%** |
| Volando · 1280×720 · 16 chunks | 195 FPS | 209 FPS | **+7%** |
| Volando · 960×540 · 8 chunks | 431 FPS | 445 FPS | **+3%** |

- **Secciones tapadas:** lo que el terreno cercano oculta por completo ya no se transforma ni se rasteriza. A ras de suelo con 16 chunks son dos de cada tres secciones. La comprobación usa la profundidad de ese mismo frame, así que no falta nada de lo visible: un test compara 120 fotogramas por resolución con el render escalar, bit a bit.
- **Recorrido de visibilidad:** de 160 a 67 µs por frame.

### Competición de lenguajes
- **Ronda 11, proyección de cajas → Rust:** ASM empezó ganando por un 44%, pero era un truco de algoritmo; al dárselo a todos, Rust AVX2 quedó por delante.
- **Ronda 12, recorrido de visibilidad → ASM:** ×1,17 sobre el mejor Rust, ×1,25 sobre C y ×1,35 sobre Zig.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Cambiado
- **Multijugador:** protocolo versión 4. Cliente y servidor deben ser ambos de la 1.6.

---

## [1.5.0] - 2026-12-11

Hasta un 24% más de FPS, y sonido en Linux.

### Rendimiento
Binarios portables de la 1.4 y la 1.5, alternados (4 ejecuciones de cada uno):
- 960×540 · 8 chunks: **+14%** (370 → 421 FPS).
- 1280×720 · 16 chunks: **+24%** (155 → 192 FPS); 1% low de ~107 a ~126.
- El motivo: el 73% de los triángulos de cada vista quedaba tapado y aun así se preparaba. Un **mapa de profundidad grueso** (la más lejana de cada bloque de 8×8 píxeles) los descarta antes.
- La imagen y las profundidades son idénticas, bit a bit, a las del rasterizador escalar.

### Añadido
- **Sonido en Linux:** el protocolo nativo de PulseAudio hablado por su socket Unix, sin `libpulse` (`pulse.rs`, y `pulseproto.rs` con la parte pura). PipeWire ofrece el mismo protocolo. Sin servidor de sonido, el juego sigue en silencio.
- **CI:** la prueba en Linux usa también una tarjeta de sonido virtual, **graba lo que suena** y comprueba que al abrir el menú se oye el clic.
- **Tests (47 en total):** fotogramas completos del rasterizador AVX2 contra el escalar (con LOD, niebla, sin mipmaps y anchos que no son múltiplos de 8); mensajes de PulseAudio, también truncados.

### Competición de lenguajes
- **Ronda 10, raster por franjas → Rust:** C iba entre un 1% y un 10% por delante, sin llegar al 5% de forma estable; Zig perdía por un 50%. Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Cambiado
- El shader de spans AVX2 desaparece: el nuevo rasterizador por franjas lo incluye.

---

## [1.4.0] - 2026-12-11

API de mods y geometría del render en C.

### Añadido
- **API de mods, versión 1** ([modding/kebitx_mod.h](modding/kebitx_mod.h), guía en [modding/README.md](modding/README.md)):
  - Un mod es una biblioteca nativa que exporta una función C; se carga desde la carpeta `mods`, solo en mundos locales.
  - Avisos al mod: inicio, fin, cada frame, comandos del chat y bloques rotos o colocados por el jugador.
  - Funciones para el mod: leer y cambiar bloques, posición y mirada del jugador, objetos, hora, musguitos, chat y sonidos.
  - Los mods con otra versión de la API, o dañados, se rechazan con un aviso sin parar el juego.
- **Cuatro mods de ejemplo**, uno por lenguaje: C, Zig, Rust y ensamblador x86-64 (la misma fuente para Windows y Linux).
- **Carga de bibliotecas** propia en `kbx_platform` (`LoadLibraryW` / `dlopen`).
- `/mods` en el chat y `--no-mods`.
- Las releases incluyen la carpeta `modding`.
- **Tests (45 en total):** los cuatro mods de ejemplo se compilan, se cargan y se usan; la geometría en C da los mismos triángulos que el camino escalar, con recortes, agua y LOD.

### Competición de lenguajes
- **Ronda 9, geometría del render → C:** ×2,3 sobre el Rust anterior, ×1,2 sobre Rust SSE y ×1,09 sobre Zig, con triángulos idénticos. Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Rendimiento
Binarios portables de la 1.3 y la 1.4, alternados:
- 960×540 · 8 chunks: **+3,5–4,5% de FPS** en dos tandas (385 → 403 y 360 → 373).
- 1280×720 · 16 chunks: **+2,7%** (153 → 158).

### Cambiado
- Las releases compilan las partes en C y Zig para x86-64-v2, como las de Rust (antes, para el nivel básico).

---

## [1.3.0] - 2026-12-11

Linux, con X11 hablado directamente, y las rondas 7 y 8 de la competición.

### Añadido
- **Linux (x86-64):**
  - Ventana, teclado, ratón y presentación con el **protocolo X11 por su socket Unix**, sin `libX11` ni `libxcb` (`x11.rs`, y `xproto.rs` con la parte pura). También funciona en Wayland a través de XWayland.
  - Autorización `MIT-MAGIC-COOKIE-1`, cursor invisible propio, captura del ratón y cierre desde el gestor de ventanas.
  - El servidor dedicado funciona sin pantalla.
  - Sin sonido por ahora.
- **CI en Linux de verdad:** compila y prueba todo el proyecto, y luego **juega bajo un servidor X virtual** (`.github/linux-smoke.sh`). Comprueba en la pantalla X que se ve el mundo, que Esc abre el menú y que "Save and quit" termina bien, y guarda las capturas.
- **Releases para Linux:** cada tag publica también un `.tar.gz`.
- **Tests (43 en total):** peticiones, autorización, respuesta inicial (también truncada), eventos y teclado de X11; escalador ASM contra el escalar.

### Competición de lenguajes
- **Ronda 7, luz por vértice y AO → Zig:** ×1,2 sobre Rust; C quedó muy cerca. Mallar una columna baja un ~4%. Sustituir el *gather* del shader por lecturas escalares fue un empate.
- **Ronda 8, escalador de filas → ASM** (`vpermd`): ×1,17 sobre C y Rust AVX2, ×4,6 sobre Rust escalar.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Corregido
- **Enlazado en Linux:** las partes en Zig y C se compilan ahora con `-fPIC`. Sin ello, el ejecutable no enlazaba al añadir la luz por vértice en Zig.

### Rendimiento
- **FPS en Windows sin cambios**, medidos alternando los binarios portables de la 1.2 y la 1.3: 319 frente a 317 a 960×540 (5 ejecuciones de cada uno) y 140 frente a 141 a 1280×720 con 16 chunks (3 de cada uno).

---

## [1.2.0] - 2026-12-09

Ronda 6 de la competición, CI en Windows y Linux, y releases automáticas.

### Competición de lenguajes, ronda 6: compresión RLE de `.kbxc`
- Primero se mejoró el algoritmo del titular (regla 3): Rust busca el final de cada racha comparando 8 bytes a la vez. Pasa de 19–26 µs a **4,4–4,8 µs por columna (×4,3)**.
- Después compitieron C (AVX2), Zig (`@Vector(32, u8)`) y ASM (AVX2 `vpcmpeqb`/`vpmovmskb`/`tzcnt`) con salida idéntica bit a bit. Los tres quedaron en 4,6–4,8 µs.
- **Empate → se queda Rust** y los retadores se borran. El 53% de las rachas mide menos de 8 bytes, así que vectores más anchos no ayudan.
- Corregida una medición injusta: el envoltorio de los retadores rellenaba con ceros 64 KB por llamada.
- Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).

### Añadido
- **`.github/workflows/ci.yml`:** en cada push a `main` y en cada pull request.
  - **Windows:** compila todo con los warnings como errores, ejecuta todos los tests y el perfilador.
  - **Linux:** prueba los crates portables, incluidas las partes en Zig, C y ASM con la convención System V.
  - Zig se descarga de ziglang.org y se verifica su SHA-256; no se usan *actions* de terceros.
- **`.github/workflows/release.yml`:** al subir un tag `vX.Y.Z`:
  - Comprueba que coincide con `Cargo.toml` y pasa los tests.
  - Compila un `.exe` portable (x86-64-v2; AVX2 y PCLMULQDQ se eligen al ejecutar).
  - Publica la release marcada como **Latest**, con el `.zip`, su SHA-256 y las notas de esa versión sacadas de este CHANGELOG.
- **README:** insignias de CI y de la última release, y un enlace de descarga.
- **Test:** la búsqueda de rachas de 8 bytes da lo mismo que la de byte a byte (300 entradas aleatorias y casos límite).

### Notas
- **Binario de la release:** es ~11% más lento que uno compilado con `target-cpu=native` (343 frente a 386 FPS a 960×540), a cambio de funcionar en cualquier CPU x86-64-v2.
- **Linux pasa a la 1.3.**

---

## [1.1.0] - 2026-12-09

Ronda 5 de la competición de lenguajes, criaturas en el multijugador y sonido estéreo.

### Competición de lenguajes, ronda 5
Retadores en C, Zig y ASM para las rutas nuevas de la 0.9 y la 1.0, verificados bit a bit contra Rust. Detalle en [docs/LANGUAGE_COMPETITION.md](docs/LANGUAGE_COMPETITION.md).
- **CRC-32 → ASM** (`asm/crc32.S`): plegado con `vpclmulqdq`, 64 bytes por iteración.
  - 1,30 µs por columna, frente a 64,6 µs en Rust (**×50**) y 15,1 µs en C *slicing-by-8* (×11,6).
  - Lo usan el guardado, la carga y el envío de columnas por red.
  - Una sola fuente para Windows y Linux; la tabla de Rust queda para los bytes finales y para CPUs sin PCLMULQDQ.
- **Gradación de color → C** (`c/post.c`): ×1,55 sobre Rust. La versión ASM con `vpgatherdd` empató con Rust, frenada por el microcódigo contra *Downfall* de esta CPU.
- **Nubes:** se queda Rust (C y Zig mejoraban menos de un 5%).
- **Mezclador:** se queda Rust (ningún retador ganó de forma estable).
- **Borrados:** Rust de la gradación, ASM de la gradación, C y Zig de las nubes, Zig y ASM del mezclador y el CRC en C.
- **`build.rs`:** ensambla `.S` con el toolchain de Zig (`asm/abi.h` adapta las convenciones de llamada Win64 y System V).

### Añadido
- **Crate `kbx_life`**: la física de cajas y la simulación de los musguitos, compartidas por el juego y el servidor.
- **Criaturas en el multijugador:**
  - El servidor las simula alrededor de todos los jugadores (máximo 10 por jugador) y envía a cada uno las que tiene a menos de 96 bloques, a 10 Hz.
  - El cliente las interpola y las dibuja.
  - Los golpes viajan como `Hit` y el servidor los acepta a menos de 6 bloques de los ojos.
  - El canto de cada criatura se marca en la actualización y suena en todos los clientes.
- **Sonido estéreo:**
  - Salida de 2 canales.
  - Cada voz tiene ganancia izquierda y derecha: el oído lejano baja al 30% con el panorama completo.
  - Los sonidos del mundo suenan hacia el lado de donde vienen.
- **Tests:** CRC en ASM contra la tabla en todas las longitudes críticas; la prueba de red incluye ver una criatura, golpearla y que el servidor lo confirme; el mezclador con panorama.

### Cambiado
- **Protocolo de red versión 3** (`Mobs`, `Hit`): no es compatible con clientes 1.0.
- `kbx_bench` volvía a compilar: no compilaba desde la 0.9 por el cambio de interfaz del sombreado, porque no entra en el build por defecto. Ahora mide también la gradación, las nubes, el mezclador y el CRC.

### Rendimiento
- FPS iguales a la 1.0 dentro del ruido: 960×540 · 8 chunks **386 / 200**; 1280×720 · 16 chunks **163 / 110**. La gradación ya pesaba poco repartida entre 12 hilos.
- La ganancia de esta versión está en guardar, cargar y enviar columnas: el CRC pasa de 65 µs a 1,3 µs por columna.

---

## [1.0.0] - 2026-12-09

Primera versión estable: criaturas, sonido y menú de ajustes.

### Añadido
- **Musguitos (*mosslings*)**, criaturas originales de Kebitx:
  - Aparecen en grupos sobre la hierba de día (hasta 10 cerca del jugador) y desaparecen a más de 72 bloques.
  - Pasean, suben escalones de un salto y evitan el agua y las caídas de más de 2 bloques.
  - Miran al jugador cuando se acerca y huyen piando si les pega (rayo contra su caja, delante del bloque apuntado).
  - Usan la física de colisiones del jugador; modelo de cajas animado con texturas propias.
- **Crate `kbx_audio`:**
  - Sintetizador: 26 sonidos generados por código con ruido filtrado, envolventes y osciladores, 3 variantes cada uno.
  - Mezclador de 32 voces con saturación.
  - Salida por `winmm.dll` con FFI propia: anillo de 5 búferes de 256 muestras (~29 ms) y temporizador a 1 ms.
- **Sonidos en el juego:**
  - Romper, colocar y pisar según el material.
  - Chapoteo al caer al agua, recoger objetos, crafteo, clic de menú, aviso de chat y canto de los musguitos, que baja con la distancia.
- **Menú de pausa (Esc)**, con teclado o ratón:
  - Distancia de visión (4–24 chunks), nubes, gradación, volumen y sensibilidad del ratón.
  - Los cambios se aplican al momento y se guardan en `kebitx-craft.cfg`; las opciones de línea de comandos tienen prioridad.
  - En un mundo local el juego se detiene; en línea, no.
  - Se abre solo si la ventana pierde el foco.
- **Ventana:** posición del cursor (`cursor_pos`) y teclas ← →.
- **Opciones:** `--mute`, `--sound-test FILE.wav` y `--demo menu|creatures`.
- **Tests (36 en total):** sonidos audibles, acotados, deterministas y sin clic final; mezclador; atenuación por distancia; ajustes que soportan archivos rotos; navegación del menú con teclas y ratón; rayo contra caja; un material para cada bloque.

### Cambiado
- **Esc:** con el inventario abierto lo cierra y vuelve al juego; si no, abre o cierra el menú.
- Las demos que no son de mundo ya no construyen el pilar de agua.
- `.gitignore` excluye `kebitx-craft.cfg`.

### Rendimiento
- Sin coste medible: 960×540 · 8 chunks **387 / 200**; 1280×720 · 16 chunks **165 / 112**.
- En modo benchmark el audio está desactivado y los ajustes guardados se ignoran, para que siga siendo reproducible.

### Limitaciones
- **Criaturas:** solo en mundos locales.
- **Sonido:** mono.

---

## [0.9.0] - 2026-12-09

Identidad visual propia y chat.

### Añadido
- **Luz de color:**
  - Cada píxel mezcla la luz del sol (cálida), la del cielo (fría, en las sombras) y la de las lámparas (ámbar), con colores que cambian con la hora: naranja al atardecer y azul luna de noche.
  - La luz de cielo y la de bloque viajan por separado en cada vértice.
- **Sombreado por dirección del sol:** cada cara se ilumina según la posición del sol, en lugar de un valor fijo por eje.
- **Agua translúcida:** segunda pasada con mezcla alfa y sin escribir profundidad.
- **Nubes:** capa a 118 bloques generada con el ruido fBm de Zig. Se mueven con el viento y toman el color del cielo.
- **Gradación de color y viñeta:** curva de tono con luces cálidas y sombras frías (tecla **G**).
- **Texturas rediseñadas** con un estilo propio, todas repetibles sin costuras:
  - piedra en capas, pradera con flores y musgo, arena con ondas;
  - agua con cáusticas, tablones con veta, adoquín por celdas;
  - ladrillo de terracota, lámpara de cristal ámbar facetado.
- **Pinos cónicos** en la tundra y en parte de los bosques.
- **Chat en el multijugador:**
  - **Enter** para escribir; Enter envía y Esc cancela. Mientras se escribe, el juego no recibe teclas.
  - Mensajes con colores según el tipo (jugadores, avisos, servidor), ajustados por palabras y que se desvanecen a los 10 s.
  - El servidor limpia cada línea (sin caracteres de control, máximo 120) y limita el spam a 5 líneas seguidas y luego 1 por segundo.
  - Comando `say` en la consola del servidor.
  - Comandos locales: `/help`, `/seed`, `/pos` y `/time`.
- **Entrada de texto:** `kbx_platform` recoge `WM_CHAR`, así que respeta la distribución del teclado y las teclas muertas (tildes).
- **Fuente:** signos `! ? ¡ ¿ ' " _ < * # % @ ;` y `Ñ`; las vocales con tilde se dibujan con su letra base.
- **Opciones** `--no-clouds`, `--no-grading` y `--demo chat`.
- **Tests (28 en total):**
  - el sombreado AVX2 y el escalar son idénticos, también con luz de color;
  - las sombras son frías y la luz del sol cálida;
  - el agua mezcla sin escribir profundidad;
  - la gradación empaquetada es exacta;
  - chat: codificación, limpieza, límite de spam y entrega por TCP real;
  - ajuste de líneas y glifos.

### Cambiado
- **Protocolo de red versión 2:** los clientes 0.8 no pueden conectarse a un servidor 0.9, ni al revés.
- La luz que reciben avatares y objetos es la luz de cielo sin aplicar; el renderizador aplica la hora del día.

### Rendimiento
- **Coste de la identidad visual:** de ~0,7 ms a **~0,25 ms** por frame tras optimizar.
  - Nubes en punto fijo 16.16, con la cobertura precalculada y saltando el cielo despejado.
  - Gradación con tablas ya desplazadas y la viñeta aplicada a rojo y azul en una sola multiplicación.
- 960×540 · 8 chunks: **395 / 211** (v0.8: 445 / 210).
- 1280×720 · 16 chunks: **165 / 110** (v0.8: 180 / 115).
- Los 1% low no cambian. Con `--no-clouds --no-grading` vuelve a ~430 FPS.

---

## [0.8.0] - 2026-12-09

Multijugador.

### Añadido
- **Crate `kbx_net`** con protocolo binario propio sobre TCP (`std::net`, cero crates):
  - Frames con longitud prefijada y *handshake* con versión de protocolo.
  - Decodificación que rechaza sin caerse cualquier entrada mal formada: longitudes absurdas, datos truncados o sobrantes, NaN, UTF-8 inválido, contadores imposibles.
  - Conexión no bloqueante con búferes, que nunca detiene el juego ni el servidor.
- **Servidor dedicado** (`--server`, `--port`), sin ventana y autoritativo:
  - Valida cada edición (alcance de 8 bloques, bloque permitido, objetivo correcto) y corrige al cliente si la rechaza.
  - Simula el agua y difunde los cambios.
  - Carga el mundo alrededor de todos los jugadores a la vez y lo guarda (autoguardado; consola `list`, `save` y `stop`).
- **Transmisión mínima del mundo:** solo las columnas que difieren de la semilla, en formato `.kbxc`. Cada cliente genera el resto.
- **Cliente** (`--connect HOST[:PUERTO]`, `--name`): edición optimista confirmada o corregida por el servidor, hora del día sincronizada y avisos de entrada y salida.
- **Avatares** de los demás jugadores (cabeza con cara, cuerpo, brazos y piernas animados al caminar), movimiento interpolado y nombre flotante. Texturas de avatar generadas por código.
- **Mundo:**
  - Streaming alrededor de varios centros a la vez (`stream_around`).
  - Modo sin mallas para el servidor (`headless`).
  - Diario de cambios (`record_changes`).
  - Marca `custom` por columna.
  - `apply_column` para instalar columnas recibidas.
- **Tests (23 en total):** codificación de todos los mensajes, frames parciales y múltiples, entradas hostiles, y una **prueba de integración sobre TCP real** con un servidor y tres clientes.

### Notas
- **Sin autenticación ni cifrado:** pensado para red local o gente de confianza.
- **Inventario y objetos caídos:** siguen siendo locales de cada jugador; el chat queda para más adelante.

---

## [0.7.2] - 2026-12-09

Ronda 4 de la competición: el greedy meshing, que era el mayor coste del streaming.

### Rendimiento
- **Binary greedy meshing ×2,4** (mallar una columna: 1.735 → ~720 µs con luz incluida; LOD: 529 → 416 µs), con quads idénticos (huella golden).
  - Antes se consultaban el bloque y su vecino en las 4.096 celdas de una sección para cada una de las 6 direcciones (24.576 pares, con comprobaciones de límites).
  - Ahora cada fila de 16 celdas se convierte en máscaras de bits por clase (aire, agua, cristal, hojas), y la visibilidad de una fila entera son unas pocas operaciones de bits.
  - La luz y la AO solo se calculan para las caras visibles, y las capas sin caras visibles se saltan.
- **Carga inicial:** 113 → 86 ms (8 chunks) y 368 → 292 ms (16 chunks).
- FPS: 440–452 / 1% low 206–219 (960×540, 8 chunks), en 3 ejecuciones.

### Añadido
- **Prueba en tiempo de compilación** sobre los 65.536 pares (bloque, vecino): la regla de bits equivale exactamente a `face_visible`. Si cambian las reglas de bloques, el build falla.

### Cambiado
- `face_visible` pasa a ser `const fn`.

### Notas de la competición
- **Sin retador SIMD en Zig esta vez:** tras el binary meshing, el coste restante es la luz por vértice de cada cara visible, un trabajo irregular por cara donde SIMD no aporta una ventaja estructural. Volverá a competir si la medición lo justifica.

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
