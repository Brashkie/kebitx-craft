# 📄 Add-ons en YAML y TOML

Un add-on cambia el juego **sin saber programar en C ni instalar un compilador**: es un archivo de texto con reglas del tipo "cuando pase esto, haz aquello", **bloques nuevos** con su textura, **criaturas nuevas** con su cuerpo, **construcciones** y recetas. Al abrir el mundo, Kebitx lo **compila a código máquina x86-64**. Mientras juegas no se interpreta nada. En otras CPUs (ARM64) lo ejecuta un intérprete que hace exactamente lo mismo, unas 11 veces más lento, y aun así de sobra para un evento.

Se escribe en **YAML** (`.yaml`, `.yml`) o en **TOML** (`.toml`), lo que te resulte más cómodo. Los dos dan exactamente el mismo código máquina. Los add-ons en JSON de las versiones 1.7 y 1.8 (`.json`) siguen funcionando: todo JSON es YAML válido.

| | 📄 Add-on | ⚙️ [Mod nativo](../README.md) |
|---|---|---|
| Se escribe en | YAML o TOML | C, Zig, Rust o ASM |
| Necesitas | Un editor de texto | Un compilador |
| Velocidad | Código máquina, ×14,5 más rápido que interpretado | Código máquina optimizado, con SIMD e hilos |
| Puede tocar | Solo lo que dice esta página | Lo que dice su interfaz; corre aislado en su propio proceso |
| Si tiene un error | Se avisa con línea y columna | Se cierra él, no el juego |
| En un servidor | Sí, para todos | Sí, para todos |

## Instalar

Crea una carpeta `addons` en el directorio **desde el que arrancas el juego** (o el servidor) y copia dentro los archivos. Se cargan por orden alfabético; `/mods` en el chat los lista y `--no-mods` los desactiva.

- **Mundo local:** funcionan para ti.
- **Servidor dedicado:** funcionan **para todos los jugadores**. Al entrar, cada jugador recibe los bloques nuevos con sus texturas y las recetas, **sin instalar nada**. Las reglas `every` se ejecutan cada vez desde la posición de un jugador distinto.

| Ejemplo | Formato | Qué hace |
|---|:-:|---|
| [`critters.yaml`](critters.yaml) | YAML | **Dos criaturas nuevas:** el pompón (curioso, de día) y el murciélago de brasa (vuela de noche y brilla); `/puffs` llama a tres pompones |
| [`gems.yaml`](gems.yaml) | YAML | **Cuatro bloques nuevos** (rubí, piedra lunar que brilla, cristal escarchado con agujeros, grava que cae) y sus recetas |
| [`ruins.yaml`](ruins.yaml) | YAML | **Pozos y torres en ruinas** repartidos por el mundo; `/hut` construye una cabaña y `/sky` cambia el clima |
| [`architect.yaml`](architect.yaml) | YAML | `/tower ALTURA` levanta una torre hueca con una lámpara donde miras |
| [`treasure_hunt.toml`](treasure_hunt.toml) | TOML | Cada 10 piedras de las profundidades, una lámpara; `/treasure` dice cuántas llevas |
| [`fireflies.toml`](fireflies.toml) | TOML | De noche aparecen lucernas a tu alrededor |
| [`winter_crafts.toml`](winter_crafts.toml) | TOML | Tres recetas nuevas |

Para comprobar un add-on sin abrir el juego:

```sh
kebitx-craft --check-addon addons/mi_addon.yaml
```

En modo creativo, `/give NOMBRE [CANTIDAD]` te da cualquier bloque, también los de los add-ons.

## El primero

**YAML**

```yaml
format: 1
name: saludo
vars:
  rotos: 0
on:
  - event: start
    do:
      say: bienvenido
  - event: broken
    if: block == stone && y < 40
    do:
      - rotos += 1
      - say: "llevas {rotos} piedras del fondo"
```

**El mismo en TOML**

```toml
format = 1
name = "saludo"

[vars]
rotos = 0

[[on]]
event = "start"
do = { say = "bienvenido" }

[[on]]
event = "broken"
if = "block == stone && y < 40"
do = ["rotos += 1", { say = "llevas {rotos} piedras del fondo" }]
```

> **YAML, cuidado con dos cosas:** una sangría se hace con espacios (no tabuladores), y un texto que empieza por `{` o `!`, o que contiene `: `, va entre comillas: `say: "{n} piedras"`, `if: "!target"`.

## Estructura

| Campo | Qué es |
|---|---|
| `format` | Siempre `1` (obligatorio) |
| `name` | Nombre del add-on (obligatorio) |
| `blocks` | Bloques nuevos |
| `creatures` | Criaturas nuevas |
| `structures` | Construcciones |
| `vars` | Variables propias y su valor inicial. **Se guardan con el mundo.** Si cambias el valor inicial de una, los mundos donde ya existía conservan el suyo |
| `on` | Lista de reglas |
| `commands` | Comandos del chat |
| `recipes` | Recetas de crafteo |

**Reglas (`on`)**: cada una lleva `event` o `every`, un `if` opcional y un `do` con una acción o una lista.

| Cuándo | Valores disponibles |
|---|---|
| `event: start`: al abrir el mundo | |
| `event: broken`: el jugador rompe un bloque | `x`, `y`, `z`, `block` |
| `event: placed`: el jugador coloca un bloque | `x`, `y`, `z`, `block` |
| `event: dawn` / `event: dusk`: sale / se pone el sol | |
| `event: rain` / `event: clear`: empieza / deja de llover | |
| `every: 5`: cada 5 segundos | |

**Comandos**: `/tower 20` ejecuta el comando `tower` con `height` a 20. Sin número, se usa el valor por defecto. Hasta 4 valores.

**Recetas**: de 1 a 3 ingredientes y un resultado; pueden usar los bloques de cualquier add-on.

```yaml
recipes:
  - in: {ruby: 1, glass: 1}
    out: {moonstone: 2}
```

## Bloques nuevos

```yaml
blocks:
  moonstone:
    light: 11            # brilla (1 a 15)
    sound: glass         # stone, dirt, sand, wood, glass, leaves o snow
    drops: moonstone     # qué da al romperlo: otro bloque, o nothing
    texture:
      pattern: tiles
      colors: ["#a8c8f0", "#5878b0"]
```

Un bloque es **sólido** por defecto. También puede ser **una sola** de estas cosas:

| | Qué hace |
|---|---|
| `light: 1..15` | Brilla e ilumina lo que tiene cerca |
| `clear: true` | La luz y la vista lo atraviesan, como el cristal; su textura puede tener agujeros |
| `falls: true` | Sin apoyo cae, como la arena |

**Texturas**, de 16×16. Pueden ser iguales en todas las caras, o distintas con `top`, `side` y `bottom` (las que faltan toman la de `side`).

- **Un patrón y sus colores:** `plain`, `stone`, `planks` (1 color) o `bricks`, `tiles`, `stripes`, `checker`, `ore`, `crystal` (2 colores).
- **Píxel a píxel:** 16 líneas de 16 caracteres, y qué color es cada carácter. En los bloques `clear`, el color `clear` es un agujero.

```yaml
texture:
  colors:
    "#": "#e8f4ff"
    ".": clear
  pixels: |
    ################
    #..............#
    ...
```

Cada mundo recuerda qué número interno tiene cada bloque (el archivo `blocks.txt` de su carpeta), así que puedes añadir y quitar add-ons sin que se mezclen. Si quitas un add-on, sus bloques siguen en el mundo con una textura de cuadros violetas hasta que lo vuelvas a poner.

## Criaturas nuevas

```yaml
creatures:
  puffball:
    behaviour: curious      # curious, shy, herd, flying o swimming
    lives_on: [grass]       # dónde aparece (bloques del juego o de add-ons)
    time: day               # day o night
    voice: mossling         # la llamada de una de las criaturas del juego
    glows: false            # si brilla (ilumina lo que tiene cerca en Vivid)
    speed: 1.1              # bloques por segundo al pasear
    parts:
      - at: [0, 0.42, 0]          # centro, desde los pies: x derecha, y arriba, z adelante
        size: [0.62, 0.56, 0.62]  # tamaño en bloques
        texture: {pattern: stone, colors: ["#f0d8e8"]}
        face: {pattern: plain, colors: ["#302028"]}   # la cara de delante (opcional)
        moves: head
```

| Forma de ser | Qué hace |
|---|---|
| `curious` | Pasea y mira a quien se acerca; si le pegas, huye |
| `shy` | Avanza a saltos y escapa antes de que llegues |
| `herd` | Vuelve con los de su especie; si le pegas, no huye |
| `flying` | Vuela sobre el suelo y acude a las lámparas; las de noche se van al amanecer |
| `swimming` | Nada en grupo y no sale del agua; en `lives_on` se pone `water` |

Cada pieza es una caja con su textura (como las de los bloques, también con `top`, `side` y `bottom`) y una forma de moverse: `still`, `leg` (las esquinas opuestas a la vez, como al andar), `wing`, `head` o `tail`. Su tamaño para chocar sale de las piezas. Caben hasta 24 piezas, 8 texturas distintas por criatura y 60 especies nuevas.

## Construcciones

```yaml
structures:
  well:
    blocks: {"#": mossy_stone, "~": water, "=": planks, "*": lamp}
    layers:            # de abajo arriba; cada dibujo es una capa vista desde el cielo
      - |
        ###
        #~#
        ###
      - |
        ===
        =*=
        ===
    appears: {on: [grass], one_in: 90}
```

- **`blocks`** dice qué bloque es cada carácter. Un **espacio** deja lo que haya; para vaciar, dale un carácter a `air`.
- **`appears`** (opcional): sale sola en el terreno **nuevo**, sobre esos bloques y, como mucho, en uno de cada `one_in` chunks (desde 4). Busca el sitio más llano y se gira al azar. En un mundo ya empezado aparece en los chunks que no hayas tocado, cuando se generan.
- **Con una acción:** `build: well` y `at: [x, y, z]`, que es el centro de la capa de abajo. `turn: 1` la gira un cuarto de vuelta.
- Hasta 8.192 bloques, 48×48 de planta y 96 capas.

## Acciones

| Acción | YAML |
|---|---|
| Cambiar una variable | `n = n * 2 + 1`, y también `+=`, `-=`, `*=` |
| Escribir en el chat | `say: "van {n} de {n + 10}"` (para una llave suelta, `{{`) |
| Poner un bloque | `place: lamp` y `at: [x, y + 1, z]` (con `air` se quita) |
| Construir | `build: hut`, `at: [x, y, z]` y, si quieres, `turn: 1` |
| Dar objetos | `give: glass` y `count: 3` |
| Hacer aparecer una criatura | `spawn: mossling` y `at: [player.x, player.z]` |
| Reproducir un sonido | `sound: pickup` |
| Cambiar la hora | `hour: 6` (0 a 23; amanece a las 6) |
| Cambiar el clima | `weather: rain` o `weather: clear` |
| Decidir | `if: n > 3`, `then: [...]`, `else: [...]` |
| Repetir | `repeat: 10`, `as: i`, `do: [...]` (`i` va de 0 a 9) |

- **Criaturas:** `mossling`, `dunehopper`, `frosthorn`, `glimmer`, `fernstag`, `pebblet`, `skylark`, `finling` (solo en el agua), `shellback`, `duskfox`, `hushwing`, `snowpuff`, `bramblebeetle`, y las de cualquier add-on.
- **Sonidos:** `pickup`, `click`, `splash`, `chat`, y las voces `mossling`, `dunehopper`, `frosthorn`, `glimmer`, `skylark`, `duskfox` y `hushwing` (desde la 1.18).

## Expresiones

Donde va un número puedes escribir una expresión. Todos los números son enteros.

- **Operadores:** `+ - * / %`, `== != < <= > >=`, `&& || !` y paréntesis. Una condición vale 1 o 0.
- **Bloques, por su nombre:** `air`, `stone`, `dirt`, `grass`, `sand`, `water`, `log`, `leaves`, `planks`, `bedrock`, `cobblestone`, `snow`, `glass`, `brick`, `lamp`, `cactus`, `birch_leaves`, `autumn_leaves`, `needles`, `frost_needles`, `birch_log`, `pine_log`, `mossy_stone`, y los de cualquier add-on.
- **El jugador:** `player.x`, `player.y`, `player.z`.
- **El bloque que mira:** `target` (1 si hay alguno, hasta 64 bloques), `target.x`, `target.y`, `target.z`.
- **La hora:** `hour`, de 0 a 23.
- **El clima:** `raining`, 1 si llueve.
- **Los biomas:** `plains`, `forest`, `desert`, `tundra`, para comparar con `biome(x, z)`.
- **Funciones:**
  - `block(x, y, z)`: qué bloque hay (-1 si esa zona no está cargada).
  - `biome(x, z)`: en qué bioma está, aunque no esté cargado.
  - `surface(x, z)`: altura del bloque sólido más alto.
  - `random(n)`: un número al azar de 0 a n - 1.
  - `min(a, b)`, `max(a, b)`, `abs(a)`.

Las divisiones están pensadas para coordenadas: `%` nunca da un resultado negativo (`-7 % 5` es 3), y dividir por 0 da 0.

## Límites, y por qué es seguro

- Un add-on solo puede hacer lo que aparece en esta página. No abre archivos, no usa la red y no toca la memoria del juego.
- **No puede colgar el juego:** cada evento tiene un presupuesto de 100.000 vueltas de bucle. Si lo gasta, se corta ahí y se avisa en el chat.
- Un add-on con errores no se carga: el aviso dice el archivo, la línea y la columna.
- En cada mundo caben 64 bloques sólidos, 64 que brillan (8 por nivel de luz), 16 transparentes y 16 que caen.
- Las criaturas nuevas solo pueden ser pacíficas, como las del juego.
