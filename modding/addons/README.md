# 📄 Add-ons en JSON

Un add-on cambia el juego **sin saber programar en C ni instalar un compilador**: es un archivo `.json` con reglas del tipo "cuando pase esto, haz aquello". Al abrir el mundo, Kebitx lo **compila a código máquina x86-64**. Mientras juegas no se interpreta nada.

| | 📄 Add-on JSON | ⚙️ [Mod nativo](../README.md) |
|---|---|---|
| Se escribe en | JSON | C, Zig, Rust o ASM |
| Necesitas | Un editor de texto | Un compilador |
| Velocidad | Código máquina | Código máquina optimizado, con SIMD e hilos |
| Puede tocar | Solo lo que dice esta página | Todo, como cualquier programa |
| Si tiene un error | Se avisa con línea y columna | Puede cerrar el juego |

Empieza aquí. Pasa a un mod nativo cuando necesites algo que no esté en esta página, o control total de la memoria y del procesador: los dos acaban llamando a las mismas funciones del motor.

## Instalar

Crea una carpeta `addons` en el directorio **desde el que arrancas el juego** y copia dentro los `.json`. Se cargan por orden alfabético; `/mods` en el chat los lista y `--no-mods` los desactiva. Funcionan en **mundos locales**.

Los ejemplos de esta carpeta:

| Archivo | Qué hace |
|---|---|
| [`architect.json`](architect.json) | `/tower ALTURA` levanta una torre hueca con una lámpara donde miras |
| [`fireflies.json`](fireflies.json) | De noche aparecen lucernas a tu alrededor |
| [`treasure_hunt.json`](treasure_hunt.json) | Cada 10 piedras de las profundidades, una lámpara; `/treasure` dice cuántas llevas |
| [`winter_crafts.json`](winter_crafts.json) | Tres recetas nuevas |

Para comprobar un add-on sin abrir el juego:

```sh
kebitx-craft --check-addon addons/mi_addon.json
```

## El primero

```json
{
  "format": 1,
  "name": "saludo",
  "vars": { "rotos": 0 },
  "on": [
    { "event": "start", "do": { "say": "bienvenido" } },
    { "event": "broken",
      "if": "block == stone && y < 40",
      "do": [
        "rotos += 1",
        { "say": "llevas {rotos} piedras del fondo" }
      ] }
  ]
}
```

## Estructura

| Campo | Qué es |
|---|---|
| `format` | Siempre `1` (obligatorio) |
| `name` | Nombre del add-on (obligatorio) |
| `vars` | Variables propias y su valor inicial. Duran mientras el mundo está abierto |
| `on` | Lista de reglas |
| `commands` | Comandos del chat |
| `recipes` | Recetas de crafteo |

**Reglas (`on`)**: cada una lleva `event` o `every`, un `if` opcional y un `do` con una acción o una lista.

| Cuándo | Valores disponibles |
|---|---|
| `"event": "start"`: al abrir el mundo | |
| `"event": "broken"`: el jugador rompe un bloque | `x`, `y`, `z`, `block` |
| `"event": "placed"`: el jugador coloca un bloque | `x`, `y`, `z`, `block` |
| `"every": 5`: cada 5 segundos | |

**Comandos**: `/tower 20` ejecuta el comando `tower` con `height` a 20. Sin número, se usa el valor por defecto. Hasta 4 valores.

```json
"commands": { "tower": { "args": { "height": 10 }, "do": [ ] } }
```

**Recetas**: de 1 a 3 ingredientes y un resultado.

```json
"recipes": [ { "in": { "snow": 4 }, "out": { "glass": 1 } } ]
```

## Acciones

| Acción | Ejemplo |
|---|---|
| Cambiar una variable | `"n = n * 2 + 1"`, y también `+=`, `-=`, `*=` |
| Escribir en el chat | `{ "say": "van {n} de {n + 10}" }` (para una llave suelta, `{{`) |
| Poner un bloque | `{ "place": "lamp", "at": ["x", "y + 1", "z"] }` (con `"air"` se quita) |
| Dar objetos | `{ "give": "glass", "count": 3 }` |
| Hacer aparecer una criatura | `{ "spawn": "mossling", "at": ["player.x", "player.z"] }` |
| Reproducir un sonido | `{ "sound": "pickup" }` |
| Cambiar la hora | `{ "hour": 6 }` (0 a 23; amanece a las 6) |
| Decidir | `{ "if": "n > 3", "then": [ ], "else": [ ] }` |
| Repetir | `{ "repeat": 10, "as": "i", "do": [ ] }` (`i` va de 0 a 9) |

- **Criaturas:** `mossling`, `dunehopper`, `frosthorn`, `glimmer`.
- **Sonidos:** `pickup`, `click`, `splash`, `chat`, y el nombre de cada criatura para su voz.

## Expresiones

Donde va un número puedes escribir una expresión entre comillas. Todos los números son enteros.

- **Operadores:** `+ - * / %`, `== != < <= > >=`, `&& || !` y paréntesis. Una condición vale 1 o 0.
- **Bloques, por su nombre:** `air`, `stone`, `dirt`, `grass`, `sand`, `water`, `log`, `leaves`, `planks`, `bedrock`, `cobblestone`, `snow`, `glass`, `brick`, `lamp`, `cactus`.
- **El jugador:** `player.x`, `player.y`, `player.z`.
- **El bloque que mira:** `target` (1 si hay alguno, hasta 64 bloques), `target.x`, `target.y`, `target.z`.
- **La hora:** `hour`, de 0 a 23.
- **Funciones:**
  - `block(x, y, z)`: qué bloque hay (-1 si esa zona no está cargada).
  - `surface(x, z)`: altura del bloque sólido más alto.
  - `random(n)`: un número al azar de 0 a n - 1.
  - `min(a, b)`, `max(a, b)`, `abs(a)`.

Las divisiones están pensadas para coordenadas: `%` nunca da un resultado negativo (`-7 % 5` es 3), y dividir por 0 da 0.

## Límites, y por qué es seguro

- Un add-on solo puede hacer lo que aparece en esta página. No abre archivos, no usa la red y no toca la memoria del juego.
- **No puede colgar el juego:** cada evento tiene un presupuesto de 100.000 vueltas de bucle. Si lo gasta, se corta ahí y se avisa en el chat.
- Un add-on con errores no se carga: el aviso dice el archivo, la línea y la columna.
- Todavía no puede crear bloques, texturas ni criaturas nuevas.
